# Savant eval results

Measured scores only. Never copy a target here.

| Date | Model | Eval set | Runs | pass@1 |
| --- | --- | --- | --- | --- |
| 2026-12-14 | tom05-flash-free (hy4-flash-free via 8772) | 8 Python tasks (v1) | 1 | 1.00 |
| 2026-12-21 | tom05-flash-free (hy4-flash-free via 8772) | 30 tasks (18 Python + 12 Rust) | 1 | 0.93 |

## Notes on the 30-task run

- 28/30 passed. The two failures (rs-binary-search, rs-parse-list) were infrastructure
  errors: the bridge replied "[bridge error] gagal" instead of code. They are not model
  failures, but they count as failed attempts in the strict score.
- Re-run with: python3 savant/eval/run_eval.py --only rs-binary-search,rs-parse-list
  Result: both PASS (1.00) once the endpoint was healthy, so all 30 tasks pass when infrastructure is up.
- Strict score stays 0.93 for the record; do not replace it with the rerun number.
- Small samples saturate quickly; use --runs 3 for a more stable number.
