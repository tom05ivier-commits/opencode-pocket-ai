# opencode-pocket-ai

OpenCode Pocket-AI, upgraded with a native OpenCode V2 configuration. No V1 fields.

This repository currently contains the native OpenCode setup — project config, agents, commands, and a skill — ready to use or extend with app code. Customise the model in `opencode.jsonc` before use (see below).

## Structure

```text
opencode.jsonc                                project config (schema-validated)
AGENTS.md                                     project instructions, loaded automatically
.opencode/
├── agents/
│   ├── reviewer.md                           read-only subagent: correctness/security/tests
│   ├── security-auditor.md                   read-only subagent: secrets, malware indicators, firewall/network exposure
│   └── owner-ceo.md                          consultative Owner/CEO profile (no authority, read-only)
├── commands/
│   ├── review.md                             /review <target>
│   └── audit.md                              /audit <target>
└── skills/
    └── opencode-native/
        └── SKILL.md                          how agents should edit native V2 config
moshi/                                        Rust wrapper CLI for this project (see moshi/README.md)
```

## Use it

1. Set a model you have access to in `opencode.jsonc` (uncomment `model`), or pick one in the TUI with `/models`:
   ```jsonc
   "model": "provider/model-id"
   ```
2. Open OpenCode in this directory. Config, agents, commands, and skills reload live on save — no restart needed. `/reload` forces a full reload.
3. Try `/review src/...` or `/audit .` in the TUI. Ask the primary agent e.g. "use the reviewer subagent on my current changes".

## Defaults baked in

- Shell commands ask first, except read-only `git status/diff/log`. `git push`, `rm -rf`, and `sudo` are denied by permission rules (edit `opencode.jsonc` to relax).
- Reads of `.env*` ask first; `*.env.example` is allowed.
- This config is project-local. For settings in every project, copy the shape to `~/.config/opencode/opencode.jsonc`. TUI/keybind/theme settings belong in `~/.config/opencode/cli.json`, not here.

Docs: https://opencode.ai/docs/config · https://opencode.ai/docs/agents · https://opencode.ai/docs/permissions

## moshi CLI

`moshi` is a dependency-free Rust CLI wrapping `opencode` with this project's agents:

```sh
cargo install --path moshi
moshi            # auto mode
moshi review .   # reviewer agent
moshi audit .    # security-auditor agent
```

## License

Custom license by Tomi vier (Owner CEO): free use of all OpenCode models for users of this project, and 40% of revenue generated with it goes to the copyright holder. See [LICENSE](LICENSE).
