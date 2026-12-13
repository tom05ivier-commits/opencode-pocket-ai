// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

//! Validated, typed configuration loaded from the environment.

use std::env;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct LlmFallback {
    pub base_url: String,
    pub api_key: Option<String>,
    pub model: String,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub env: String,
    pub log_level: String,
    // http
    pub host: String,
    pub port: u16,
    pub api_token: Option<String>,
    // persistence
    pub data_dir: PathBuf,
    pub db_path: PathBuf,
    pub fs_sandbox: PathBuf,
    // llm primary + fallback
    pub llm_base_url: String,
    pub llm_api_key: Option<String>,
    pub llm_model: String,
    pub llm_fallback: Option<LlmFallback>,
    pub llm_timeout_ms: u64,
    pub llm_max_retries: u32,
    pub llm_max_tokens: i64,
    pub llm_temperature: f64,
    // agent
    pub agent_max_steps: usize,
    pub agent_token_budget: i64,
    pub agent_worker_concurrency: usize,
    pub agent_lease_ms: i64,
    pub agent_tick_ms: u64,
    pub allow_shell: bool,
    pub allow_sign: bool,
    pub require_approval_for: Vec<String>,
    pub allow_private_network: bool,
    // scheduler
    pub scheduler_interval_ms: u64,
    pub scheduler_reaper_interval_ms: u64,
    // evm
    pub evm_rpc_url: Option<String>,
    pub evm_chain_id: Option<i64>,
    pub evm_address: Option<String>,
    pub evm_private_key_present: bool,
    pub evm_allowed_chains: Vec<i64>,
    pub evm_allow_write: bool,
}

pub fn project_root() -> PathBuf {
    env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn env_opt(name: &str) -> Option<String> {
    env::var(name).ok().filter(|v| !v.is_empty())
}

fn first_env(names: &[&str]) -> Option<String> {
    names.iter().find_map(|n| env_opt(n))
}

fn bool_env(v: Option<String>, dflt: bool) -> bool {
    match v {
        Some(s) if !s.is_empty() => matches!(s.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"),
        _ => dflt,
    }
}

fn int_env(v: Option<String>, dflt: i64, min: i64, max: i64) -> Result<i64, String> {
    let Some(raw) = v.filter(|s| !s.is_empty()) else { return Ok(dflt) };
    let n: f64 = raw.parse().map_err(|_| format!("invalid integer env value: {raw}"))?;
    if !n.is_finite() {
        return Err(format!("invalid integer env value: {raw}"));
    }
    let i = n.trunc() as i64;
    if i < min || i > max {
        return Err(format!("integer out of range [{min},{max}]: {raw}"));
    }
    Ok(i)
}

fn num_env(v: Option<String>, dflt: f64, min: f64, max: f64) -> Result<f64, String> {
    let Some(raw) = v.filter(|s| !s.is_empty()) else { return Ok(dflt) };
    let n: f64 = raw.parse().map_err(|_| format!("invalid numeric env value: {raw}"))?;
    if !n.is_finite() {
        return Err(format!("invalid numeric env value: {raw}"));
    }
    if n < min || n > max {
        return Err(format!("number out of range [{min},{max}]: {raw}"));
    }
    Ok(n)
}

fn list_env(v: Option<String>) -> Vec<String> {
    v.unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn abs(p: &str, base: &Path) -> PathBuf {
    let path = Path::new(p);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

/// Strip a trailing /chat/completions to get a base URL.
pub fn to_base_url(url: &str) -> String {
    let trimmed = url.trim_end_matches('/');
    if trimmed.to_ascii_lowercase().ends_with("/chat/completions") {
        trimmed[..trimmed.len() - "/chat/completions".len()].trim_end_matches('/').to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn load_config() -> Result<Config, String> {
    let root = project_root();
    let data_dir = abs(&first_env(&["AI_SOL_DATA_DIR"]).unwrap_or_else(|| "./data".into()), &root);

    // HTTP: bare PORT is not used; AGENTY_PORT preferred, PORT accepted.
    let port = int_env(first_env(&["AGENTY_PORT", "PORT"]), 8080, 0, 65535)? as u16;

    // LLM primary: LLM_URL (full endpoint) or LLM_BASE_URL.
    let llm_url_raw = first_env(&["LLM_URL", "LLM_BASE_URL"]).unwrap_or_else(|| "http://127.0.0.1:8772/v1".into());
    let llm_base_url = to_base_url(&llm_url_raw);
    let llm_api_key = first_env(&["LLM_KEY", "LLM_API_KEY"]);
    let llm_model = env::var("LLM_MODEL").unwrap_or_default();

    let fb_url = first_env(&["LLM_FALLBACK_URL", "LLM_FALLBACK_BASE_URL"]);
    let llm_fallback = fb_url.map(|u| LlmFallback {
        base_url: to_base_url(&u),
        api_key: first_env(&["LLM_FALLBACK_KEY", "LLM_FALLBACK_API_KEY"]),
        model: env::var("LLM_FALLBACK_MODEL").unwrap_or_else(|_| llm_model.clone()),
    });

    // Storage: DB_PATH (relative to project) or dataDir + dbFile.
    let db_path = match env_opt("DB_PATH") {
        Some(p) => abs(&p, &root),
        None => abs(&env::var("AI_SOL_DB_FILE").unwrap_or_else(|_| "agent.db".into()), &data_dir),
    };
    let fs_sandbox = abs(&env::var("FS_SANDBOX").unwrap_or_else(|_| "./data/workspace".into()), &root);

    let evm_chain_id = match env_opt("EVM_CHAIN_ID") {
        Some(v) => Some(int_env(Some(v), 1, 0, 2_i64.pow(31))?),
        None => None,
    };

    Ok(Config {
        env: env::var("NODE_ENV").unwrap_or_else(|_| "production".into()),
        log_level: env::var("LOG_LEVEL").unwrap_or_else(|_| "info".into()).to_lowercase(),
        host: first_env(&["HOST", "AGENTY_HOST"]).unwrap_or_else(|| "0.0.0.0".into()),
        port,
        api_token: first_env(&["API_KEY", "AGENTY_API_TOKEN"]),
        data_dir,
        db_path,
        fs_sandbox,
        llm_base_url,
        llm_api_key,
        llm_model,
        llm_fallback,
        llm_timeout_ms: int_env(env_opt("LLM_TIMEOUT_MS"), 60_000, 1000, 600_000)? as u64,
        llm_max_retries: int_env(env_opt("LLM_MAX_RETRIES"), 4, 0, 20)? as u32,
        llm_max_tokens: int_env(env_opt("LLM_MAX_TOKENS"), 4096, 1, 1_000_000)?,
        llm_temperature: num_env(env_opt("LLM_TEMPERATURE"), 0.2, 0.0, 2.0)?,
        agent_max_steps: int_env(env_opt("AGENT_MAX_STEPS"), 8, 1, 1000)? as usize,
        agent_token_budget: int_env(env_opt("AGENT_TOKEN_BUDGET"), 200_000, 100, 100_000_000)?,
        agent_worker_concurrency: int_env(first_env(&["AGENT_CONCURRENCY", "AGENT_WORKER_CONCURRENCY"]), 2, 1, 256)? as usize,
        agent_lease_ms: int_env(env_opt("AGENT_LEASE_MS"), 60_000, 1000, 3_600_000)?,
        agent_tick_ms: int_env(env_opt("AGENT_TICK_MS"), 2000, 50, 600_000)? as u64,
        allow_shell: bool_env(env_opt("AGENT_ALLOW_SHELL"), false),
        allow_sign: bool_env(env_opt("AGENT_ALLOW_SIGN"), false),
        require_approval_for: {
            let l = list_env(env_opt("AGENT_REQUIRE_APPROVAL_FOR"));
            if l.is_empty() { vec!["destructive".into(), "financial".into()] } else { l }
        },
        allow_private_network: bool_env(env_opt("AGENT_ALLOW_PRIVATE_NETWORK"), false),
        scheduler_interval_ms: int_env(env_opt("SCHEDULER_INTERVAL_MS"), 1000, 50, 600_000)? as u64,
        scheduler_reaper_interval_ms: int_env(env_opt("SCHEDULER_REAPER_INTERVAL_MS"), 30_000, 1000, 3_600_000)? as u64,
        evm_rpc_url: first_env(&["EVM_RPC", "EVM_RPC_URL"]),
        evm_chain_id,
        evm_address: env_opt("EVM_ADDRESS"),
        evm_private_key_present: env_opt("EVM_PRIVATE_KEY").is_some(),
        evm_allowed_chains: list_env(env_opt("EVM_ALLOWED_CHAINS"))
            .iter()
            .filter_map(|s| s.parse::<f64>().ok())
            .filter(|n| n.is_finite())
            .map(|n| n as i64)
            .collect(),
        evm_allow_write: bool_env(env_opt("EVM_ALLOW_WRITE"), false) || bool_env(env_opt("AGENT_ALLOW_SIGN"), false),
    })
}

pub fn db_path(cfg: &Config) -> &Path {
    &cfg.db_path
}
