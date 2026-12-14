// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

//! Append-only audit log with a hash chain (tamper evidence).
//! hash = sha256(prevHash || canonical(record)); verify with verify_audit_chain().

use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::store::db::{now_ms, with_db, with_tx};
use crate::types::{AuditRecord, Json};

const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// Stable JSON: sort object keys recursively.
pub fn canonical(v: &Value) -> String {
    match v {
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => v.to_string(),
        Value::Array(items) => format!("[{}]", items.iter().map(canonical).collect::<Vec<_>>().join(",")),
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let body = keys
                .iter()
                .map(|k| format!("{}:{}", serde_json::to_string(k).unwrap_or_default(), canonical(&map[*k])))
                .collect::<Vec<_>>()
                .join(",");
            format!("{{{body}}}")
        }
    }
}

fn sha256(s: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(s.as_bytes());
    hex::encode(hasher.finalize())
}

pub fn record_audit(actor: &str, action: &str, resource: &str, detail: Json) -> anyhow::Result<AuditRecord> {
    with_tx(|tx| {
        let at = now_ms();
        let prev_hash: String = tx
            .query_row("SELECT hash FROM audit ORDER BY id DESC LIMIT 1", [], |r| r.get(0))
            .optional()?
            .unwrap_or_else(|| GENESIS.to_string());
        let body = serde_json::json!({ "at": at, "actor": actor, "action": action, "resource": resource, "detail": detail });
        let hash = sha256(&format!("{prev_hash}{}", canonical(&body)));
        let id: i64 = tx.query_row(
            "INSERT INTO audit(at, actor, action, resource, detail, prev_hash, hash) VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id",
            params![at, actor, action, resource, detail.to_string(), prev_hash, hash],
            |r| r.get(0),
        )?;
        Ok(AuditRecord { id, at, actor: actor.to_string(), action: action.to_string(), resource: resource.to_string(), detail, prev_hash, hash })
    })
}

pub fn list_audit(limit: Option<i64>, offset: Option<i64>, actor: Option<&str>, action: Option<&str>) -> anyhow::Result<Vec<AuditRecord>> {
    with_db(|conn| {
        let mut clauses: Vec<&str> = Vec::new();
        if actor.is_some() {
            clauses.push("actor = ?");
        }
        if action.is_some() {
            clauses.push("action = ?");
        }
        let where_sql = if clauses.is_empty() { String::new() } else { format!("WHERE {}", clauses.join(" AND ")) };
        let sql = format!("SELECT * FROM audit {where_sql} ORDER BY id ASC LIMIT ? OFFSET ?");
        let mut stmt = conn.prepare(&sql)?;
        let limit = limit.unwrap_or(100).clamp(1, 1000);
        let offset = offset.unwrap_or(0).max(0);
        let mut values: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        if let Some(a) = actor {
            values.push(Box::new(a.to_string()));
        }
        if let Some(a) = action {
            values.push(Box::new(a.to_string()));
        }
        values.push(Box::new(limit));
        values.push(Box::new(offset));
        let refs: Vec<&dyn rusqlite::ToSql> = values.iter().map(|v| v.as_ref()).collect();
        let rows = stmt.query_map(rusqlite::params_from_iter(refs), |r| {
            let detail: String = r.get("detail")?;
            Ok(AuditRecord {
                id: r.get("id")?,
                at: r.get("at")?,
                actor: r.get("actor")?,
                action: r.get("action")?,
                resource: r.get("resource")?,
                detail: serde_json::from_str(&detail).unwrap_or(Value::Null),
                prev_hash: r.get("prev_hash")?,
                hash: r.get("hash")?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifyResult {
    pub ok: bool,
    pub broken_at: Option<i64>,
    pub count: i64,
}

/// Re-walk the chain; returns the first broken id, if any.
pub fn verify_audit_chain() -> anyhow::Result<VerifyResult> {
    with_db(|conn| {
        let mut stmt = conn.prepare("SELECT * FROM audit ORDER BY id ASC")?;
        let rows = stmt.query_map([], |r| {
            let detail: String = r.get("detail")?;
            Ok((
                r.get::<_, i64>("id")?,
                r.get::<_, i64>("at")?,
                r.get::<_, String>("actor")?,
                r.get::<_, String>("action")?,
                r.get::<_, String>("resource")?,
                serde_json::from_str::<Value>(&detail).unwrap_or(Value::Null),
                r.get::<_, String>("prev_hash")?,
                r.get::<_, String>("hash")?,
            ))
        })?;
        let mut prev = GENESIS.to_string();
        let mut count = 0i64;
        for row in rows {
            let (id, at, actor, action, resource, detail, prev_hash, hash) = row?;
            count += 1;
            let body = serde_json::json!({ "at": at, "actor": actor, "action": action, "resource": resource, "detail": detail });
            let expect = sha256(&format!("{prev}{}", canonical(&body)));
            if prev_hash != prev || hash != expect {
                return Ok(VerifyResult { ok: false, broken_at: Some(id), count });
            }
            prev = hash;
        }
        Ok(VerifyResult { ok: true, broken_at: None, count })
    })
}
