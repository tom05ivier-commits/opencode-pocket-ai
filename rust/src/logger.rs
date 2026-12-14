// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

//! Structured JSON logger with secret redaction.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

use regex::Regex;
use serde_json::{json, Map, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Trace = 0,
    Debug = 1,
    Info = 2,
    Warn = 3,
    Error = 4,
    Fatal = 5,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Trace => "trace",
            Level::Debug => "debug",
            Level::Info => "info",
            Level::Warn => "warn",
            Level::Error => "error",
            Level::Fatal => "fatal",
        }
    }

    pub fn parse(level: &str) -> Level {
        match level {
            "trace" => Level::Trace,
            "debug" => Level::Debug,
            "warn" | "warning" => Level::Warn,
            "error" => Level::Error,
            "fatal" => Level::Fatal,
            _ => Level::Info,
        }
    }
}

static CURRENT_LEVEL: AtomicU8 = AtomicU8::new(2);

pub fn set_log_level(level: &str) {
    CURRENT_LEVEL.store(Level::parse(level) as u8, Ordering::Relaxed);
}

fn secret_key_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(key|token|secret|password|passwd|authorization|credential|private|apikey|api_key|bearer)").unwrap()
    })
}

fn secret_value_res() -> &'static Vec<Regex> {
    static RES: OnceLock<Vec<Regex>> = OnceLock::new();
    RES.get_or_init(|| {
        vec![
            Regex::new(r"\b(sk|pk|rk)-[A-Za-z0-9_-]{16,}\b").unwrap(),
            Regex::new(r"(?i)\bBearer\s+[A-Za-z0-9._~+/=-]+\b").unwrap(),
            Regex::new(r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----").unwrap(),
            Regex::new(r"\b0x[0-9a-fA-F]{64}\b").unwrap(),
            Regex::new(r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\b").unwrap(),
        ]
    })
}

pub fn redact(value: &Value, depth: usize) -> Value {
    if depth > 8 {
        return json!("[depth]");
    }
    match value {
        Value::String(s) => {
            let mut out = s.clone();
            for re in secret_value_res() {
                out = re.replace_all(&out, "[REDACTED]").into_owned();
            }
            Value::String(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(|v| redact(v, depth + 1)).collect()),
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                out.insert(
                    k.clone(),
                    if secret_key_re().is_match(k) { json!("[REDACTED]") } else { redact(v, depth + 1) },
                );
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

pub fn init() {}

pub fn log(level: Level, msg: &str, fields: Value) {
    let current = Level::parse(Level::as_str(Level::Info));
    let _ = current;
    let threshold = match CURRENT_LEVEL.load(Ordering::Relaxed) {
        0 => Level::Trace,
        1 => Level::Debug,
        3 => Level::Warn,
        4 => Level::Error,
        5 => Level::Fatal,
        _ => Level::Info,
    };
    if level < threshold {
        return;
    }
    let line = json!({
        "ts": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "level": level.as_str(),
        "msg": msg,
        "fields": redact(&fields, 0),
    });
    eprintln!("{line}");
}

pub fn info(msg: &str, fields: Value) { log(Level::Info, msg, fields); }
pub fn warn(msg: &str, fields: Value) { log(Level::Warn, msg, fields); }
pub fn error(msg: &str, fields: Value) { log(Level::Error, msg, fields); }
pub fn debug(msg: &str, fields: Value) { log(Level::Debug, msg, fields); }
#[allow(dead_code)]
pub fn fatal(msg: &str, fields: Value) { log(Level::Fatal, msg, fields); }
