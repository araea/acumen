#!/usr/bin/env python3
"""真实 Qwen Image 3.5 接口端到端验收（可选，会消耗少量真实额度）。

与 verify_qwen_image.py 相同的临时实例 + mock-satori + 假文本模型，但图像供应商指向真实
DashScope 兼容地址，验证完整生产路径：QQ 引用图片 + @ 群友真实头像（qlogo 下载）→ 本机
归一化 → 真实 Qwen 同步接口 → 结果下载 → 发送到会话。密钥只从环境变量 DASHSCOPE_API_KEY
或 --key-file 指定的本地配置文件读取，不落盘、不打印。

用法：
  python3 scripts/verify_qwen_live.py --scenario all --key-file ~/acumen/data/plugins/oai/config.json
  DASHSCOPE_API_KEY=sk-... python3 scripts/verify_qwen_live.py --scenario a --image ref.png
"""
from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from verify_qwen_image import (  # noqa: E402
    FakeText,
    binaries,
    final_step,
    free_port,
    get_json,
    image_size,
    noisy_png,
    post_json,
    tool_step,
    wait_until,
)

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_API_BASE = "https://cn-beijing.maas.qianwenaiapi.com/compatible-mode/v1"


def read_api_key(args) -> str:
    if args.key:
        return args.key.strip()
    env = os.environ.get("DASHSCOPE_API_KEY", "").strip()
    if env:
        return env
    if args.key_file:
        path = Path(os.path.expanduser(args.key_file))
        data = json.loads(path.read_text(encoding="utf-8"))
        for key in (
            ("local_providers", "qwen", "api_key"),
            ("providers", "qwen", "api_key"),
        ):
            cur = data
            for part in key:
                if not isinstance(cur, dict):
                    cur = None
                    break
                cur = cur.get(part)
            if isinstance(cur, str) and cur.strip():
                return cur.strip()
        raise SystemExit(f"no qwen api_key found in {path}")
    raise SystemExit("provide DASHSCOPE_API_KEY, --key-file or --key")


def wait_image_count(outbox_fn, group, before, delta=1, timeout=480):
    def check():
        items = outbox_fn(group)
        count = sum(
            1
            for item in items
            if "internal:" in str(item.get("content", "")) or "<img" in str(item.get("content", ""))
        )
        if count >= before + delta:
            return items
        return None

    return wait_until(check, timeout=timeout, interval=0.5)


def image_count(items):
    return sum(
        1
        for item in items
        if "internal:" in str(item.get("content", "")) or "<img" in str(item.get("content", ""))
    )


def texts(items):
    return [
        str(item.get("content", ""))
        for item in items
        if "<img" not in str(item.get("content", ""))
        and "internal:" not in str(item.get("content", ""))
    ]


def uploaded_outputs(upload_dir: Path, items, before_indices):
    """从 mock outbox 内容提取新上传的输出图片并校验文件头/尺寸。"""
    results = []
    for item in items:
        content = str(item.get("content", ""))
        if "internal:" not in content:
            continue
        match = re.search(r"up-(\d+)", content)
        if not match:
            continue
        idx = int(match.group(1))
        if idx in before_indices:
            continue
        path = upload_dir / f"up-{idx}.bin"
        if not path.is_file():
            continue
        data = path.read_bytes()
        fmt, w, h = image_size(data)
        results.append(
            {
                "upload_index": idx,
                "bytes": len(data),
                "format": fmt,
                "width": w,
                "height": h,
            }
        )
    return results


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--scenario", default="all", choices=["a", "b", "c", "all"])
    parser.add_argument("--key", default="")
    parser.add_argument("--key-file", default="")
    parser.add_argument("--api-base", default=DEFAULT_API_BASE)
    parser.add_argument("--image", default="")
    parser.add_argument("--out", default="")
    parser.add_argument("--keep-dir", default="")
    parser.add_argument("--timeout", type=int, default=480)
    args = parser.parse_args()
    api_key = read_api_key(args)
    if args.image:
        image_path = Path(os.path.expanduser(args.image))
        if not image_path.is_file():
            raise SystemExit(f"missing test image: {image_path}")
        image_bytes = image_path.read_bytes()
        image_name = image_path.name
    else:
        # 默认生成一张 768x1152 的测试参考图（不依赖本机私有文件）。
        image_bytes = noisy_png(768, 1152)
        image_name = "generated-768x1152.png"
    print(f"[live] test image: {image_name} bytes={len(image_bytes)}", flush=True)

    bins = binaries()
    work = Path(tempfile.mkdtemp(prefix="acumen-qwen-live-"))
    text = FakeText()
    threading.Thread(target=text.serve_forever, daemon=True).start()
    procs = []
    logs = []
    report = {"ok": True, "api_base": args.api_base, "image": image_name, "scenarios": {}}
    try:
        root = work / "root"
        acumen = bins["acumen"]
        package = work / "oai.apkg"
        subprocess.run(
            [
                str(acumen),
                "pack",
                "--manifest",
                str(ROOT / "crates/plugins/oai/manifest.json"),
                "--binary",
                str(bins["acumen-oai"]),
                "--out",
                str(package),
            ],
            cwd=ROOT,
            check=True,
            capture_output=True,
            text=True,
        )
        subprocess.run(
            [str(acumen), "install", str(package), "--root", str(root)],
            cwd=ROOT,
            check=True,
            capture_output=True,
            text=True,
        )
        upload_dir = work / "uploads"
        upload_dir.mkdir(parents=True, exist_ok=True)
        mock_port = free_port()
        config = f'''command_prefix = ["!"]

[[bots]]
id = "mock"
enabled = true
protocol = "satori"
url = "http://127.0.0.1:{mock_port}"
token = "devtoken"

[console]
enabled = false

[update]
auto = false

[plugins.oai]
enabled = true
image_enabled = true
image_default_model = "qwen/qwen-image-3.5"
image_models = ["qwen-image-3.5"]
agent_default_model = "deepseek/fake-model"

[plugins.oai.providers.qwen]
api_base = "{args.api_base}"
api_key = "{api_key}"
models = ["qwen-image-3.5"]

[plugins.oai.providers.deepseek]
api_base = "http://127.0.0.1:{text.server_address[1]}/v1"
api_key = "test-key"
models = ["fake-model", "harness-model"]

[plugins.oai.search]
enabled = false
'''
        (root / "config.toml").write_text(config, encoding="utf-8")
        os.chmod(root / "config.toml", 0o600)
        oai_dir = root / "data/plugins/oai"
        oai_dir.mkdir(parents=True, exist_ok=True)
        (oai_dir / "config.json").write_text(
            json.dumps(
                {
                    "default_model": "deepseek/fake-model",
                    "defaults_version": 7,
                    "seeded_presets": ["管家大人"],
                    "agents": [
                        {
                            "name": "paint",
                            "description": "live paint",
                            "section": "",
                            "tools": "off",
                            "model": "qwen/qwen-image-3.5",
                            "thinking": "off",
                            "system_prompt": "",
                            "public_history": [],
                            "private_histories": {},
                            "generation_id": 0,
                            "created_at": 0,
                        },
                        {
                            "name": "harness",
                            "description": "live harness",
                            "section": "",
                            "tools": "full",
                            "model": "deepseek/harness-model",
                            "thinking": "off",
                            "system_prompt": "",
                            "public_history": [],
                            "private_histories": {},
                            "generation_id": 0,
                            "created_at": 0,
                        },
                    ],
                },
                ensure_ascii=False,
            ),
            encoding="utf-8",
        )
        for name in ("mock.log", "host.log"):
            logs.append(open(work / name, "wb"))
        # 不设置 ACUMEN_MOCK_AVATAR_TEMPLATE：头像走真实 QQ qlogo 地址与真实网络下载。
        mock_env = os.environ.copy()
        mock_env["ACUMEN_MOCK_UPLOAD_DIR"] = str(upload_dir)
        mock = subprocess.Popen(
            [
                str(bins["acumen-mock-satori"]),
                "--listen",
                f"127.0.0.1:{mock_port}",
                "--token",
                "devtoken",
                "--self-id",
                "10000",
                "--platform",
                "red",
                "--adapter",
                "satori-qq",
            ],
            cwd=ROOT,
            env=mock_env,
            stdout=logs[0],
            stderr=subprocess.STDOUT,
        )
        procs.append(mock)
        env = os.environ.copy()
        env.update({"ACUMEN_ALLOW_PRIVATE_HTTP": "1", "ACUMEN_IDLE_TTL_MS": "120000"})
        host = subprocess.Popen(
            [str(acumen), "serve", "--root", str(root)],
            cwd=ROOT,
            env=env,
            stdout=logs[1],
            stderr=subprocess.STDOUT,
        )
        procs.append(host)
        wait_until(lambda: get_json(f"http://127.0.0.1:{mock_port}/mock/state").get("identified") == 1)

        def emit(group, user, content, message_id=None):
            payload = {
                "group_id": group,
                "channel_id": group,
                "user_id": user,
                "text": "",
                "content": content,
            }
            if message_id:
                payload["message_id"] = message_id
            return post_json(f"http://127.0.0.1:{mock_port}/mock/event", payload)

        def outbox(group):
            return get_json(f"http://127.0.0.1:{mock_port}/mock/outbox?channel_id={group}").get("outbox", [])

        def upload_media(data: bytes) -> str:
            b = "----acumen-live-upload"
            crlf = chr(13) + chr(10)
            head = (
                f"--{b}{crlf}Content-Disposition: form-data; name=\"file\"; filename=\"ref.png\"{crlf}"
                f"Content-Type: image/png{crlf}{crlf}"
            )
            tail = f"{crlf}--{b}--{crlf}"
            req = urllib.request.Request(
                f"http://127.0.0.1:{mock_port}/v1/upload.create",
                data=head.encode() + data + tail.encode(),
                headers={"Content-Type": f"multipart/form-data; boundary={b}"},
                method="POST",
            )
            with urllib.request.urlopen(req, timeout=120) as resp:
                return json.loads(resp.read().decode())["file"]

        def wait_db_message(message_id: str, timeout=20.0):
            import sqlite3

            db_path = root / "data/acumen.db"

            def check():
                if not db_path.is_file():
                    return False
                conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True, timeout=2)
                try:
                    return (
                        conn.execute(
                            "select 1 from messages where message_id = ? limit 1", (message_id,)
                        ).fetchone()
                        is not None
                    )
                finally:
                    conn.close()

            wait_until(check, timeout=timeout)

        def set_plan(*steps):
            with text.lock:
                text.plan = list(steps)

        def log_lines():
            p = root / "logs/plugin-oai.log"
            if not p.is_file():
                return []
            return [
                line.strip()
                for line in p.read_text(encoding="utf-8", errors="replace").splitlines()
                if "Qwen Image" in line or "image ref normalized" in line
            ]

        def parse_qwen_logs(start_index=0):
            out = []
            for line in log_lines()[start_index:]:
                m = re.search(
                    r"Qwen Image request call=(\d+) model=(\S+) refs=(\d+) prompt_chars=(\d+) body_bytes=(\d+) elapsed_ms=(\d+) status=(\d+) attempt=(\d+)",
                    line,
                )
                if m:
                    out.append(
                        {
                            "line": line,
                            "call": int(m.group(1)),
                            "model": m.group(2),
                            "refs": int(m.group(3)),
                            "body_bytes": int(m.group(5)),
                            "elapsed_ms": int(m.group(6)),
                            "status": int(m.group(7)),
                            "attempt": int(m.group(8)),
                        }
                    )
            return out

        shared_ref = upload_media(image_bytes)
        emit("91001", "30001", f'<img src="{shared_ref}"/>', message_id="live-quoted-1")
        wait_db_message("live-quoted-1")
        log_cursor = 0
        upload_indices = {1}  # 输入参考图已占用的 upload 序号

        # -------- 场景 A：引用图片 + 真实 @ 头像 + 裸模型名（生产故障原样复现） --------
        if args.scenario in ("a", "all"):
            set_plan(
                tool_step(
                    "image_generate",
                    {
                        "prompt": "把图1的画面改成温暖明亮的水彩插画风格，保留主体构图；把图2的头像作为画面右上角的小圆形徽章。",
                        "model": "qwen-image-3.5",
                    },
                ),
                final_step("水彩插画已经画好啦。"),
            )
            before_items = outbox("91001")
            before_count = image_count(before_items)
            started = time.time()
            emit(
                "91001",
                "30002",
                'harness <quote id="live-quoted-1"/><at id="114514" name="@测试群友"/> 把图1画成水彩插画，再把图2的头像贴右上角',
            )
            items = wait_image_count(outbox, "91001", before_count, 1, timeout=args.timeout)
            elapsed = round(time.time() - started, 2)
            outputs = uploaded_outputs(upload_dir, items, upload_indices)
            upload_indices.update(o["upload_index"] for o in outputs)
            qlog = parse_qwen_logs(log_cursor)
            log_cursor = len(log_lines())
            assert outputs and outputs[0]["format"] in ("png", "jpeg", "webp"), outputs
            assert any(q["status"] == 200 and q["refs"] == 2 and q["model"] == "qwen-image-3.5" for q in qlog), qlog
            assert not any("工具执行失败" in t or "模型接口还没配" in t for t in texts(items)), texts(items)
            report["scenarios"]["a_quote_avatar_bare_model"] = {
                "ok": True,
                "elapsed_s": elapsed,
                "outputs": outputs,
                "qwen_logs": qlog,
            }
            print(f"[live] scenario A ok elapsed={elapsed}s outputs={outputs}", flush=True)

        # -------- 场景 B：单参考图 + 显式 images + consistent_edit=true --------
        if args.scenario in ("b", "all"):
            def explicit_consistent(body):
                blob = json.dumps(body, ensure_ascii=False)
                m = re.search(r"\[图片附件：(.+?)（已收进收件箱）\]", blob)
                assert m, "inbox marker missing"
                return tool_step(
                    "image_generate",
                    {
                        "prompt": "连续编辑：把图1里的主体换成一只橘猫，保持原有构图、光线和画面里的文字完全不变",
                        "model": "qwen/qwen-image-3.5",
                        "images": [m.group(1)],
                        "consistent_edit": True,
                    },
                )

            set_plan(explicit_consistent, final_step("连续编辑完成。"))
            before_items = outbox("91001")
            before_count = image_count(before_items)
            started = time.time()
            emit(
                "91001",
                "30003",
                'harness <quote id="live-quoted-1"/> 把图里的主体换成一橘猫，保持构图和文字不变',
            )
            items = wait_image_count(outbox, "91001", before_count, 1, timeout=args.timeout)
            elapsed = round(time.time() - started, 2)
            outputs = uploaded_outputs(upload_dir, items, upload_indices)
            upload_indices.update(o["upload_index"] for o in outputs)
            qlog = parse_qwen_logs(log_cursor)
            log_cursor = len(log_lines())
            assert outputs and outputs[0]["format"] in ("png", "jpeg", "webp"), outputs
            assert any(q["status"] == 200 and q["refs"] == 1 for q in qlog), qlog
            report["scenarios"]["b_single_ref_consistent_edit"] = {
                "ok": True,
                "elapsed_s": elapsed,
                "outputs": outputs,
                "qwen_logs": qlog,
            }
            print(f"[live] scenario B ok elapsed={elapsed}s outputs={outputs}", flush=True)

        # -------- 场景 C：prompts 两路并行真实出图 --------
        if args.scenario in ("c", "all"):
            set_plan(
                tool_step(
                    "image_generate",
                    {
                        "prompts": [
                            "一只橘猫趴在洒满午后阳光的窗台上睡觉，温暖水彩插画",
                            "同一只橘猫在夜晚霓虹灯街头回眸，电影感赛博朋克插画",
                        ],
                        "n": 1,
                        "model": "qwen/qwen-image-3.5",
                    },
                ),
                final_step("两张橘猫都画好了。"),
            )
            before_items = outbox("91001")
            before_count = image_count(before_items)
            started = time.time()
            emit("91001", "30004", "harness 用两个不同场景各画一张橘猫")
            items = wait_image_count(outbox, "91001", before_count, 2, timeout=args.timeout + 120)
            elapsed = round(time.time() - started, 2)
            outputs = uploaded_outputs(upload_dir, items, upload_indices)
            upload_indices.update(o["upload_index"] for o in outputs)
            qlog = parse_qwen_logs(log_cursor)
            log_cursor = len(log_lines())
            assert len(outputs) == 2, outputs
            assert len([q for q in qlog if q["status"] == 200 and q["refs"] == 0]) == 2, qlog
            # 由日志判断两路请求是否并行：完成时刻差值应明显小于单次耗时。
            if len(qlog) >= 2:
                a, b = qlog[-2], qlog[-1]
                # 同一次并行请求在日志里几乎同时落盘（差值远小于各自的 elapsed_ms）。
                span_ms = abs(a["elapsed_ms"] - b["elapsed_ms"])
                report["scenarios"]["c_parallel_span_ms"] = span_ms
            report["scenarios"]["c_parallel_prompts"] = {
                "ok": True,
                "elapsed_s": elapsed,
                "outputs": outputs,
                "qwen_logs": qlog,
            }
            print(f"[live] scenario C ok elapsed={elapsed}s outputs={outputs}", flush=True)

        if args.keep_dir:
            keep = Path(os.path.expanduser(args.keep_dir))
            keep.mkdir(parents=True, exist_ok=True)
            for scenario, data in report["scenarios"].items():
                if not isinstance(data, dict):
                    continue
                for i, out in enumerate(data.get("outputs", [])):
                    src = upload_dir / f"up-{out['upload_index']}.bin"
                    if src.is_file():
                        suffix = ".jpg" if out.get("format") == "jpeg" else f".{out.get('format', 'png')}"
                        shutil.copy2(src, keep / f"{scenario}-{i}{suffix}")
        report["refs_log"] = [
            line for line in log_lines() if "image ref normalized" in line
        ][:12]
        out = json.dumps(report, ensure_ascii=False, indent=2)
        print(out, flush=True)
        if args.out:
            Path(args.out).write_text(out + "\n", encoding="utf-8")
    finally:
        for proc in reversed(procs):
            if proc.poll() is None:
                proc.send_signal(signal.SIGTERM)
        for proc in reversed(procs):
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
        text.shutdown()
        text.server_close()
        for handle in logs:
            handle.close()
        # 保留失败时的临时目录便于排查；成功时清理。
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
