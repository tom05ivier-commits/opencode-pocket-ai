// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

//! OpenAI-compatible chat-completions client: retries, timeout, usage, fallback.

use std::fmt;
use std::time::Duration;

use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::metrics::metrics;
use crate::types::{JsonObject, LlmChatRequest, LlmChatResponse, LlmFunction, LlmMessage, LlmRole, LlmToolCall, LlmUsage};

#[derive(Debug, Clone)]
pub struct LlmFallbackConfig {
    pub base_url: String,
    pub api_key: Option<String>,
    pub model: String,
}

#[derive(Debug, Clone)]
pub struct LlmClientConfig {
    pub base_url: String,
    pub api_key: Option<String>,
    pub model: String,
    pub timeout_ms: u64,
    pub max_retries: u32,
    pub max_tokens: i64,
    pub temperature: f64,
    pub fallback: Option<LlmFallbackConfig>,
}

#[derive(Debug, Clone)]
pub struct LlmError {
    pub message: String,
    pub status: Option<u16>,
    pub retryable: bool,
}

impl LlmError {
    pub fn new(message: impl Into<String>) -> Self {
        LlmError { message: message.into(), status: None, retryable: false }
    }
    pub fn aborted() -> Self {
        LlmError { message: "aborted".into(), status: None, retryable: false }
    }
}

impl fmt::Display for LlmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for LlmError {}

const RETRYABLE_STATUS: [u16; 8] = [408, 409, 425, 429, 500, 502, 503, 504];

fn retryable_status(status: u16) -> bool {
    RETRYABLE_STATUS.contains(&status)
}

fn backoff(attempt: u32) -> u64 {
    (500u64.saturating_mul(2u64.pow(attempt))).min(30_000) + rand::random::<u64>() % 250
}

async fn sleep(ms: u64, signal: &Option<CancellationToken>) -> Result<(), LlmError> {
    match signal {
        Some(token) => {
            tokio::select! {
                _ = token.cancelled() => Err(LlmError::aborted()),
                _ = tokio::time::sleep(Duration::from_millis(ms)) => Ok(()),
            }
        }
        None => {
            tokio::time::sleep(Duration::from_millis(ms)).await;
            Ok(())
        }
    }
}

fn to_wire_message(m: &LlmMessage) -> Value {
    let mut out = json!({ "role": m.role.as_str(), "content": m.content.clone().unwrap_or_default() });
    if let Some(name) = &m.name {
        out["name"] = json!(name);
    }
    if let Some(id) = &m.tool_call_id {
        out["tool_call_id"] = json!(id);
    }
    if let Some(tool_calls) = &m.tool_calls {
        if !tool_calls.is_empty() {
            out["tool_calls"] = Value::Array(
                tool_calls
                    .iter()
                    .map(|t| json!({ "id": t.id, "type": "function", "function": { "name": t.function.name, "arguments": t.function.arguments } }))
                    .collect(),
            );
        }
    }
    out
}

pub struct LlmClient {
    cfg: LlmClientConfig,
    http: reqwest::Client,
}

impl LlmClient {
    pub fn new(cfg: LlmClientConfig) -> Self {
        LlmClient { cfg, http: reqwest::Client::new() }
    }

    pub fn model(&self) -> &str {
        &self.cfg.model
    }

    pub async fn chat(&self, req: LlmChatRequest) -> Result<LlmChatResponse, LlmError> {
        match self.chat_once(&self.cfg, &req).await {
            Ok(r) => Ok(r),
            Err(err) => match &self.cfg.fallback {
                Some(fb) => {
                    let cfg = LlmClientConfig {
                        base_url: fb.base_url.clone(),
                        api_key: fb.api_key.clone(),
                        model: fb.model.clone(),
                        ..self.cfg.clone()
                    };
                    self.chat_once(&cfg, &req).await
                }
                None => Err(err),
            },
        }
    }

    async fn chat_once(&self, cfg: &LlmClientConfig, req: &LlmChatRequest) -> Result<LlmChatResponse, LlmError> {
        let model = req.model.clone().unwrap_or_else(|| cfg.model.clone());
        if model.is_empty() {
            return Err(LlmError::new("no LLM model configured (set LLM_MODEL)"));
        }
        let url = format!("{}/chat/completions", cfg.base_url.trim_end_matches('/'));
        let mut body = json!({
            "model": model,
            "messages": req.messages.iter().map(to_wire_message).collect::<Vec<_>>(),
            "max_tokens": req.max_tokens.unwrap_or(cfg.max_tokens),
            "temperature": req.temperature.unwrap_or(cfg.temperature),
            "stream": false,
        });
        if let Some(tools) = &req.tools {
            if !tools.is_empty() {
                body["tools"] = Value::Array(
                    tools
                        .iter()
                        .map(|t| json!({ "type": "function", "function": { "name": t.name, "description": t.description, "parameters": t.parameters } }))
                        .collect(),
                );
                body["tool_choice"] = json!(req.tool_choice.clone().unwrap_or_else(|| "auto".into()));
            }
        }

        let mut last_err: Option<LlmError> = None;
        for attempt in 0..=cfg.max_retries {
            if req.signal.as_ref().is_some_and(|s| s.is_cancelled()) {
                return Err(LlmError::aborted());
            }
            metrics().inc("agent_llm_requests_total", &[("model", model.as_str())], 1.0);

            let mut builder = self
                .http
                .post(&url)
                .timeout(Duration::from_millis(cfg.timeout_ms))
                .json(&body);
            if let Some(key) = &cfg.api_key {
                builder = builder.header("authorization", format!("Bearer {key}"));
            }

            let send = builder.send();
            let outcome = match &req.signal {
                Some(token) => tokio::select! {
                    _ = token.cancelled() => return Err(LlmError::aborted()),
                    r = send => r,
                },
                None => send.await,
            };

            match outcome {
                Ok(resp) if !resp.status().is_success() => {
                    let status = resp.status().as_u16();
                    let text = resp.text().await.unwrap_or_default();
                    let retryable = retryable_status(status);
                    let err = LlmError {
                        message: format!("LLM HTTP {status}: {}", text.chars().take(500).collect::<String>()),
                        status: Some(status),
                        retryable,
                    };
                    if retryable && attempt < cfg.max_retries {
                        last_err = Some(err);
                        sleep(backoff(attempt), &req.signal).await?;
                        continue;
                    }
                    return Err(err);
                }
                Ok(resp) => {
                    let raw: Value = resp
                        .json()
                        .await
                        .map_err(|e| LlmError::new(format!("LLM request failed: {e}")))?;
                    if let Some(err) = raw.get("error").filter(|e| !e.is_null()) {
                        let message = err
                            .get("message")
                            .and_then(Value::as_str)
                            .or_else(|| err.get("type").and_then(Value::as_str))
                            .unwrap_or("unknown");
                        return Err(LlmError::new(format!("LLM error: {message}")));
                    }
                    let choice = raw.get("choices").and_then(|c| c.get(0));
                    let mut usage = raw
                        .get("usage")
                        .map(|u| LlmUsage {
                            prompt_tokens: u.get("prompt_tokens").and_then(Value::as_i64).unwrap_or(0),
                            completion_tokens: u.get("completion_tokens").and_then(Value::as_i64).unwrap_or(0),
                            total_tokens: u.get("total_tokens").and_then(Value::as_i64).unwrap_or(0),
                        })
                        .unwrap_or_default();
                    if usage.total_tokens == 0 {
                        usage.total_tokens = usage.prompt_tokens + usage.completion_tokens;
                    }
                    metrics().inc("agent_llm_tokens_total", &[("kind", "prompt")], usage.prompt_tokens as f64);
                    metrics().inc("agent_llm_tokens_total", &[("kind", "completion")], usage.completion_tokens as f64);

                    let msg = choice.and_then(|c| c.get("message"));
                    let content = msg.and_then(|m| m.get("content")).map(|c| match c {
                        Value::Null => String::new(),
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    });
                    let tool_calls: Option<Vec<LlmToolCall>> = msg
                        .and_then(|m| m.get("tool_calls"))
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .enumerate()
                                .map(|(i, t)| LlmToolCall {
                                    id: t.get("id").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| format!("call_{i}")),
                                    kind: "function".into(),
                                    function: LlmFunction {
                                        name: t.pointer("/function/name").and_then(Value::as_str).unwrap_or_default().to_string(),
                                        arguments: t.pointer("/function/arguments").and_then(Value::as_str).unwrap_or("{}").to_string(),
                                    },
                                })
                                .collect::<Vec<_>>()
                        })
                        .filter(|v| !v.is_empty());

                    let message = LlmMessage {
                        role: LlmRole::Assistant,
                        content,
                        name: None,
                        tool_calls,
                        tool_call_id: None,
                    };
                    return Ok(LlmChatResponse {
                        message,
                        finish_reason: choice
                            .and_then(|c| c.get("finish_reason"))
                            .and_then(Value::as_str)
                            .unwrap_or("stop")
                            .to_string(),
                        usage,
                        model: raw.get("model").and_then(Value::as_str).unwrap_or(&model).to_string(),
                        raw,
                    });
                }
                Err(e) => {
                    let retryable = e.is_timeout() || e.is_connect() || e.is_request() || e.is_body();
                    let err = LlmError {
                        message: format!("LLM request failed: {e}"),
                        status: None,
                        retryable,
                    };
                    if req.signal.as_ref().is_some_and(|s| s.is_cancelled()) {
                        return Err(LlmError::aborted());
                    }
                    if retryable && attempt < cfg.max_retries {
                        last_err = Some(err);
                        sleep(backoff(attempt), &req.signal).await?;
                        continue;
                    }
                    return Err(err);
                }
            }
        }
        Err(last_err.unwrap_or_else(|| LlmError::new("LLM request failed")))
    }
}

pub fn parse_tool_arguments(args_json: &str) -> JsonObject {
    match serde_json::from_str::<Value>(if args_json.is_empty() { "{}" } else { args_json }) {
        Ok(Value::Object(map)) => map,
        Ok(_) => JsonObject::new(),
        Err(_) => {
            crate::logger::warn("failed to parse tool arguments JSON", json!({ "argsJson": args_json }));
            JsonObject::new()
        }
    }
}
