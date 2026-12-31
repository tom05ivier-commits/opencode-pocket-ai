# moshi

OpenCode Pocket-AI wrapper CLI, written in Rust with no external crates.

`moshi` shells out to the `opencode` binary and wires the project's agents
(`reviewer`, `security-auditor`, `owner-ceo`) into short commands.

It can also act as a single launcher for an optional Pocket stack:
OpenCode for project work, GitHub Copilot CLI as an alternative backend,
tmux for persistent sessions, proot-distro for isolated Linux userspace,
and Docker when available.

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
moshi copilot [args...]        run GitHub Copilot CLI
moshi tmux [args...]           run tmux
moshi proot [distro] [args...] run proot-distro
moshi docker [args...]         run Docker
moshi stack                    detect the integrated pocket stack
```

For proot-distro, `moshi proot <distro> [command...]` opens the distro via
`proot-distro login <distro>`. Existing subcommands are forwarded unchanged.

Examples:

```sh
moshi review src/
moshi audit .
moshi auto "review the diff for bugs"
moshi run --agent build --auto "fix the failing test"
```

Set `MOSHI_OPENCODE_BIN` if `opencode` is not on your `PATH`.

Optional binaries can be overridden with `MOSHI_COPILOT_BIN`,
`MOSHI_TMUX_BIN`, `MOSHI_PROOT_BIN`, and `MOSHI_DOCKER_BIN`.

## License

Same as the repository: see [../LICENSE](../LICENSE).
