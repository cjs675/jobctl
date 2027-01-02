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
assert backend in ("agy", "codex", "claude", "hermes", "amp", "pi", "omp", "copilot")
assert not any("dangerously" in arg or "yolo" in arg for arg in args)
if backend == "amp" and "threads" in args:
    assert "--mode" not in args
else:
    assert option("--mode" if backend == "amp" else "--model") == "tiny"
assert Path(".git").is_file()
session = "0199a213-81c0-7800-8aa1-bbab2a035a53"
prompt = sys.stdin.read()
resumed = option("--resume") if "--resume" in args else None
if backend == "codex":
    assert args[0] == "exec" and args[-1] == "-" and "--json" in args
    assert option("--sandbox") == "workspace-write"
    resumed = option("resume") if "resume" in args else None
    emit(type="thread.started", thread_id=session)
    emit(type="turn.started")
    if prompt.endswith("Signals"):
        emit(type="item.started", item={"type": "command_execution", "command": "private tool"})
        emit(type="item.completed", item={"type": "command_execution", "command": "private tool"})
        emit(type="item.completed", item={"type": "mcp_tool_call", "arguments": "private tool"})
        emit(type="item.completed", item={"type": "agent_message", "text": "private first"})
    emit(type="item.completed", item={"type": "agent_message", "text": "private intermediate"})
elif backend == "hermes":
    assert args[0] == "chat" and option("--query-file") == "-"
    assert option("--format") == "stream-json" and Path(option("--in")) == Path.cwd()
    session = "20261230_120000_a1b2c3"
    emit(type="system", subtype="init", session_id="")
    emit(type="text", text="private intermediate")
elif backend in ("pi", "omp"):
    assert option("--mode") == "json" and "--no-session" not in args
    resumed = option("--session") if "--session" in args else None
    cwd = Path.cwd().parent if prompt.endswith("Wrong directory") else Path.cwd()
    emit(type="session", id=session, cwd=str(cwd), version=3)
    emit(type="agent_start")
    partial = dict(role="assistant", stopReason="stop",
                   content=[dict(type="text", text="private intermediate")])
    if backend == "pi":
        emit(type="agent_end", messages=[partial], willRetry=True)
        if prompt.endswith("Retry pending"):
            sys.exit(0)
        emit(type="agent_start")
    else:
        emit(type="agent_end", messages=[partial], isTerminal=False, yielded=False)
        if prompt.endswith("Paused"):
            sys.exit(0)
elif backend == "copilot":
    assert option("--output-format") == "json"
    opted_in = prompt.endswith("Trusted daemon")
    assert ("--allow-all-tools" in args) == opted_in
    assert ("--allow-all-paths" in args) == opted_in
    assert "--allow-all" not in args
    assert "--no-ask-user" in args and "--allow-all-urls" not in args
    resumed = next((arg.split("=", 1)[1] for arg in args if arg.startswith("--resume=")), None)
    cwd = Path.cwd().parent if prompt.endswith("Wrong directory") else Path.cwd()
    if resumed:
        data = {"context": {"cwd": str(cwd)}}
        if prompt.endswith("Conflicting resume"):
            data["sessionId"] = "other"
        elif prompt.endswith("Verified resume"):
            data["sessionId"] = session
        emit(type="session.resume", data=data)
    else:
        emit(type="session.start", data={"sessionId": session, "context": {"cwd": str(cwd)}})
    emit(type="assistant.message", data={"phase": "final_answer", "content": "private intermediate"})
else:
    if backend == "agy":
        assert "--sandbox" in args and option("--mode") == "accept-edits"
        assert option("--input-format") == option("--output-format") == "stream-json"
        resumed = option("--conversation") if "--conversation" in args else None
        line = json.loads(prompt)
        assert line["event"] == "user"
        prompt = line["message"]["content"]
    elif backend == "amp":
        assert "--execute" in args and "--stream-json" in args and "--stream-json-input" in args
        session = "T-" + session
        if "threads" in args:
            assert args[args.index("threads") + 1] == "continue"
            resumed = option("continue")
        else:
            assert option("--visibility") == "private" and option("--executor") == "local"
        line = json.loads(prompt)
        assert line["type"] == "user" and line["message"]["role"] == "user"
        prompt = line["message"]["content"][0]["text"]
    else:
        assert "--print" in args and "--verbose" in args
        assert option("--output-format") == "stream-json"
        assert option("--permission-mode") == "acceptEdits"
    cwd = Path.cwd().parent if prompt.endswith("Wrong directory") else Path.cwd()
    if backend == "agy":
        emit(event="init", conversation_id=session, init={"cwd": str(cwd)})
        emit(event="step_update", step_update={"text_delta": "private intermediate"})
    else:
        emit(type="system", subtype="init", session_id=session, cwd=str(cwd))
        emit(type="assistant", message={"content": "private intermediate"})

assert resumed == (session if Path(".prompts").exists() else None)
assert "never push" in prompt and prompt not in args
with Path(".prompts").open("a") as f:
    f.write(json.dumps(prompt) + "\n")

if prompt.endswith("Hold with child"):
    import signal
    import subprocess
    import time
    # The worker exits on TERM, but its child stays in the same process group.
    subprocess.Popen([sys.executable, "-c", """
import signal, socket
signal.signal(signal.SIGTERM, signal.SIG_IGN)
with socket.socket(socket.AF_UNIX) as probe:
    probe.connect("../probe.sock")
    probe.settimeout(5)
    probe.recv(1)
"""])
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
    time.sleep(90)
if prompt.endswith("Hold once") and not resumed:
    import signal
    import time
    def stop(signum, frame):
        Path(".stopped").touch()
        sys.exit(0)
    signal.signal(signal.SIGTERM, stop)
    time.sleep(90)
if prompt.endswith("Malformed"):
    print("invalid event")
    sys.exit(0)
if prompt.endswith("Incomplete"):
    sys.exit(0)
if prompt.endswith("Wrong session"):
    session = "0199a213-81c0-7800-8aa1-bbab2a035a54" if backend != "hermes" else "latest"
    if backend == "codex":
        emit(type="thread.started", thread_id=session)
    elif backend in ("pi", "omp"):
        emit(type="session", id=session, cwd=str(Path.cwd()))
reply = "BLOCKED: choose color" if prompt.endswith("Ask first") else "Completed " + backend
failed = prompt.endswith("Fail")
if backend == "codex":
    emit(type="item.completed", item={"type": "agent_message", "text": reply})
    Path(option("--output-last-message")).write_text(reply)
    emit(type="turn.failed" if failed else "turn.completed", usage={"input_tokens":42,"output_tokens":5,"cached_input_tokens":7})
elif backend == "agy":
    emit(event="result", result={"status": "ERROR" if failed else "SUCCESS",
                                 "response": reply, "conversation_id": session})
elif backend == "hermes":
    emit(type="result", session_id=session, exit_code=int(failed), text=reply)
elif backend in ("pi", "omp"):
    content = [dict(type="thinking", thinking="private reasoning"),
               dict(type="text", text=reply[:4]), dict(type="text", text=reply[4:])]
    reason = "length" if prompt.endswith("Truncated") else "error" if failed else "stop"
    final = dict(role="assistant", content=content, stopReason=reason)
    if prompt.endswith("Tool only"):
        final = dict(role="toolResult", content=content)
    if backend == "pi":
        emit(type="agent_end", messages=[partial, final], willRetry=False)
        if not prompt.endswith("Unsettled"):
            emit(type="agent_settled", aborted=prompt.endswith("Aborted"))
    else:
        emit(type="agent_end", messages=[partial, final], isTerminal=True, yielded=True)
elif backend == "copilot":
    emit(type="assistant.message", data={"content": "", "toolRequests": [{"name": "bash"}]})
    emit(type="tool.execution_complete", data={"success": not failed})
    emit(type="assistant.message", data={"phase": "final_answer", "content": reply})
    result = {} if prompt.endswith(("Unverified resume", "Verified resume")) else {"sessionId": session}
    emit(type="result", **result, exitCode=int(failed), usage={"premiumRequests": 1})
else:
    emit(type="result", session_id=session, subtype="error" if failed else "success",
         is_error=failed, result=reply)
if prompt.endswith("Exit error"):
    sys.exit(1)
