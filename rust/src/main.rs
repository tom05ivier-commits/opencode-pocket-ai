// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

//! Bootstrap: config -> db -> registry -> llm -> worker + scheduler + server.

use std::sync::Arc;

use ai_sol_opencode::agent::agent::{run_agent, AgentDeps};
use ai_sol_opencode::agent::scheduler::{Scheduler, SchedulerOptions};
use ai_sol_opencode::agent::worker::{agent_task_handler, Worker, WorkerOptions};
use ai_sol_opencode::config;
use ai_sol_opencode::llm::{LlmClient, LlmClientConfig, LlmFallbackConfig};
use ai_sol_opencode::logger::{info, set_log_level};
use ai_sol_opencode::server::app::{build_server, AppState};
use ai_sol_opencode::store::db;
use ai_sol_opencode::tools::registry::deny_approvals;
use ai_sol_opencode::types::{AgentRunInput, AgentStatus};
use serde_json::{json, Value};

#[tokio::main]
async fn main() {
    if let Err(err) = run().await {
        eprintln!("fatal: startup failed: {err}");
        std::process::exit(1);
    }
}

async fn run() -> anyhow::Result<()> {
    let cfg = config::load_config().map_err(anyhow::Error::msg)?;
    set_log_level(&cfg.log_level);
    std::fs::create_dir_all(&cfg.data_dir)?;

    db::init_db(cfg.db_path.to_string_lossy().as_ref())?;
    info("database ready", json!({ "db": cfg.db_path.to_string_lossy() }));

    let (registry, policy) = ai_sol_opencode::tools::build_registry(&cfg, None)?;
    let llm = Arc::new(LlmClient::new(LlmClientConfig {
        base_url: cfg.llm_base_url.clone(),
        api_key: cfg.llm_api_key.clone(),
        model: cfg.llm_model.clone(),
        timeout_ms: cfg.llm_timeout_ms,
        max_retries: cfg.llm_max_retries,
        max_tokens: cfg.llm_max_tokens,
        temperature: cfg.llm_temperature,
        fallback: cfg.llm_fallback.clone().map(|f| LlmFallbackConfig { base_url: f.base_url, api_key: f.api_key, model: f.model }),
    }));
    let registry = Arc::new(registry);
    let policy = Arc::new(policy);

    // Worker: built-in agent.run kind.
    let mut worker = Worker::new(WorkerOptions {
        concurrency: cfg.agent_worker_concurrency,
        lease_ms: cfg.agent_lease_ms,
        poll_interval_ms: None,
        worker_id: None,
    });
    let deps = Arc::new(AgentDeps {
        llm: llm.clone(),
        registry: registry.clone(),
        policy: policy.clone(),
        system_prompt: None,
        request_approval: Some(deny_approvals()),
        memory_namespace: None,
    });
    worker.on(
        "agent.run",
        agent_task_handler(move |goal, context, task_id| {
            let deps = deps.clone();
            async move {
                let result = run_agent(
                    &deps,
                    AgentRunInput { goal, context, task_id: Some(task_id), ..Default::default() },
                    None,
                )
                .await;
                if result.status != AgentStatus::Succeeded {
                    return Err(format!(
                        "agent {:?}: {}",
                        result.status,
                        result.error.clone().unwrap_or_else(|| "unknown error".to_string())
                    ));
                }
                match serde_json::to_value(result) {
                    Ok(Value::Object(map)) => Ok(map),
                    Ok(_) => Err("agent result is not an object".to_string()),
                    Err(e) => Err(e.to_string()),
                }
            }
        }),
    );
    worker.start();

    let scheduler = Scheduler::new(SchedulerOptions {
        interval_ms: cfg.scheduler_interval_ms,
        reaper_interval_ms: cfg.scheduler_reaper_interval_ms,
    });
    scheduler.start();

    let host = cfg.host.clone();
    let port = cfg.port;
    let app = build_server(AppState { cfg: Arc::new(cfg), llm, registry, policy });
    let listener = tokio::net::TcpListener::bind(format!("{host}:{port}")).await?;
    info("server listening", json!({ "host": host, "port": port }));
    axum::serve(listener, app).with_graceful_shutdown(shutdown_signal()).await?;

    scheduler.stop();
    worker.stop(15_000).await;
    db::close_db();
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
