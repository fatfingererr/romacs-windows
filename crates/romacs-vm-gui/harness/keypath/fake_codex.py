#!/usr/bin/env python3
"""The idle synthetic Codex app-server used to open a private composer."""
import json
import os
from pathlib import Path
import sys

if "--version" in sys.argv:
    print("codex-cli 0.171.0")
    sys.exit(0)

for line in sys.stdin:
    request = json.loads(line)
    if "id" not in request:
        continue
    method = request.get("method")
    result = {}
    if method == "initialize":
        result = {"userAgent": "romacs-keypath"}
        (Path(os.environ["CODEX_HOME"]) / "provider-ready").touch()
    elif method in ("thread/start", "thread/resume"):
        result = {"thread": {"id": "synthetic-thread"}, "model": "synthetic"}
    elif method == "model/list":
        result = {"data": [], "nextCursor": None}
    print(json.dumps({"id": request["id"], "result": result}), flush=True)
