// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

//! Tool registry: validation, timeout, audit, metrics, guardrails.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::agent::guardrails::{check_risk, check_tool_allowed, GuardrailPolicy};
use crate::metrics::metrics;
use crate::store::audit::record_audit;
use crate::types::{JsonObject, LlmToolSchema, RiskLevel, ToolResult};

pub type BoxFut<T> = Pin<Box<dyn Future<Output = T> + Send>>;
pub type ApprovalFn = Arc<dyn Fn(String, Value) -> BoxFut<bool> + Send + Sync>;
pub type ToolHandler = Arc<dyn Fn(JsonObject, ToolContext) -> BoxFut<Result<Value, String>> + Send + Sync>;

#[derive(Clone)]
pub struct ToolContext {
    pub actor: String,
    pub task_id: Option<String>,
    pub signal: CancellationToken,
    pub request_approval: ApprovalFn,
}

#[derive(Clone)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters: JsonObject,
    pub risk: RiskLevel,
    pub timeout_ms: Option<u64>,
    pub handler: ToolHandler,
}

/// Approval hook that denies anything needing approval (default for headless runs).
pub fn deny_approvals() -> ApprovalFn {
    Arc::new(|_reason, _detail| Box::pin(async { false }))
}

pub fn handler<F, Fut>(f: F) -> ToolHandler
where
    F: Fn(JsonObject, ToolContext) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Value, String>> + Send + 'static,
{
    Arc::new(move |args, ctx| Box::pin(f(args, ctx)))
}

pub struct ExecuteOptions {
    pub policy: GuardrailPolicy,
    pub ctx: ToolContext,
}

#[derive(Default)]
pub struct ToolRegistry {
    tools: HashMap<String, ToolDefinition>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, tool: ToolDefinition) -> Result<(), String> {
        if self.tools.contains_key(&tool.name) {
            return Err(format!("tool already registered: {}", tool.name));
        }
        let valid = !tool.name.is_empty()
            && tool.name.len() <= 64
            && tool.name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if !valid {
            return Err(format!("invalid tool name: {}", tool.name));
        }
        self.tools.insert(tool.name.clone(), tool);
        Ok(())
    }

    pub fn has(&self, name: &str) -> bool {
        self.tools.contains_key(name)
    }

    pub fn get(&self, name: &str) -> Option<&ToolDefinition> {
        self.tools.get(name)
    }

    pub fn list(&self) -> Vec<&ToolDefinition> {
        let mut out: Vec<&ToolDefinition> = self.tools.values().collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    pub fn schemas(&self) -> Vec<LlmToolSchema> {
        self.list()
            .into_iter()
            .map(|t| LlmToolSchema { name: t.name.clone(), description: t.description.clone(), parameters: t.parameters.clone() })
            .collect()
    }

    pub async fn execute(&self, name: &str, args: JsonObject, opts: ExecuteOptions) -> ToolResult {
        let start = Instant::now();
        let fail = |error: String| {
            metrics().inc("agent_tool_calls_total", &[("tool", name), ("ok", "false")], 1.0);
            ToolResult { ok: false, output: Value::Null, error: Some(error), duration_ms: start.elapsed().as_secs_f64() * 1000.0 }
        };

        let Some(tool) = self.tools.get(name) else {
            return fail(format!("unknown tool: {name}"));
        };
        if let Err(e) = check_tool_allowed(name, &opts.policy) {
            return fail(e.message);
        }
        let schema = Value::Object(tool.parameters.clone());
        let validation_errors = validate_schema(&schema, &Value::Object(args.clone()), "$");
        if !validation_errors.is_empty() {
            return fail(format!("invalid arguments: {}", validation_errors.join("; ")));
        }

        if check_risk(tool.risk, &opts.policy) {
            let approved = (opts.ctx.request_approval)(
                format!("tool \"{name}\" has risk \"{}\"", tool.risk.as_str()),
                Value::Object(args.clone()),
            )
            .await;
            if !approved {
                return fail(format!("approval denied for tool: {name}"));
            }
        }

        let timeout = Duration::from_millis(tool.timeout_ms.unwrap_or(30_000));
        let signal = opts.ctx.signal.clone();
        let ctx = ToolContext { signal: signal.clone(), ..opts.ctx.clone() };
        let fut = (tool.handler)(args.clone(), ctx);

        let outcome = tokio::select! {
            _ = signal.cancelled() => Err("tool aborted".to_string()),
            r = tokio::time::timeout(timeout, fut) => match r {
                Ok(v) => v,
                Err(_) => Err(format!("tool timed out after {}ms", timeout.as_millis())),
            },
        };

        match outcome {
            Ok(output) => {
                metrics().inc("agent_tool_calls_total", &[("tool", name), ("ok", "true")], 1.0);
                let _ = record_audit(
                    &opts.ctx.actor,
                    "tool.execute",
                    name,
                    json!({ "args": args, "ok": true, "taskId": opts.ctx.task_id }),
                );
                ToolResult {
                    ok: true,
                    output: if output.is_null() { Value::Null } else { output },
                    error: None,
                    duration_ms: start.elapsed().as_secs_f64() * 1000.0,
                }
            }
            Err(err) => {
                let _ = record_audit(
                    &opts.ctx.actor,
                    "tool.execute",
                    name,
                    json!({ "args": args, "ok": false, "error": err, "taskId": opts.ctx.task_id }),
                );
                fail(err)
            }
        }
    }
}

/// Minimal JSON-schema (subset) validation, mirroring the TypeScript version.
pub fn validate_schema(schema: &Value, value: &Value, path: &str) -> Vec<String> {
    fn type_of(v: &Value) -> &'static str {
        match v {
            Value::Null => "null",
            Value::Bool(_) => "boolean",
            Value::Number(n) => {
                if n.is_i64() || n.is_u64() {
                    "integer"
                } else {
                    "number"
                }
            }
            Value::String(_) => "string",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
        }
    }

    let mut errors: Vec<String> = Vec::new();
    if let Some(t) = schema.get("type") {
        let types: Vec<&str> = match t {
            Value::String(s) => vec![s.as_str()],
            Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
            _ => vec![],
        };
        if !types.is_empty() {
            let actual = type_of(value);
            let ok = types.iter().any(|want| *want == actual || (*want == "number" && actual == "integer"));
            if !ok {
                errors.push(format!("{path}: expected {}, got {actual}", types.join("|")));
                return errors;
            }
        }
    }
    if let Some(Value::Array(enum_values)) = schema.get("enum") {
        if !enum_values.iter().any(|e| e == value) {
            errors.push(format!("{path}: not in enum"));
        }
    }
    if let Value::String(s) = value {
        if let Some(min) = schema.get("minLength").and_then(Value::as_u64) {
            if (s.chars().count() as u64) < min {
                errors.push(format!("{path}: too short"));
            }
        }
        if let Some(max) = schema.get("maxLength").and_then(Value::as_u64) {
            if (s.chars().count() as u64) > max {
                errors.push(format!("{path}: too long"));
            }
        }
        if let Some(pattern) = schema.get("pattern").and_then(Value::as_str) {
            if let Ok(re) = regex::Regex::new(pattern) {
                if !re.is_match(s) {
                    errors.push(format!("{path}: pattern mismatch"));
                }
            }
        }
    }
    if let Value::Number(n) = value {
        let actual = n.as_f64().unwrap_or(f64::NAN);
        if let Some(min) = schema.get("minimum").and_then(Value::as_f64) {
            if actual < min {
                errors.push(format!("{path}: < minimum"));
            }
        }
        if let Some(max) = schema.get("maximum").and_then(Value::as_f64) {
            if actual > max {
                errors.push(format!("{path}: > maximum"));
            }
        }
    }
    if let Value::Array(items) = value {
        if let Some(item_schema) = schema.get("items") {
            if item_schema.is_object() {
                for (i, v) in items.iter().enumerate() {
                    errors.extend(validate_schema(item_schema, v, &format!("{path}[{i}]")));
                }
            }
        }
    }
    if let Value::Object(obj) = value {
        let props = schema.get("properties").and_then(Value::as_object);
        if let Some(required) = schema.get("required").and_then(Value::as_array) {
            for r in required.iter().filter_map(Value::as_str) {
                if !obj.contains_key(r) {
                    errors.push(format!("{path}.{r}: required"));
                }
            }
        }
        for (k, v) in obj {
            match props.and_then(|p| p.get(k)) {
                Some(prop) => errors.extend(validate_schema(prop, v, &format!("{path}.{k}"))),
                None => {
                    if schema.get("additionalProperties") == Some(&Value::Bool(false)) {
                        errors.push(format!("{path}.{k}: additional property not allowed"));
                    }
                }
            }
        }
    }
    errors
}
