// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

//! Sandboxed filesystem tools rooted at policy.fsRoot. No symlink escape.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use tokio::fs;

use crate::agent::guardrails::{check_fs_path, GuardrailPolicy};
use crate::tools::registry::{handler, ToolDefinition};

const MAX_READ: u64 = 1_000_000;
const MAX_WRITE: usize = 1_000_000;
const MAX_LIST: usize = 1000;

async fn realpath_inside(root: &Path, target: &str) -> Result<PathBuf, String> {
    let lex = check_fs_path(root, target).map_err(|e| e.to_string())?;
    let real_root = fs::canonicalize(root).await.map_err(|e| e.to_string())?;
    match fs::canonicalize(&lex).await {
        Ok(real) => {
            if real != real_root && !real.starts_with(&real_root) {
                return Err(format!("symlink escapes sandbox: {target}"));
            }
            Ok(real)
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let mut cur = lex.parent().map(Path::to_path_buf);
            while let Some(dir) = cur {
                match fs::canonicalize(&dir).await {
                    Ok(real_cur) => {
                        if real_cur != real_root && !real_cur.starts_with(&real_root) {
                            return Err(format!("symlink escapes sandbox: {target}"));
                        }
                        return Ok(lex);
                    }
                    Err(err) if err.kind() == ErrorKind::NotFound => {
                        cur = dir.parent().map(Path::to_path_buf);
                    }
                    Err(err) => return Err(err.to_string()),
                }
            }
            Ok(lex)
        }
        Err(e) => Err(e.to_string()),
    }
}

pub fn fs_tools(policy: &GuardrailPolicy) -> Vec<ToolDefinition> {
    let root = policy.fs_root.clone();

    let read_root = root.clone();
    let fs_read = ToolDefinition {
        name: "fs_read".into(),
        description: "Read a UTF-8 text file inside the sandbox. Returns content + size.".into(),
        parameters: json!({
            "type": "object",
            "properties": { "path": { "type": "string" }, "maxBytes": { "type": "integer", "minimum": 1, "maximum": MAX_READ } },
            "required": ["path"], "additionalProperties": false
        }).as_object().cloned().unwrap_or_default(),
        risk: crate::types::RiskLevel::Read,
        timeout_ms: None,
        handler: handler(move |args, _ctx| {
            let root = read_root.clone();
            async move {
                let target = args.get("path").and_then(Value::as_str).ok_or("path required")?;
                let p = realpath_inside(&root, target).await?;
                let stat = fs::metadata(&p).await.map_err(|e| e.to_string())?;
                if !stat.is_file() {
                    return Err("not a file".into());
                }
                let max = args.get("maxBytes").and_then(Value::as_u64).map(|m| m.min(MAX_READ)).unwrap_or(MAX_READ);
                let buf = fs::read(&p).await.map_err(|e| e.to_string())?;
                Ok(json!({
                    "path": target,
                    "size": stat.len(),
                    "truncated": (buf.len() as u64) > max,
                    "content": String::from_utf8_lossy(&buf[..(buf.len() as u64).min(max) as usize]),
                }))
            }
        }),
    };

    let write_root = root.clone();
    let fs_write = ToolDefinition {
        name: "fs_write".into(),
        description: "Write UTF-8 text to a file inside the sandbox (creates parent dirs). Requires approval.".into(),
        parameters: json!({
            "type": "object",
            "properties": { "path": { "type": "string" }, "content": { "type": "string" }, "append": { "type": "boolean" } },
            "required": ["path", "content"], "additionalProperties": false
        }).as_object().cloned().unwrap_or_default(),
        risk: crate::types::RiskLevel::Write,
        timeout_ms: None,
        handler: handler(move |args, ctx| {
            let root = write_root.clone();
            async move {
                let target = args.get("path").and_then(Value::as_str).ok_or("path required")?.to_string();
                let content = args.get("content").and_then(Value::as_str).ok_or("content required")?.to_string();
                if content.len() > MAX_WRITE {
                    return Err("content too large".into());
                }
                let p = realpath_inside(&root, &target).await?;
                let approved = (ctx.request_approval)(format!("write file {target}"), json!({ "bytes": content.len() })).await;
                if !approved {
                    return Err("approval denied".into());
                }
                if let Some(parent) = p.parent() {
                    fs::create_dir_all(parent).await.map_err(|e| e.to_string())?;
                }
                let append = args.get("append").and_then(Value::as_bool).unwrap_or(false);
                if append {
                    use tokio::io::AsyncWriteExt;
                    let mut file = fs::OpenOptions::new().create(true).append(true).open(&p).await.map_err(|e| e.to_string())?;
                    file.write_all(content.as_bytes()).await.map_err(|e| e.to_string())?;
                } else {
                    fs::write(&p, content.as_bytes()).await.map_err(|e| e.to_string())?;
                }
                Ok(json!({ "path": target, "bytes": content.len(), "appended": append }))
            }
        }),
    };

    let list_root = root.clone();
    let fs_list = ToolDefinition {
        name: "fs_list".into(),
        description: "List entries in a directory inside the sandbox.".into(),
        parameters: json!({
            "type": "object",
            "properties": { "path": { "type": "string" } },
            "required": ["path"], "additionalProperties": false
        }).as_object().cloned().unwrap_or_default(),
        risk: crate::types::RiskLevel::Read,
        timeout_ms: None,
        handler: handler(move |args, _ctx| {
            let root = list_root.clone();
            async move {
                let target = args.get("path").and_then(Value::as_str).ok_or("path required")?;
                let p = realpath_inside(&root, target).await?;
                let mut dir = fs::read_dir(&p).await.map_err(|e| e.to_string())?;
                let mut entries: Vec<Value> = Vec::new();
                let mut total = 0usize;
                while let Some(entry) = dir.next_entry().await.map_err(|e| e.to_string())? {
                    total += 1;
                    if entries.len() >= MAX_LIST {
                        continue;
                    }
                    let file_type = entry.file_type().await.map_err(|e| e.to_string())?;
                    let size = entry.metadata().await.map(|m| m.len()).unwrap_or(0);
                    entries.push(json!({
                        "name": entry.file_name().to_string_lossy(),
                        "type": if file_type.is_dir() { "dir" } else if file_type.is_file() { "file" } else if file_type.is_symlink() { "symlink" } else { "other" },
                        "size": size,
                    }));
                }
                Ok(json!({ "path": target, "entries": entries, "truncated": total > MAX_LIST }))
            }
        }),
    };

    let stat_root = root;
    let fs_stat = ToolDefinition {
        name: "fs_stat".into(),
        description: "Stat a path inside the sandbox.".into(),
        parameters: json!({
            "type": "object",
            "properties": { "path": { "type": "string" } },
            "required": ["path"], "additionalProperties": false
        }).as_object().cloned().unwrap_or_default(),
        risk: crate::types::RiskLevel::Read,
        timeout_ms: None,
        handler: handler(move |args, _ctx| {
            let root = stat_root.clone();
            async move {
                let target = args.get("path").and_then(Value::as_str).ok_or("path required")?;
                let p = realpath_inside(&root, target).await?;
                let s = fs::metadata(&p).await.map_err(|e| e.to_string())?;
                let mtime_ms = s
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                #[cfg(unix)]
                let mode = {
                    use std::os::unix::fs::MetadataExt;
                    s.mode()
                };
                #[cfg(not(unix))]
                let mode = 0u32;
                Ok(json!({
                    "path": target,
                    "size": s.len(),
                    "isFile": s.is_file(),
                    "isDirectory": s.is_dir(),
                    "mtimeMs": mtime_ms,
                    "mode": mode,
                }))
            }
        }),
    };

    vec![fs_read, fs_write, fs_list, fs_stat]
}
