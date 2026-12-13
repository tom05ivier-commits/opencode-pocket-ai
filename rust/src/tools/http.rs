// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

//! Outbound HTTP with SSRF guard, method allowlist, size caps, timeout.

use std::time::Duration;

use serde_json::{json, Map, Value};

use crate::agent::guardrails::{check_url, GuardrailPolicy};
use crate::tools::registry::{handler, ToolDefinition};

const SAFE_METHODS: [&str; 3] = ["GET", "HEAD", "OPTIONS"];
const ALL_METHODS: [&str; 7] = ["GET", "HEAD", "OPTIONS", "POST", "PUT", "PATCH", "DELETE"];
const BLOCKED_HEADERS: [&str; 8] = ["host", "content-length", "connection", "transfer-encoding", "authorization", "cookie", "set-cookie", "accept-encoding"];
const MAX_BYTES: usize = 2_000_000;

pub fn http_tool(policy: &GuardrailPolicy) -> ToolDefinition {
    let policy = policy.clone();
    ToolDefinition {
        name: "http_request".into(),
        description: "Make an outbound HTTP request. SSRF-protected (no private/loopback hosts unless explicitly allowed). Returns status, headers, body (truncated). Write methods require approval. Authorization/cookie headers are not forwarded.".into(),
        parameters: json!({
            "type": "object",
            "properties": {
                "url": { "type": "string" },
                "method": { "type": "string", "enum": ALL_METHODS },
                "headers": { "type": "object", "additionalProperties": { "type": "string" } },
                "body": { "type": "string" },
                "timeoutMs": { "type": "integer", "minimum": 100, "maximum": 120000 }
            },
            "required": ["url"], "additionalProperties": false
        }).as_object().cloned().unwrap_or_default(),
        risk: crate::types::RiskLevel::Network,
        timeout_ms: Some(125_000),
        handler: handler(move |args, ctx| {
            let policy = policy.clone();
            async move {
                let method = args.get("method").and_then(Value::as_str).unwrap_or("GET").to_uppercase();
                if !ALL_METHODS.contains(&method.as_str()) {
                    return Err(format!("method not allowed: {method}"));
                }
                let raw_url = args.get("url").and_then(Value::as_str).ok_or("url required")?;
                let url = check_url(raw_url, &policy).map_err(|e| e.to_string())?;

                let is_write = !SAFE_METHODS.contains(&method.as_str());
                if is_write {
                    let approved = (ctx.request_approval)(
                        format!("http {method} {}", url.origin().ascii_serialization() + url.path()),
                        json!({ "method": method, "url": url.as_str() }),
                    ).await;
                    if !approved {
                        return Err("approval denied for write request".into());
                    }
                }

                let mut headers = reqwest::header::HeaderMap::new();
                if let Some(Value::Object(input)) = args.get("headers") {
                    for (k, v) in input {
                        if BLOCKED_HEADERS.contains(&k.to_lowercase().as_str()) {
                            continue;
                        }
                        let name = reqwest::header::HeaderName::from_bytes(k.as_bytes()).map_err(|e| e.to_string())?;
                        let value = reqwest::header::HeaderValue::from_str(&v.as_str().unwrap_or_default().to_string()).map_err(|e| e.to_string())?;
                        headers.insert(name, value);
                    }
                }

                let timeout_ms = args.get("timeoutMs").and_then(Value::as_u64).unwrap_or(30_000).clamp(100, 120_000);
                let client = reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .build()
                    .map_err(|e| e.to_string())?;
                let req_method = reqwest::Method::from_bytes(method.as_bytes()).map_err(|e| e.to_string())?;
                let mut builder = client.request(req_method, url.clone()).headers(headers).timeout(Duration::from_millis(timeout_ms));
                if is_write {
                    if let Some(body) = args.get("body") {
                        builder = builder.body(body.as_str().unwrap_or_default().to_string());
                    }
                }

                let send = builder.send();
                let res = tokio::select! {
                    _ = ctx.signal.cancelled() => return Err("aborted".into()),
                    r = send => r.map_err(|e| e.to_string())?,
                };

                let status = res.status();
                let location = res.headers().get(reqwest::header::LOCATION).and_then(|v| v.to_str().ok()).map(str::to_string);
                if status.as_u16() >= 300 && status.as_u16() < 400 {
                    if let Some(loc) = &location {
                        if let Ok(target) = url.join(loc) {
                            check_url(target.as_str(), &policy).map_err(|e| e.to_string())?;
                        }
                    }
                }

                let mut out_headers = Map::new();
                for (k, v) in res.headers() {
                    if k.as_str().to_lowercase().contains("set-cookie") {
                        continue;
                    }
                    out_headers.insert(k.to_string(), json!(v.to_str().unwrap_or_default()));
                }

                let buf = res.bytes().await.map_err(|e| e.to_string())?;
                let truncated = buf.len() > MAX_BYTES;
                let body = String::from_utf8_lossy(&buf[..buf.len().min(MAX_BYTES)]).to_string();

                Ok(json!({
                    "status": status.as_u16(),
                    "statusText": status.canonical_reason().unwrap_or(""),
                    "headers": out_headers,
                    "body": body,
                    "bytes": buf.len(),
                    "truncated": truncated,
                    "redirectLocation": location,
                }))
            }
        }),
    }
}
