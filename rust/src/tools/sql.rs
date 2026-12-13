// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

//! Read-only SQL tool over the internal store. Read-only enforced.

use serde_json::{json, Map, Value};

use crate::agent::guardrails::{check_sql, GuardrailPolicy};
use crate::store::db::with_db;
use crate::tools::registry::{handler, ToolDefinition};

const MAX_ROWS: usize = 1000;

fn json_to_sql(v: &Value) -> rusqlite::types::Value {
    use rusqlite::types::Value as Sql;
    match v {
        Value::Null => Sql::Null,
        Value::Bool(b) => Sql::Integer(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Sql::Integer(i)
            } else {
                Sql::Real(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => Sql::Text(s.clone()),
        other => Sql::Text(other.to_string()),
    }
}

pub fn sql_tool(policy: &GuardrailPolicy) -> ToolDefinition {
    let policy = policy.clone();
    ToolDefinition {
        name: "sql_query".into(),
        description: "Run a read-only SQL query (SELECT/WITH/EXPLAIN) against the internal SQLite store. Returns up to 1000 rows. Multiple statements and mutating keywords are rejected.".into(),
        parameters: json!({
            "type": "object",
            "properties": { "sql": { "type": "string" }, "params": { "type": "array" } },
            "required": ["sql"], "additionalProperties": false
        }).as_object().cloned().unwrap_or_default(),
        risk: crate::types::RiskLevel::Read,
        timeout_ms: None,
        handler: handler(move |args, _ctx| {
            let policy = policy.clone();
            async move {
                let sql = args.get("sql").and_then(Value::as_str).ok_or("sql required")?;
                check_sql(sql, policy.sql_read_only).map_err(|e| e.to_string())?;
                let sql_params: Vec<rusqlite::types::Value> = args
                    .get("params")
                    .and_then(Value::as_array)
                    .map(|arr| arr.iter().map(json_to_sql).collect())
                    .unwrap_or_default();

                with_db(|conn| {
                    let mut stmt = conn.prepare(sql)?;
                    let names: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
                    let mut rows = stmt.query(rusqlite::params_from_iter(sql_params))?;
                    let mut out: Vec<Value> = Vec::new();
                    let mut total: i64 = 0;
                    while let Some(row) = rows.next()? {
                        total += 1;
                        if out.len() >= MAX_ROWS {
                            continue;
                        }
                        let mut obj = Map::new();
                        for (i, name) in names.iter().enumerate() {
                            let value = match row.get_ref(i)? {
                                rusqlite::types::ValueRef::Null => Value::Null,
                                rusqlite::types::ValueRef::Integer(n) => json!(n),
                                rusqlite::types::ValueRef::Real(f) => json!(f),
                                rusqlite::types::ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
                                rusqlite::types::ValueRef::Blob(b) => json!(hex::encode(b)),
                            };
                            obj.insert(name.clone(), value);
                        }
                        out.push(Value::Object(obj));
                    }
                    Ok::<_, rusqlite::Error>(json!({ "rows": out, "rowCount": total, "truncated": total > MAX_ROWS as i64 }))
                })
                .map_err(|e| e.to_string())
            }
        }),
    }
}
