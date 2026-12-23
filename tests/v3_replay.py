#!/usr/bin/env python3
"""离线路由回放与升级前后决策差异（默认零网络、零副作用、不输出消息正文与密钥）。"""
import json, os, shutil, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-replay"
RESULTS = []


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail))


def ac2(*args, expect=0):
    p = subprocess.run([str(BIN / "acumen2"), *map(str, args)], cwd=ROOT, capture_output=True, text=True)
    if expect is not None and p.returncode != expect:
        raise AssertionError(f"cmd failed {p.returncode}: {args}\n{p.stdout[-500:]}\n{p.stderr[-800:]}")
    return p


def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    for name in ["acumen2", "acumen-echo"]:
        if not (BIN / name).exists():
            raise SystemExit(f"missing {BIN / name}")
    base_manifest = json.loads((ROOT / "crates/plugins/echo/manifest.json").read_text())
    root_a = WORK / "root-a"; root_b = WORK / "root-b"
    pkg_a = WORK / "echo-a.apkg"; pkg_b = WORK / "echo-b.apkg"
    m_a = WORK / "echo-a.json"; m_a.write_text(json.dumps(base_manifest, ensure_ascii=False))
    m_b_data = dict(base_manifest)
    m_b_data["version"] = "3.0.1"
    m_b_data["commands"] = [{"name": "echo2", "aliases": [], "args": "<内容>", "note": "改版命令", "scope": "any", "prefix": True}]
    m_b = WORK / "echo-b.json"; m_b.write_text(json.dumps(m_b_data, ensure_ascii=False))
    ac2("pack", "--manifest", m_a, "--binary", BIN / "acumen-echo", "--out", pkg_a)
    ac2("pack", "--manifest", m_b, "--binary", BIN / "acumen-echo", "--out", pkg_b)
    ac2("install", pkg_a, "--root", root_a)
    ac2("install", pkg_b, "--root", root_b)
    for r in (root_a, root_b):
        (r / "config.toml").write_text('command_prefix = ["!" ]\n')
    event = {
        "topic": "message.created", "event_id": "replay-evt-1", "platform": "red", "adapter": "satori",
        "login_id": "red:bot-1", "self_id": "bot-1", "channel_id": "g1", "group_id": "g1",
        "user_id": "u1", "message_id": "m1", "text": "!echo SECRET-TOKEN-SHOULD-NOT-APPEAR",
        "reply_to": None, "segments": [], "raw": {}, "timestamp": 1798000000, "received_at": 1798000000000,
        "is_self": False, "actor": None, "call_chain": [],
    }
    events = WORK / "events.jsonl"
    events.write_text(json.dumps(event, ensure_ascii=False) + "\n")
    out = ac2("replay", "--events", events, "--root", root_a)
    data = json.loads(out.stdout)
    ok("replay.basic_decision", data.get("ok") and data.get("events") == 1 and data["decisions"][0]["command"] == {"name": "echo", "feature": "echo"}, data.get("decisions"))
    ok("replay.no_network_dry_run", data.get("dry_run") is True and data.get("network") == "disabled")
    ok("replay.secret_and_text_not_echoed", "SECRET-TOKEN-SHOULD-NOT-APPEAR" not in out.stdout)
    ok("replay.pipeline_candidate", any(c.get("feature") == "echo" for c in data["decisions"][0]["hooks"]["pipeline"]), data["decisions"][0]["hooks"])
    diff = json.loads(ac2("replay", "--events", events, "--root", root_a, "--compare", root_b).stdout)
    ok("replay.upgrade_diff_detected", diff.get("differences") == 1 and diff["diff"][0]["after"]["command"]["name"] == "echo" and diff["diff"][0]["before"]["command"] is None, diff.get("diff"))
    outfile = WORK / "report.json"
    ac2("replay", "--events", events, "--root", root_a, "--out", outfile)
    ok("replay.out_file", outfile.exists() and json.loads(outfile.read_text()).get("events") == 1)
    (ROOT / "docs/v3/replay-results.json").write_text(json.dumps({"results": RESULTS}, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
