---
name: OpenCode Native
description: Build or edit native OpenCode V2 config, agents, commands, and skills without deprecated V1 fields. Use when asked about OpenCode itself, opencode.json(c), agents, permissions, MCP servers, providers, or V1-to-V2 migration.
---

# OpenCode Native (V2)

Source of truth: https://opencode.ai/docs/ (fetch the linked page before editing config).

## Where things live

- Project config: `opencode.jsonc` in the project root, or `.opencode/opencode.jsonc`. Pick one form per directory tree.
- Global config: `~/.config/opencode/opencode.jsonc`
- CLI/TUI preferences only: `~/.config/opencode/cli.json` — never put terminal settings in `opencode.jsonc`.
- Agents: `.opencode/agents/<name>.md` or `agents` in config. Modes: `primary`, `subagent`, `all`.
- Commands: `.opencode/commands/<name>.md`; the Markdown body is the template (`$ARGUMENTS`, `$1`, `$2`). Do not put `template` in frontmatter.
- Skills: `.opencode/skills/<id>/SKILL.md`; the ID comes from the path, `description` makes it discoverable.
- Project instructions: `AGENTS.md` in the root.

## Rules

- Always keep `"$schema": "https://opencode.ai/config.json"` in config examples.
- Permissions are ordered `[{action, resource, effect}]` rules; the last match wins. V2 actions: `shell`, `edit`, `read`, `subagent`, `skill`, `webfetch`, `websearch`. Effects: `allow`, `ask`, `deny`.
- Never use V1 fields in new V2 config: `permission`, `bash`, `task`, `temperature`, `top_p`, `prompt`, `tools`, `disable`, `maxSteps`. Use `permissions`, `step`/`steps` where documented, and the Markdown body as an agent's `system` prompt.
- Models use `provider/model`, optionally `provider/model#variant` for agents and commands.
- Secrets: use `{env:VAR_NAME}` or `{file:~/.secrets/name}` substitution. Never inline API keys.
- MCP servers go under `mcp.servers`. Prefer `opencode mcp add <name> --global --url <url>` so unrelated config is preserved.
- Config changes reload live. Do not tell the user to restart OpenCode after editing config; `/reload` forces a full reload. Restart the service (`opencode service restart`) only if it is stuck.
- Preserve unrelated settings when editing an existing config. Never guess field shapes — check the docs/schema first.
