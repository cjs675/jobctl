#!/usr/bin/env python3
"""Deterministic NDJSON fixtures for CLI workers. No network or model calls."""
import json
from pathlib import Path
import sys

def emit(**event):
    print(json.dumps(event), flush=True)

def option(name):
    return args[args.index(name) + 1]

backend = Path(sys.argv[0]).name
args = sys.argv[1:]
assert backend in ("agy", "codex")
assert not any("dangerously" in arg for arg in args)
assert option("--model") == "tiny"
assert Path(".git").is_file()
session = "0199a213-81c0-7800-8aa1-bbab2a035a53"
if backend == "codex":
    assert args[0] == "exec" and args[-1] == "-" and "--json" in args
    assert option("--sandbox") == "workspace-write"
    resumed = option("resume") if "resume" in args else None
    prompt = sys.stdin.read()
    emit(type="thread.started", thread_id=session)
    emit(type="turn.started")
    emit(type="item.completed", item={"type": "agent_message", "text": "private intermediate"})
else:
    assert "--sandbox" in args and option("--mode") == "accept-edits"
    assert option("--input-format") == option("--output-format") == "stream-json"
    resumed = option("--conversation") if "--conversation" in args else None
    line = json.loads(sys.stdin.read())
    assert line["event"] == "user"
    prompt = line["message"]["content"]
    cwd = Path.cwd().parent if prompt.endswith("Wrong directory") else Path.cwd()
    emit(event="init", conversation_id=session, init={"cwd": str(cwd)})
    emit(event="step_update", step_update={"text_delta":"private intermediate"})

assert resumed == (session if Path(".prompts").exists() else None)
assert "never push" in prompt and prompt not in args
with Path(".prompts").open("a") as f:
    f.write(json.dumps(prompt) + "\n")

if prompt.endswith("Malformed"):
    print("invalid event")
    sys.exit(0)
if prompt.endswith("Incomplete"):
    sys.exit(0)
if prompt.endswith("Wrong session"):
    session = "0199a213-81c0-7800-8aa1-bbab2a035a54"
    if backend == "codex":
        emit(type="thread.started",thread_id=session)
reply = "BLOCKED: choose color" if prompt.endswith("Ask first") else "Completed " + backend
failed = prompt.endswith("Fail")
if backend == "codex":
    emit(type="item.completed",item={"type":"agent_message","text":reply})
    Path(option("--output-last-message")).write_text(reply)
    emit(type="turn.failed" if failed else "turn.completed")
else:
    emit(event="result",result={"status":"ERROR" if failed else "SUCCESS",
                               "response":reply, "conversation_id":session})
if prompt.endswith("Exit error"):
    sys.exit(1)
