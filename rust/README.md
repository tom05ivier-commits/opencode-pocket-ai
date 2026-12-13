# ai-sol-opencode (Rust)

Full Rust port of ai-sol-opencode-god (TypeScript). Same behavior: durable SQLite task queue, LLM agent loop with guardrailed tools, worker pool, cron scheduler, audit hash chain, and an HTTP API.

## Modules

    src/main.rs            bootstrap: config, db, registry, llm, worker, scheduler, server
    src/bin/add_task.rs    CLI to enqueue a task
    src/config.rs          env-driven config
    src/types.rs           domain types
    src/logger.rs          JSON logger with secret redaction
    src/metrics.rs         Prometheus metrics registry
    src/llm.rs             OpenAI-compatible chat client (retries, fallback)
    src/store/             SQLite: db, tasks, events, memory, audit
    src/agent/             agent loop, guardrails, worker pool, scheduler
    src/tools/             tool registry and tools: basic, fs, http, sql, memory, evm
    src/server/app.rs      HTTP API (axum)

## Build and run

    cd rust
    cargo build --release
    ./target/release/ai-sol-opencode

    # enqueue a task
    cargo run --bin add-task -- agent.run --payload '{"goal":"say hello"}' --priority 5

Config is read from the environment, same names as the TypeScript version: AGENTY_PORT/PORT, HOST, API_KEY/AGENTY_API_TOKEN, LLM_URL/LLM_BASE_URL, LLM_KEY/LLM_API_KEY, LLM_MODEL, DB_PATH, FS_SANDBOX, EVM_RPC/EVM_RPC_URL, and so on.

## HTTP API

    GET  /health   GET /ready   GET /metrics   GET /metrics.json
    POST /tasks    GET  /tasks   GET /tasks/:id   GET /tasks/:id/events
    POST /tasks/:id/cancel       POST /tasks/:id/retry
    POST /agent/run              POST /agent/tasks
    POST /memory   GET  /memory/:ns   GET/DELETE /memory/:ns/:key
    GET  /audit    GET  /audit/verify  GET /events

## Notes

- SQLite is accessed through one shared connection guarded by a mutex; transactions use store::db::with_tx.
- The EVM tool uses tiny-keccak for Keccak-256 and num-bigint for ABI encoding and unit conversion.
- Same sandbox and SSRF guardrails as the TypeScript version; no shell tool is exposed.
