# Savant dataset

Instruction/response pairs for coding-accuracy work. One JSON object per line:

    {"id": "py-debug-off-by-one", "language": "python", "instruction": "...", "response": "..."}

## Quality rules

- Every response must be verifiable: code compiles or the included test passes.
- No secrets, personal data, or proprietary code.
- Keep the eval set (`savant/eval/tasks.jsonl`) out of this file; eval leakage invalidates the score.
- Prefer small, focused examples over long tutorials.
- When a response fixes a bug, state the root cause in one line before the code.

## Extending

Append new lines to `seed.jsonl`, then validate:

    python3 -c "import json; [json.loads(l) for l in open('savant/dataset/seed.jsonl')]"
