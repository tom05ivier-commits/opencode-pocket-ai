// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

//! SQLite persistence (WAL, foreign keys, busy timeout), singleton connection.

use std::path::Path;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, Transaction};

const MIGRATIONS: &[&str] = &[
    // v1: core schema
    r#"
    CREATE TABLE IF NOT EXISTS tasks (
      id TEXT PRIMARY KEY,
      kind TEXT NOT NULL,
      payload TEXT NOT NULL DEFAULT '{}',
      status TEXT NOT NULL DEFAULT 'pending',
      priority INTEGER NOT NULL DEFAULT 0,
      attempts INTEGER NOT NULL DEFAULT 0,
      max_attempts INTEGER NOT NULL DEFAULT 5,
      run_at INTEGER NOT NULL,
      created_at INTEGER NOT NULL,
      updated_at INTEGER NOT NULL,
      lease_owner TEXT,
      lease_expires_at INTEGER,
      result TEXT,
      error TEXT,
      idempotency_key TEXT UNIQUE,
      parent_id TEXT,
      tags TEXT NOT NULL DEFAULT '[]'
    );
    CREATE INDEX IF NOT EXISTS idx_tasks_claim ON tasks(status, run_at, priority DESC, created_at);
    CREATE INDEX IF NOT EXISTS idx_tasks_lease ON tasks(status, lease_expires_at);
    CREATE INDEX IF NOT EXISTS idx_tasks_parent ON tasks(parent_id);

    CREATE TABLE IF NOT EXISTS task_events (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      task_id TEXT NOT NULL,
      type TEXT NOT NULL,
      at INTEGER NOT NULL,
      data TEXT NOT NULL DEFAULT '{}'
    );
    CREATE INDEX IF NOT EXISTS idx_task_events_task ON task_events(task_id, id);

    CREATE TABLE IF NOT EXISTS memory (
      id TEXT PRIMARY KEY,
      namespace TEXT NOT NULL,
      key TEXT NOT NULL,
      value TEXT NOT NULL,
      tags TEXT NOT NULL DEFAULT '[]',
      created_at INTEGER NOT NULL,
      updated_at INTEGER NOT NULL,
      expires_at INTEGER,
      UNIQUE(namespace, key)
    );
    CREATE INDEX IF NOT EXISTS idx_memory_ns ON memory(namespace, updated_at DESC);
    CREATE INDEX IF NOT EXISTS idx_memory_exp ON memory(expires_at);

    CREATE TABLE IF NOT EXISTS events (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      type TEXT NOT NULL,
      at INTEGER NOT NULL,
      source TEXT NOT NULL DEFAULT 'system',
      data TEXT NOT NULL DEFAULT '{}'
    );
    CREATE INDEX IF NOT EXISTS idx_events_type ON events(type, id);
    CREATE INDEX IF NOT EXISTS idx_events_at ON events(at);

    CREATE TABLE IF NOT EXISTS audit (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      at INTEGER NOT NULL,
      actor TEXT NOT NULL,
      action TEXT NOT NULL,
      resource TEXT NOT NULL,
      detail TEXT NOT NULL DEFAULT '{}',
      prev_hash TEXT NOT NULL,
      hash TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_audit_at ON audit(at);

    CREATE TABLE IF NOT EXISTS kv (
      key TEXT PRIMARY KEY,
      value TEXT NOT NULL
    );
    "#,
];

static DB: OnceLock<Mutex<Option<Connection>>> = OnceLock::new();

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn open_db(path: &str) -> rusqlite::Result<Connection> {
    if path != ":memory:" {
        if let Some(parent) = Path::new(path).parent() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    let conn = Connection::open(path)?;
    let _: String = conn.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
    conn.execute_batch("PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;")?;
    migrate(&conn)?;
    Ok(conn)
}

fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS schema_migrations (version INTEGER PRIMARY KEY, applied_at INTEGER NOT NULL);")?;
    let v: i64 = conn.query_row("SELECT COALESCE(MAX(version), 0) FROM schema_migrations", [], |r| r.get(0))?;
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(v.max(0) as usize) {
        conn.execute_batch(sql)?;
        conn.execute(
            "INSERT INTO schema_migrations(version, applied_at) VALUES (?, ?)",
            rusqlite::params![(i + 1) as i64, now_ms()],
        )?;
    }
    Ok(())
}

pub fn init_db(path: &str) -> rusqlite::Result<()> {
    let conn = open_db(path)?;
    let slot = DB.get_or_init(|| Mutex::new(None));
    *slot.lock().unwrap() = Some(conn);
    Ok(())
}

pub fn get_db() -> MutexGuard<'static, Option<Connection>> {
    DB.get().expect("database not initialised: call init_db() first").lock().unwrap()
}

/// Run a closure with exclusive access to the connection.
pub fn with_db<T>(f: impl FnOnce(&mut Connection) -> T) -> T {
    let mut guard = get_db();
    let conn = guard.as_mut().expect("database not initialised: call init_db() first");
    f(conn)
}

/// Run a closure inside a transaction; rolls back on error.
pub fn with_tx<T>(f: impl FnOnce(&Transaction<'_>) -> anyhow::Result<T>) -> anyhow::Result<T> {
    with_db(|conn| {
        let tx = conn.transaction()?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    })
}

pub fn close_db() {
    if let Some(slot) = DB.get() {
        if let Ok(mut guard) = slot.lock() {
            if let Some(conn) = guard.take() {
                let _ = conn.close();
            }
        }
    }
}
