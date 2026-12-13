// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

//! Guardrails: deny-by-default policy checks around every tool + agent action.

use std::fmt;
use std::net::IpAddr;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;
use url::Url;

use crate::types::{Json, RiskLevel};

#[derive(Debug, Clone)]
pub struct GuardrailError {
    pub message: String,
    pub rule: String,
}

impl GuardrailError {
    pub fn new(message: impl Into<String>, rule: impl Into<String>) -> Self {
        GuardrailError { message: message.into(), rule: rule.into() }
    }
}

impl fmt::Display for GuardrailError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (rule: {})", self.message, self.rule)
    }
}

impl std::error::Error for GuardrailError {}

#[derive(Debug, Clone)]
pub struct GuardrailPolicy {
    pub allowed_tools: Option<Vec<String>>,
    pub denied_tools: Option<Vec<String>>,
    pub require_approval_for: Vec<RiskLevel>,
    pub max_steps: usize,
    pub token_budget: i64,
    pub allow_private_network: bool,
    pub allowed_hosts: Option<Vec<String>>,
    pub fs_root: PathBuf,
    pub sql_read_only: bool,
}

impl Default for GuardrailPolicy {
    fn default() -> Self {
        GuardrailPolicy {
            allowed_tools: None,
            denied_tools: None,
            require_approval_for: vec![RiskLevel::Destructive, RiskLevel::Financial],
            max_steps: 24,
            token_budget: 200_000,
            allow_private_network: false,
            allowed_hosts: None,
            fs_root: PathBuf::from("./data/workspace"),
            sql_read_only: true,
        }
    }
}

pub fn check_tool_allowed(name: &str, policy: &GuardrailPolicy) -> Result<(), GuardrailError> {
    if let Some(denied) = &policy.denied_tools {
        if denied.iter().any(|d| d == name) {
            return Err(GuardrailError::new(format!("tool denied: {name}"), "deniedTools"));
        }
    }
    if let Some(allowed) = &policy.allowed_tools {
        if !allowed.iter().any(|a| a == name) {
            return Err(GuardrailError::new(format!("tool not in allowlist: {name}"), "allowedTools"));
        }
    }
    Ok(())
}

pub fn check_risk(risk: RiskLevel, policy: &GuardrailPolicy) -> bool {
    policy.require_approval_for.contains(&risk)
}

// ------------------------------------------------------------ filesystem ---

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Resolve p inside root; reject lexical traversal escapes.
pub fn check_fs_path(root: &Path, p: &str) -> Result<PathBuf, GuardrailError> {
    let root_abs = normalize(&std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf()));
    let target = normalize(&root_abs.join(p));
    if target != root_abs && !target.starts_with(&root_abs) {
        return Err(GuardrailError::new(format!("path escapes sandbox root: {p}"), "fsSandbox"));
    }
    Ok(target)
}

// ---------------------------------------------------------------- network ---

pub fn is_private_host(hostname: &str) -> bool {
    let h = hostname.to_lowercase();
    let h = h.trim_end_matches('.').to_string();
    if h == "localhost" || h.ends_with(".localhost") || h.ends_with(".local") || h.ends_with(".internal") {
        return true;
    }
    if h == "metadata.google.internal" || h == "metadata" || h == "169.254.169.254" {
        return true;
    }
    let ip_text = h.trim_start_matches('[').trim_end_matches(']');
    match ip_text.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => {
            let o = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || o[0] == 0
                || (o[0] == 100 && (64..=127).contains(&o[1]))
                || (o[0] == 198 && (o[1] == 18 || o[1] == 19))
        }
        Ok(IpAddr::V6(v6)) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_private_host(&v4.to_string());
            }
            let seg = v6.segments();
            v6.is_loopback()
                || v6.is_unspecified()
                || (seg[0] & 0xffc0) == 0xfe80
                || (seg[0] & 0xfe00) == 0xfc00
        }
        Err(_) => false,
    }
}

/// SSRF guard for outbound HTTP.
pub fn check_url(raw_url: &str, policy: &GuardrailPolicy) -> Result<Url, GuardrailError> {
    let url = Url::parse(raw_url).map_err(|_| GuardrailError::new(format!("invalid URL: {raw_url}"), "url"))?;
    if url.scheme() != "http" && url.scheme() != "https" {
        return Err(GuardrailError::new(format!("scheme not allowed: {}", url.scheme()), "urlScheme"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(GuardrailError::new("credentials in URL not allowed", "urlCredentials"));
    }
    let host = url.host_str().unwrap_or_default().to_string();
    if !policy.allow_private_network && is_private_host(&host) {
        return Err(GuardrailError::new(format!("private/loopback host blocked: {host}"), "ssrf"));
    }
    if let Some(allowed) = &policy.allowed_hosts {
        if !allowed.is_empty() && !allowed.iter().any(|a| a == &host) {
            return Err(GuardrailError::new(format!("host not in allowlist: {host}"), "allowedHosts"));
        }
    }
    Ok(url)
}

// ------------------------------------------------------------------- sql ---

fn read_only_prefix(lower: &str) -> bool {
    ["select", "with", "explain", "pragma table_info", "pragma table_list"]
        .iter()
        .any(|p| lower.starts_with(p))
}

fn forbidden_sql(sql: &str) -> Option<String> {
    static FORBIDDEN: OnceLock<Regex> = OnceLock::new();
    let re = FORBIDDEN.get_or_init(|| {
        Regex::new(r"(?i)\b(insert|update|delete|drop|alter|create|replace|attach|detach|vacuum|reindex|analyze|begin|commit|rollback|savepoint|pragma)\b").unwrap()
    });
    re.find(sql).map(|m| m.as_str().to_string())
}

pub fn check_sql(sql: &str, read_only: bool) -> Result<(), GuardrailError> {
    let trimmed = sql.trim();
    if trimmed.is_empty() {
        return Err(GuardrailError::new("empty SQL", "sql"));
    }
    let without_trailing = trimmed.trim_end_matches(';').trim_end();
    if without_trailing.contains(';') {
        return Err(GuardrailError::new("multiple SQL statements not allowed", "sql"));
    }
    if read_only {
        let lower = trimmed.to_lowercase();
        if !read_only_prefix(&lower) {
            return Err(GuardrailError::new("read-only mode: only SELECT/WITH/EXPLAIN allowed", "sqlReadOnly"));
        }
        let allowed_pragma = lower.starts_with("pragma table_info") || lower.starts_with("pragma table_list");
        if !allowed_pragma {
            if let Some(word) = forbidden_sql(sql) {
                return Err(GuardrailError::new(format!("read-only mode: mutating keyword detected: {word}"), "sqlReadOnly"));
            }
        }
    }
    Ok(())
}

// ------------------------------------------------------------- redaction ---

fn secret_patterns() -> &'static Vec<Regex> {
    static PATTERNS: OnceLock<Vec<Regex>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        vec![
            Regex::new(r"\b(sk|pk|rk)-[A-Za-z0-9_-]{16,}\b").unwrap(),
            Regex::new(r"(?i)\bBearer\s+[A-Za-z0-9._~+/=-]+\b").unwrap(),
            Regex::new(r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----").unwrap(),
            Regex::new(r"\b0x[0-9a-fA-F]{64}\b").unwrap(),
            Regex::new(r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\b").unwrap(),
            Regex::new(r"\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b").unwrap(),
        ]
    })
}

pub fn redact_secrets(text: &str) -> String {
    let mut out = text.to_string();
    for re in secret_patterns() {
        out = re.replace_all(&out, "[REDACTED]").into_owned();
    }
    out
}

/// Scan a JSON value for obvious secrets; returns paths where found.
pub fn find_secrets(value: &Json, path: &str) -> Vec<String> {
    let mut hits = Vec::new();
    match value {
        Value::String(s) => {
            if secret_patterns().iter().any(|re| re.is_match(s)) {
                hits.push(path.to_string());
            }
        }
        Value::Array(items) => {
            for (i, v) in items.iter().enumerate() {
                hits.extend(find_secrets(v, &format!("{path}[{i}]")));
            }
        }
        Value::Object(map) => {
            for (k, v) in map {
                hits.extend(find_secrets(v, &format!("{path}.{k}")));
            }
        }
        _ => {}
    }
    hits
}
