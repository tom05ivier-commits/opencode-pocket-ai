# SubQ Savant 1.4 Free

Coding-accuracy focused profile by Tomi Vier (Owner/CEO), developed inside
`opencode-pocket-ai`.

    savant/
    ├── SPEC.md            capabilities, accuracy targets, limits, roadmap
    ├── BEHAVIOR.md        ordered behavior contract (correctness first)
    ├── dataset/           seed instruction data + quality rules
    └── eval/              pass@1 coding eval harness

OpenCode integration:

    .opencode/agents/savant.md          coding-accuracy agent profile
    .opencode/commands/savant-eval.md   /savant-eval command
    .opencode/commands/savant-behavior.md /savant-behavior command

Quick start:

    python3 savant/eval/run_eval.py
    python3 savant/eval/run_eval.py --system-file savant/BEHAVIOR.md

Honest scope: this repository develops the profile, data, evals, and tooling.
It cannot train or change model weights, and no GPU training happens here.
