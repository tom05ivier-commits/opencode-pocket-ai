#!/usr/bin/env python3
# SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
# Copyright (c) 2026 Tomi Vier (Owner/CEO)
"""Savant coding eval: pass@1 over JSONL tasks using an OpenAI-compatible endpoint."""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
import tempfile
import textwrap
import time
import urllib.request

TICK = chr(96)
FENCE = re.compile(TICK * 3 + r"(?:python|py|rust|rs|ts|typescript|sql)?\s*\n(.*?)" + TICK * 3, re.S)


def load_tasks(path: str) -> list[dict]:
    tasks = []
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            line = line.strip()
            if line:
                tasks.append(json.loads(line))
    return tasks


def chat(base_url: str, api_key: str | None, model: str, prompt: str, timeout: float, system: str = "") -> str:
    url = base_url.rstrip("/") + "/chat/completions"
    messages = []
    if system:
        messages.append({"role": "system", "content": system})
    messages.append({"role": "user", "content": prompt})
    body = json.dumps({
        "model": model,
        "messages": messages,
        "temperature": 0,
    }).encode("utf-8")
    headers = {"Content-Type": "application/json"}
    if api_key:
        headers["Authorization"] = f"Bearer {api_key}"
    request = urllib.request.Request(url, data=body, headers=headers, method="POST")
    with urllib.request.urlopen(request, timeout=timeout) as response:
        payload = json.loads(response.read())
    choices = payload.get("choices") or []
    if not choices:
        raise RuntimeError(f"no choices in response: {payload}")
    return choices[0].get("message", {}).get("content") or ""


def extract_code(text: str) -> str:
    blocks = FENCE.findall(text)
    if blocks:
        return max(blocks, key=len)
    return text


def run_python_tests(code: str, tests: str, timeout: float) -> tuple[bool, str]:
    with tempfile.TemporaryDirectory() as workdir:
        path = os.path.join(workdir, "solution_test.py")
        with open(path, "w", encoding="utf-8") as handle:
            handle.write(code + "\n\n" + tests + "\n")
        try:
            proc = subprocess.run([sys.executable, path], capture_output=True, text=True, timeout=timeout, cwd=workdir)
        except subprocess.TimeoutExpired:
            return False, "timeout"
        output = (proc.stdout + proc.stderr)[-1500:]
        return proc.returncode == 0, output


def run_rust_tests(code: str, tests: str, timeout: float) -> tuple[bool, str]:
    with tempfile.TemporaryDirectory() as workdir:
        src = os.path.join(workdir, "main.rs")
        binary = os.path.join(workdir, "solution")
        with open(src, "w", encoding="utf-8") as handle:
            handle.write(code + "\n\nfn main() {\n" + textwrap.indent(tests, "    ") + "\n}\n")
        try:
            compile_proc = subprocess.run(
                ["rustc", "--edition", "2021", "-O", src, "-o", binary],
                capture_output=True, text=True, timeout=timeout, cwd=workdir,
            )
        except FileNotFoundError:
            return False, "rustc not installed"
        except subprocess.TimeoutExpired:
            return False, "compile timeout"
        if compile_proc.returncode != 0:
            return False, ("compile error: " + compile_proc.stdout + compile_proc.stderr)[-1500:]
        try:
            run_proc = subprocess.run([binary], capture_output=True, text=True, timeout=timeout, cwd=workdir)
        except subprocess.TimeoutExpired:
            return False, "timeout"
        output = (run_proc.stdout + run_proc.stderr)[-1500:]
        return run_proc.returncode == 0, output


def run_tests(code: str, tests: str, language: str, timeout: float) -> tuple[bool, str]:
    if language == "rust":
        return run_rust_tests(code, tests, timeout)
    return run_python_tests(code, tests, timeout)


def ask(args, prompt: str) -> tuple[str, bool]:
    """Return (reply, infra_error). Retries transient request and bridge errors."""
    last = ""
    for attempt in range(max(1, args.retries + 1)):
        try:
            reply = chat(args.base_url, args.api_key, args.model, prompt, args.timeout, args.system_text)
        except Exception as exc:  # noqa: BLE001
            last = f"request failed: {type(exc).__name__}: {exc}"
            time.sleep(min(2 * (attempt + 1), 5))
            continue
        if reply.lstrip().lower().startswith("[bridge error]"):
            last = reply
            time.sleep(min(2 * (attempt + 1), 5))
            continue
        return reply, False
    return last, True


def run_once(tasks: list[dict], args) -> tuple[list[dict], float]:
    results = []
    passed = 0
    for task in tasks:
        started = time.time()
        language = task.get("language", "python")
        instruction = "Answer with Rust code only" if language == "rust" else "Answer with Python code only"
        prompt = task["prompt"].strip() + f"\n\n{instruction}, in one fenced code block. Do not add a main function." if language == "rust" else task["prompt"].strip() + f"\n\n{instruction}, in one fenced code block."
        reply, infra = ask(args, prompt)
        code = extract_code(reply)
        if infra:
            ok, output = False, reply
        else:
            try:
                ok, output = run_tests(code, task["tests"], language, args.test_timeout)
            except Exception as exc:  # noqa: BLE001
                ok, output = False, f"test harness failed: {type(exc).__name__}: {exc}"
        elapsed = time.time() - started
        if ok:
            passed += 1
        results.append({"id": task["id"], "language": language, "ok": ok, "infra": infra, "seconds": round(elapsed, 2), "code": code, "output": output})
        status = "PASS" if ok else "FAIL"
        detail = "" if ok else " -> " + (output.strip().splitlines() or [""])[-1][:160]
        print(f"{status} {task['id']} ({elapsed:.1f}s){detail}", flush=True)
    score = passed / len(results) if results else 0.0
    return results, score


def main() -> int:
    here = os.path.dirname(os.path.abspath(__file__))
    parser = argparse.ArgumentParser(description="Savant coding eval (pass@1)")
    parser.add_argument("--tasks", default=os.path.join(here, "tasks.jsonl"))
    parser.add_argument("--base-url", default=os.environ.get("OPENAI_BASE_URL", "http://127.0.0.1:8772/v1"))
    parser.add_argument("--model", default=os.environ.get("OPENAI_MODEL", "tom05-flash-free"))
    parser.add_argument("--api-key", default=os.environ.get("OPENAI_API_KEY"))
    parser.add_argument("--limit", type=int, default=0)
    parser.add_argument("--runs", type=int, default=1)
    parser.add_argument("--retries", type=int, default=2)
    parser.add_argument("--only", default="")
    parser.add_argument("--timeout", type=float, default=180.0)
    parser.add_argument("--test-timeout", type=float, default=15.0)
    parser.add_argument("--json-out", default="")
    parser.add_argument("--system-file", default="", help="Markdown file sent as the system prompt (e.g. savant/BEHAVIOR.md)")
    args = parser.parse_args()

    args.system_text = ""
    if args.system_file:
        with open(args.system_file, encoding="utf-8") as handle:
            args.system_text = handle.read().strip()

    tasks = load_tasks(args.tasks)
    if args.only:
        wanted = {item.strip() for item in args.only.split(",") if item.strip()}
        tasks = [task for task in tasks if task["id"] in wanted]
    if args.limit:
        tasks = tasks[: args.limit]
    if not tasks:
        print("no tasks", file=sys.stderr)
        return 2

    runs = max(1, args.runs)
    run_scores = []
    all_runs = []
    for run_index in range(runs):
        if runs > 1:
            print(f"\n=== run {run_index + 1}/{runs} ===")
        results, score = run_once(tasks, args)
        run_scores.append(score)
        all_runs.append(results)
        print(f"pass@1 run {run_index + 1} = {score:.2f}")

    mean = sum(run_scores) / len(run_scores)
    print(f"\nmean pass@1 over {runs} run(s) = {mean:.2f}")
    infra_count = sum(1 for run in all_runs for result in run if result.get("infra"))
    if infra_count:
        infra_ids = sorted({result["id"] for run in all_runs for result in run if result.get("infra")})
        print(f"note: {infra_count} task result(s) hit infrastructure errors (not model failures): {', '.join(infra_ids)}")
        print(f"      rerun them with: --only {','.join(infra_ids)}")
    if args.json_out:
        with open(args.json_out, "w", encoding="utf-8") as handle:
            json.dump({"model": args.model, "base_url": args.base_url, "system_file": args.system_file, "runs": runs, "mean_pass_at_1": mean, "run_scores": run_scores, "infra_errors": infra_count, "results": all_runs}, handle, indent=2)
        print(f"results written to {args.json_out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
