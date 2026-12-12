# moshi

OpenCode Pocket-AI wrapper CLI, written in Rust with no external crates.

`moshi` shells out to the `opencode` binary and wires the project's agents
(`reviewer`, `security-auditor`, `owner-ceo`) into short commands.

## Install

```sh
cargo install --path moshi
```

Or run it directly with `cargo run --manifest-path moshi/Cargo.toml -- <args>`.

## Usage

```text
moshi                          auto mode: pick the agent from the prompt
moshi <prompt...>              run a prompt with the default agent
moshi run <prompt...> [--agent <id>] [--model <provider/model>] [--auto] [--json]
moshi review [target]          read-only review with the reviewer agent
moshi audit [target]           security audit with the security-auditor agent
moshi owner <question...>      consult the owner-ceo profile
moshi auto <prompt...>         pick the agent automatically from keywords
moshi models                   list OpenCode models
moshi sessions                 list sessions
moshi status                   background service status
```

Examples:

```sh
moshi review src/
moshi audit .
moshi auto "review the diff for bugs"
moshi run --agent build --auto "fix the failing test"
```

Set `MOSHI_OPENCODE_BIN` if `opencode` is not on your `PATH`.

## License

Same as the repository: see [../LICENSE](../LICENSE).
