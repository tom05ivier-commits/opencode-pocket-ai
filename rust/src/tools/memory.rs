// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

//! Long-term memory tools backed by the SQLite memory store.

use serde_json::{json, Value};

use crate::store::memory::{forget, list_memory, recall, remember, search_memory};
use crate::tools::registry::{handler, ToolDefinition};

pub fn memory_tools() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition {
            name: "memory_remember".into(),
            description: "Store a value in long-term memory under a namespace+key. Optional tags and TTL. Upserts.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "namespace": { "type": "string" }, "key": { "type": "string" }, "value": {},
                    "tags": { "type": "array", "items": { "type": "string" } }, "ttlMs": { "type": "integer", "minimum": 1 }
                },
                "required": ["namespace", "key", "value"], "additionalProperties": false
            }).as_object().cloned().unwrap_or_default(),
            risk: crate::types::RiskLevel::Write,
            timeout_ms: None,
            handler: handler(|args, _ctx| async move {
                let ns = args.get("namespace").and_then(Value::as_str).ok_or("namespace required")?;
                let key = args.get("key").and_then(Value::as_str).ok_or("key required")?;
                let value = args.get("value").cloned().unwrap_or(Value::Null);
                let tags = args.get("tags").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
                let ttl = args.get("ttlMs").and_then(Value::as_i64);
                let entry = remember(ns, key, value, tags, ttl).map_err(|e| e.to_string())?;
                serde_json::to_value(entry).map_err(|e| e.to_string())
            }),
        },
        ToolDefinition {
            name: "memory_recall".into(),
            description: "Recall a memory entry by namespace+key.".into(),
            parameters: json!({
                "type": "object",
                "properties": { "namespace": { "type": "string" }, "key": { "type": "string" } },
                "required": ["namespace", "key"], "additionalProperties": false
            }).as_object().cloned().unwrap_or_default(),
            risk: crate::types::RiskLevel::Read,
            timeout_ms: None,
            handler: handler(|args, _ctx| async move {
                let ns = args.get("namespace").and_then(Value::as_str).ok_or("namespace required")?;
                let key = args.get("key").and_then(Value::as_str).ok_or("key required")?;
                let entry = recall(ns, key).map_err(|e| e.to_string())?;
                serde_json::to_value(entry).map_err(|e| e.to_string())
            }),
        },
        ToolDefinition {
            name: "memory_search".into(),
            description: "Search memory in a namespace by substring across key+value.".into(),
            parameters: json!({
                "type": "object",
                "properties": { "namespace": { "type": "string" }, "query": { "type": "string" }, "limit": { "type": "integer", "minimum": 1, "maximum": 100 } },
                "required": ["namespace", "query"], "additionalProperties": false
            }).as_object().cloned().unwrap_or_default(),
            risk: crate::types::RiskLevel::Read,
            timeout_ms: None,
            handler: handler(|args, _ctx| async move {
                let ns = args.get("namespace").and_then(Value::as_str).ok_or("namespace required")?;
                let query = args.get("query").and_then(Value::as_str).ok_or("query required")?;
                let limit = args.get("limit").and_then(Value::as_i64).unwrap_or(20);
                let entries = search_memory(ns, query, limit).map_err(|e| e.to_string())?;
                serde_json::to_value(entries).map_err(|e| e.to_string())
            }),
        },
        ToolDefinition {
            name: "memory_list".into(),
            description: "List recent memory entries in a namespace.".into(),
            parameters: json!({
                "type": "object",
                "properties": { "namespace": { "type": "string" }, "tag": { "type": "string" }, "limit": { "type": "integer", "minimum": 1, "maximum": 100 } },
                "required": ["namespace"], "additionalProperties": false
            }).as_object().cloned().unwrap_or_default(),
            risk: crate::types::RiskLevel::Read,
            timeout_ms: None,
            handler: handler(|args, _ctx| async move {
                let ns = args.get("namespace").and_then(Value::as_str).ok_or("namespace required")?;
                let tag = args.get("tag").and_then(Value::as_str);
                let limit = args.get("limit").and_then(Value::as_i64).unwrap_or(50);
                let entries = list_memory(ns, tag, Some(limit)).map_err(|e| e.to_string())?;
                serde_json::to_value(entries).map_err(|e| e.to_string())
            }),
        },
        ToolDefinition {
            name: "memory_forget".into(),
            description: "Delete a memory entry.".into(),
            parameters: json!({
                "type": "object",
                "properties": { "namespace": { "type": "string" }, "key": { "type": "string" } },
                "required": ["namespace", "key"], "additionalProperties": false
            }).as_object().cloned().unwrap_or_default(),
            risk: crate::types::RiskLevel::Destructive,
            timeout_ms: None,
            handler: handler(|args, _ctx| async move {
                let ns = args.get("namespace").and_then(Value::as_str).ok_or("namespace required")?;
                let key = args.get("key").and_then(Value::as_str).ok_or("key required")?;
                let deleted = forget(ns, key).map_err(|e| e.to_string())?;
                Ok(json!({ "deleted": deleted }))
            }),
        },
    ]
}
