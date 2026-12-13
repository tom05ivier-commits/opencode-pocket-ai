// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

//! CLI: enqueue a task into the durable queue.
//! usage: add-task <kind> [--payload JSON] [--priority N] [--delay-ms N] [--max-attempts N] [--idempotency-key K]

use std::process::exit;

use ai_sol_opencode::config::load_config;
use ai_sol_opencode::store::db::{close_db, init_db};
use ai_sol_opencode::store::tasks::enqueue_task;
use ai_sol_opencode::types::EnqueueTaskInput;
use serde_json::Value;

fn arg_value(args: &[String], name: &str) -> Option<String> {
    let flag = format!("--{name}");
    let index = args.iter().position(|a| *a == flag)?;
    args.get(index + 1).cloned()
}

fn main() {
    let argv: Vec<String> = std::env::args().collect();
    let args = &argv[1..];
    let Some(kind) = args.first().cloned() else {
        eprintln!("usage: add-task <kind> [--payload JSON] [--priority N] [--delay-ms N] [--max-attempts N] [--idempotency-key K]");
        exit(2);
    };
    if kind.starts_with("--") {
        eprintln!("usage: add-task <kind> [--payload JSON] [--priority N] [--delay-ms N] [--max-attempts N] [--idempotency-key K]");
        exit(2);
    }

    let mut payload = serde_json::Map::new();
    if let Some(raw) = arg_value(args, "payload") {
        match serde_json::from_str::<Value>(&raw) {
            Ok(Value::Object(map)) => payload = map,
            _ => {
                eprintln!("invalid --payload JSON: must be a JSON object");
                exit(2);
            }
        }
    }

    let cfg = match load_config() {
        Ok(cfg) => cfg,
        Err(e) => {
            eprintln!("config error: {e}");
            exit(2);
        }
    };
    if let Err(e) = init_db(cfg.db_path.to_string_lossy().as_ref()) {
        eprintln!("db error: {e}");
        exit(2);
    }

    let task = enqueue_task(EnqueueTaskInput {
        kind,
        payload: Some(payload),
        priority: arg_value(args, "priority").and_then(|v| v.parse().ok()),
        delay_ms: arg_value(args, "delay-ms").and_then(|v| v.parse().ok()),
        max_attempts: arg_value(args, "max-attempts").and_then(|v| v.parse().ok()),
        idempotency_key: arg_value(args, "idempotency-key"),
        ..Default::default()
    });
    close_db();
    match task {
        Ok(task) => println!("{}", serde_json::to_string_pretty(&task).unwrap_or_default()),
        Err(e) => {
            eprintln!("enqueue error: {e}");
            exit(1);
        }
    }
}
