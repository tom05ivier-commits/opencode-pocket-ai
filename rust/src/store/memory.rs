// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde_json::Value;
use uuid::Uuid;

use crate::store::db::{now_ms, with_db};
use crate::types::{Json, MemoryEntry};

fn to_entry(row: &Row<'_>) -> rusqlite::Result<MemoryEntry> {
    let value: String = row.get("value")?;
    let tags: String = row.get("tags")?;
    Ok(MemoryEntry {
        id: row.get("id")?,
        namespace: row.get("namespace")?,
        key: row.get("key")?,
        value: serde_json::from_str(&value).unwrap_or(Value::Null),
        tags: serde_json::from_str(&tags).unwrap_or_default(),
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        expires_at: row.get("expires_at")?,
    })
}

fn purge_expired_in(conn: &Connection, now: i64) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM memory WHERE expires_at IS NOT NULL AND expires_at <= ?", params![now])?;
    Ok(())
}

fn recall_in(conn: &Connection, namespace: &str, key: &str) -> rusqlite::Result<Option<MemoryEntry>> {
    conn.query_row("SELECT * FROM memory WHERE namespace = ? AND key = ?", params![namespace, key], to_entry).optional()
}

pub fn remember(namespace: &str, key: &str, value: Json, tags: Vec<String>, ttl_ms: Option<i64>) -> anyhow::Result<MemoryEntry> {
    with_db(|conn| {
        let now = now_ms();
        purge_expired_in(conn, now)?;
        let id = Uuid::new_v4().to_string();
        let expires_at = ttl_ms.map(|ttl| now + ttl);
        conn.execute(
            r#"INSERT INTO memory(id, namespace, key, value, tags, created_at, updated_at, expires_at)
               VALUES (?, ?, ?, ?, ?, ?, ?, ?)
               ON CONFLICT(namespace, key) DO UPDATE SET
                 value = excluded.value, tags = excluded.tags, updated_at = excluded.updated_at, expires_at = excluded.expires_at"#,
            params![id, namespace, key, value.to_string(), serde_json::to_string(&tags).unwrap_or_else(|_| "[]".into()), now, now, expires_at],
        )?;
        Ok(recall_in(conn, namespace, key)?.expect("memory entry exists after upsert"))
    })
}

pub fn recall(namespace: &str, key: &str) -> anyhow::Result<Option<MemoryEntry>> {
    with_db(|conn| {
        let now = now_ms();
        purge_expired_in(conn, now)?;
        Ok(recall_in(conn, namespace, key)?)
    })
}

pub fn forget(namespace: &str, key: &str) -> anyhow::Result<bool> {
    Ok(with_db(|conn| conn.execute("DELETE FROM memory WHERE namespace = ? AND key = ?", params![namespace, key]))? > 0)
}

pub fn list_memory(namespace: &str, tag: Option<&str>, limit: Option<i64>) -> anyhow::Result<Vec<MemoryEntry>> {
    with_db(|conn| {
        let now = now_ms();
        purge_expired_in(conn, now)?;
        let limit = limit.unwrap_or(100).clamp(1, 1000);
        let mut out = Vec::new();
        if let Some(tag) = tag {
            let mut stmt = conn.prepare(
                "SELECT * FROM memory WHERE namespace = ? AND EXISTS (SELECT 1 FROM json_each(memory.tags) WHERE json_each.value = ?) ORDER BY updated_at DESC LIMIT ?",
            )?;
            let rows = stmt.query_map(params![namespace, tag, limit], to_entry)?;
            for row in rows {
                out.push(row?);
            }
        } else {
            let mut stmt = conn.prepare("SELECT * FROM memory WHERE namespace = ? ORDER BY updated_at DESC LIMIT ?")?;
            let rows = stmt.query_map(params![namespace, limit], to_entry)?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
    })
}

/// Substring search across key + serialized value within a namespace.
pub fn search_memory(namespace: &str, query: &str, limit: i64) -> anyhow::Result<Vec<MemoryEntry>> {
    with_db(|conn| {
        let now = now_ms();
        purge_expired_in(conn, now)?;
        let escaped = query.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        let like = format!("%{escaped}%");
        let mut stmt = conn.prepare(
            r#"SELECT * FROM memory
               WHERE namespace = ? AND (key LIKE ? ESCAPE '\' OR value LIKE ? ESCAPE '\')
               ORDER BY updated_at DESC LIMIT ?"#,
        )?;
        let rows = stmt.query_map(params![namespace, like, like, limit.clamp(1, 1000)], to_entry)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    })
}
