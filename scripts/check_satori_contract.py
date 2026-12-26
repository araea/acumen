#!/usr/bin/env python3
from pathlib import Path
import subprocess, sys
root = Path(__file__).resolve().parents[1]
base = root / "contracts/satori-link/v1"
commands = [
    [sys.executable, str(base / "validate.py"), "--all-repos"],
    [sys.executable, str(base / "smoke.py")],
]
if "--live" in sys.argv:
    commands.append([sys.executable, str(root / "tests/satori_contract_live.py")])
for args in commands:
    result = subprocess.run(args, cwd=root)
    if result.returncode: raise SystemExit(result.returncode)
