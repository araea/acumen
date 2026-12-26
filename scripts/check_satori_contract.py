#!/usr/bin/env python3
from pathlib import Path
import subprocess, sys
root = Path(__file__).resolve().parents[1]
base = root / "contracts/satori-link/v1"
for args in ([sys.executable, str(base / "validate.py"), "--all-repos"], [sys.executable, str(base / "smoke.py")]):
    result = subprocess.run(args, cwd=root)
    if result.returncode: raise SystemExit(result.returncode)
