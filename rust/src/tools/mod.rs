// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

pub mod basic;
pub mod evm;
pub mod fs;
pub mod http;
pub mod memory;
pub mod registry;
pub mod sql;

use crate::agent::guardrails::GuardrailPolicy;
use crate::types::RiskLevel;
use crate::config::Config;
use crate::tools::registry::ToolRegistry;

fn parse_risk(s: &str) -> Option<RiskLevel> {
    match s {
        "safe" => Some(RiskLevel::Safe),
        "read" => Some(RiskLevel::Read),
        "write" => Some(RiskLevel::Write),
        "destructive" => Some(RiskLevel::Destructive),
        "network" => Some(RiskLevel::Network),
        "financial" => Some(RiskLevel::Financial),
        _ => None,
    }
}

/// Build a fully-populated tool registry from config.
pub fn build_registry(cfg: &Config, overrides: Option<GuardrailPolicy>) -> anyhow::Result<(ToolRegistry, GuardrailPolicy)> {
    let mut policy = GuardrailPolicy {
        require_approval_for: cfg.require_approval_for.iter().filter_map(|s| parse_risk(s)).collect(),
        max_steps: cfg.agent_max_steps,
        token_budget: cfg.agent_token_budget,
        allow_private_network: cfg.allow_private_network,
        fs_root: cfg.fs_sandbox.clone(),
        sql_read_only: true,
        ..GuardrailPolicy::default()
    };
    if policy.require_approval_for.is_empty() {
        policy.require_approval_for = vec![RiskLevel::Destructive, RiskLevel::Financial];
    }
    if let Some(override_policy) = overrides {
        policy = override_policy;
    }
    std::fs::create_dir_all(&policy.fs_root)?;

    let mut registry = ToolRegistry::new();
    let reg_err = |e: String| anyhow::anyhow!(e);
    for tool in basic::basic_tools() {
        registry.register(tool).map_err(reg_err)?;
    }
    registry.register(http::http_tool(&policy)).map_err(reg_err)?;
    for tool in fs::fs_tools(&policy) {
        registry.register(tool).map_err(reg_err)?;
    }
    registry.register(sql::sql_tool(&policy)).map_err(reg_err)?;
    for tool in memory::memory_tools() {
        registry.register(tool).map_err(reg_err)?;
    }
    let evm_cfg = evm::EvmConfig {
        rpc_url: cfg.evm_rpc_url.clone(),
        chain_id: cfg.evm_chain_id,
        allowed_chains: cfg.evm_allowed_chains.clone(),
        allow_write: cfg.evm_allow_write,
    };
    for tool in evm::evm_tools(&evm_cfg, &policy) {
        registry.register(tool).map_err(reg_err)?;
    }
    Ok((registry, policy))
}
