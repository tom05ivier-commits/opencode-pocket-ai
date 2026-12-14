# SubQ Savant 1.4 Free

Coding-accuracy focused profile by Tomi Vier (Owner/CEO), developed inside
`opencode-pocket-ai`.

    savant/
    ├── SPEC.md            capabilities, accuracy targets, limits, roadmap
    ├── dataset/           seed instruction data + quality rules
    └── eval/              pass@1 coding eval harness

OpenCode integration:

    .opencode/agents/savant.md        coding-accuracy agent profile
    .opencode/commands/savant-eval.md /savant-eval command

Quick start:

    python3 savant/eval/run_eval.py

Honest scope: this repository develops the profile, data, evals, and tooling.
It cannot train or change model weights, and no GPU training happens here.
