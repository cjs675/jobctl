#!/usr/bin/env python3
"""Offline OpenCode 2.7 fixture. One session per temporary worktree."""
import json
from pathlib import Path
import sys

assert sys.argv[1] == "api"
method, route = sys.argv[2:4]
here = Path.cwd()
session = "ses_" + here.name
body = json.loads(sys.argv[5]) if method == "POST" else {}
if route == "/api/session":
    assert body["location"]["directory"] == str(here)
    assert body["model"] == {"providerID": "test", "id": "tiny"}
    Path(".session").touch(exist_ok=False)
    data = {"id": session, "location": body["location"]}
elif route == f"/api/session/{session}/interrupt":
    assert method == "POST"
    Path(".interrupted").touch()
    data = True
elif route == f"/api/session/{session}/prompt":
    assert Path(".session").exists()
    with Path(".prompts").open("a") as out:
        out.write(json.dumps(body) + "\n")
    data = {"sessionID": session, "id": body["id"]}
else:
    assert route == f"/api/session/{session}/message?order=desc&limit=100"
    assert method == "GET"
    prompt = json.loads(Path(".prompts").read_text().splitlines()[-1])
    text = prompt["text"]
    result = "BLOCKED: choose color" if text.endswith("Ask first") else "Completed fixture"
    data = [{"type": "user", "id": prompt["id"]}]
    if not text.endswith("Wait") or Path(".finish").exists():
        data[:0] = [
            {"type": "idle", "outcome": "failed" if text.endswith("Fail") else "succeeded"},
            {"type": "assistant", "finish": "stop", "content": [
                {"type": "reasoning", "text": "private"},
                {"type": "text", "text": result},
            ]},
        ]
print(json.dumps({"data": data}))
