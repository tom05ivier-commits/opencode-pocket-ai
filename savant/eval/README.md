# Savant coding eval

Measures pass@1: the model gets one attempt per task, and the attempt passes only
when its code runs the task's assertions successfully.

## Run

    python3 savant/eval/run_eval.py

Options:

    --tasks PATH        tasks JSONL (default: next to this README)
    --base-url URL      OpenAI-compatible endpoint (default: $OPENAI_BASE_URL or http://127.0.0.1:8772/v1)
    --model NAME        model id (default: $OPENAI_MODEL or tom05-flash-free)
    --api-key KEY       bearer token (default: $OPENAI_API_KEY)
    --limit N           run only the first N tasks
    --runs N            repeat the whole eval N times and report the mean
    --retries N         retries per task on request/bridge errors (default 2)
    --only IDS          run only the given comma-separated task ids
    --timeout SECONDS   per-request timeout
    --json-out PATH     write full results as JSON
    --system-file PATH  send a markdown file as the system prompt
                        (e.g. savant/BEHAVIOR.md) to measure the behavior contract

## Task format

    {"id": "two-sum", "prompt": "Write ...", "tests": "assert two_sum([2,7], 9) == [0,1]"}
    {"id": "rs-sum-even", "language": "rust", "prompt": "Write fn ...", "tests": "assert_eq!(...);"}

The model is asked for code only. The runner extracts the largest fenced code
block, appends the tests, and executes them in a subprocess with a timeout.
Python tasks run with the running interpreter; Rust tasks are compiled with
rustc (edition 2021) and executed, so rustc must be installed.

## Rules

- Never edit tasks to make a model pass; add new tasks instead.
- Keep the eval set out of training data (see savant/dataset/README.md).
- Report the measured pass@1, not the target.
- Results flagged as infrastructure errors (endpoint or bridge failures) are not model
  failures. The score stays strict (they count as failed attempts), but re-run them
  with --only before drawing conclusions.
