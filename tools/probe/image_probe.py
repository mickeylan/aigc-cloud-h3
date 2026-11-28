"""栖枢文生图接口实测（图片侧的第 0 步）。

对应视频侧 T1–T11 的位置：这里探 I1–I5。

用法：
    python tools/probe/image_probe.py all

密钥来源：环境变量 QISHU_API_KEY，或 .local/keys.env 里的 QISHU_API_KEY=...

安全：脚本不打印 Key；落盘结果脱敏。
费用：图片比视频便宜得多，但**成功提交就会扣费**，所以只提交必要的任务。

探测项
------
I1  POST /v1/images/generations  提交（OpenAI Images 形状）
I2  POST /v1/jobs  kind=image     提交（栖枢原生形状）
I3  GET  /v1/jobs/{id}            轮询
I4  GET  data[0].url              下载（生成中返回 409，完成返回 PNG）
I5  错误体：size 非法 / model 非法 / prompt 空
"""

from __future__ import annotations

import json
import os
import sys
import time
from pathlib import Path

import requests

ROOT = Path(__file__).resolve().parents[2]
LOCAL = ROOT / ".local"
OUT = LOCAL / "probe-results"
BASE = os.environ.get("QISHU_BASE_URL", "https://art.qishu.chenganhd.cn/api/gen").rstrip("/")
IMAGE_MODEL = "rsclaw-image-v3"

OUT.mkdir(parents=True, exist_ok=True)


def proxies() -> dict | None:
    p = os.environ.get("HTTPS_PROXY") or os.environ.get("https_proxy") or os.environ.get("ALL_PROXY") or os.environ.get("all_proxy")
    return {"http": p, "https": p} if p else None


def load_key() -> str:
    key = os.environ.get("QISHU_API_KEY", "").strip()
    if not key:
        env_file = LOCAL / "keys.env"
        if env_file.exists():
            for line in env_file.read_text(encoding="utf-8").splitlines():
                line = line.strip()
                if not line or line.startswith("#") or "=" not in line:
                    continue
                name, _, value = line.partition("=")
                if name.strip() == "QISHU_API_KEY":
                    key = value.strip().strip('"').strip("'")
                    break
    if not key:
        sys.exit("没有找到 QISHU_API_KEY：请写 .local/keys.env 或设置环境变量。")
    return key


_KEY = ""


def key() -> str:
    global _KEY
    if not _KEY:
        _KEY = load_key()
    return _KEY


def redact(text: str) -> str:
    return text.replace(key(), "***REDACTED***") if _KEY else text


def http(method: str, path: str, body=None, idem: str | None = None, timeout: int = 120, retries: int = 3):
    headers = {"Authorization": f"Bearer {key()}"}
    if body is not None:
        headers["Content-Type"] = "application/json"
    if idem:
        headers["Idempotency-Key"] = idem
    t0 = time.time()
    for attempt in range(retries):
        try:
            r = requests.request(method, BASE + path, headers=headers, json=body, timeout=timeout, proxies=proxies())
            break
        except Exception as exc:
            if attempt == retries - 1:
                return {
                    "method": method,
                    "path": path,
                    "status": 0,
                    "elapsed": round(time.time() - t0, 2),
                    "error": redact(f"{type(exc).__name__}: {exc}"),
                    "json": None,
                    "text": None,
                }
            time.sleep(1.5 * (attempt + 1))
    elapsed = round(time.time() - t0, 2)
    try:
        obj = r.json()
    except Exception:
        obj = None
    return {
        "method": method,
        "path": path,
        "status": r.status_code,
        "elapsed": elapsed,
        "json": obj,
        "text": redact(r.text[:2000]),
    }


def record(name: str, payload: dict) -> None:
    path = OUT / f"{name}.json"
    path.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")
    print(f"  → {path.relative_to(ROOT)}")


# ---------------------------------------------------------------- 探测项


def i1_submit_openai() -> dict:
    """I1：OpenAI Images 形状提交。"""
    print("[I1] POST /v1/images/generations")
    res = http(
        "POST",
        "/v1/images/generations",
        {
            "model": IMAGE_MODEL,
            "prompt": "一张纯红色卡片，正中一个白色数字 1，摄影棚纯色背景",
            "size": "1024x1024",
            "quality": "low",
        },
        idem="img-probe-i1-001",
    )
    print(f"    http={res['status']} 用时={res.get('elapsed')}s")
    body = res.get("json") or {}
    # 把响应结构原样记下来（字段名比内容重要）
    print("    顶层字段:", sorted(body.keys()) if isinstance(body, dict) else type(body))
    if isinstance(body, dict):
        for k, v in body.items():
            if isinstance(v, list):
                print(f"    {k}: list[{len(v)}]  首元素字段={sorted(v[0].keys()) if v and isinstance(v[0], dict) else v}")
            elif isinstance(v, dict):
                print(f"    {k}: dict 字段={sorted(v.keys())}")
            else:
                print(f"    {k}: {v!r}"[:160])
    record("i1_image_openai", res)
    return res


def i2_submit_native() -> dict:
    """I2：栖枢原生形状提交（kind=image）。"""
    print("[I2] POST /v1/jobs  kind=image")
    res = http(
        "POST",
        "/v1/jobs",
        {
            "kind": {
                "kind": "image",
                "model": IMAGE_MODEL,
                "prompt": "一张纯绿色卡片，正中一个白色数字 2，摄影棚纯色背景",
                "width": 1024,
                "height": 1024,
                "quality": "low",
            }
        },
        idem="img-probe-i2-001",
    )
    print(f"    http={res['status']} 用时={res.get('elapsed')}s")
    body = res.get("json") or {}
    if isinstance(body, dict):
        print("    顶层字段:", sorted(body.keys()))
        print("    id =", body.get("id"))
        st = body.get("status") or {}
        if isinstance(st, dict):
            print("    status 字段:", sorted(st.keys()), "state =", st.get("state"))
    record("i2_image_native", res)
    return res


def i3_poll(job_id: str, max_wait: int = 600) -> dict:
    """I3：轮询任务直到终态。"""
    print(f"[I3] 轮询 {job_id}")
    t0 = time.time()
    hist = []
    last_state = None
    while time.time() - t0 < max_wait:
        res = http("GET", f"/v1/jobs/{job_id}")
        body = res.get("json") or {}
        st = body.get("status") or {}
        state = st.get("state") if isinstance(st, dict) else None
        hist.append({"t": round(time.time() - t0, 1), "http": res["status"], "state": state})
        if state != last_state:
            print(f"    [{time.time() - t0:6.1f}s] http={res['status']} state={state}")
            last_state = state
        if state in ("completed", "failed", "cancelled"):
            record("i3_image_poll", {"history": hist, "final": res})
            return res
        time.sleep(4)
    record("i3_image_poll", {"history": hist, "final": None, "timeout": True})
    print("    !! 超时")
    return {"status": 0, "json": None}


def i4_download(url: str, name: str) -> dict:
    """I4：下载图片。生成中返回 409，完成返回 PNG。"""
    print(f"[I4] GET 图片 {url[:110]}")
    t0 = time.time()
    tries = 0
    while tries < 200:
        tries += 1
        r = requests.get(url, timeout=120, proxies=proxies())
        if r.status_code == 200:
            dest = OUT / f"{name}.png"
            dest.write_bytes(r.content)
            print(f"    200，用时 {time.time() - t0:.1f}s，{len(r.content)} 字节 → {dest.name}")
            return {"status": 200, "bytes": len(r.content), "path": str(dest)}
        if r.status_code == 409:
            print(f"    409 仍在生成（{tries}）")
            time.sleep(3)
            continue
        print(f"    {r.status_code} {r.text[:200]}")
        return {"status": r.status_code, "text": r.text[:500]}
    return {"status": 0, "error": "超时"}


def i5_errors() -> dict:
    """I5：错误体形态。"""
    print("[I5] 错误用例")
    cases = {
        "bad_model": {"model": "rsclaw-image-v9", "prompt": "x", "size": "1024x1024"},
        "empty_prompt": {"model": IMAGE_MODEL, "prompt": ""},
        "bad_size": {"model": IMAGE_MODEL, "prompt": "x", "size": "abc"},
        "bad_quality": {"model": IMAGE_MODEL, "prompt": "x", "quality": "ultra"},
        "native_missing_size": {
            "kind": {"kind": "image", "model": IMAGE_MODEL, "prompt": "x", "width": 1024, "height": 1024}
        },
    }
    out = {}
    for name, body in cases.items():
        path = "/v1/images/generations" if name != "native_missing_size" else "/v1/jobs"
        res = http("POST", path, body)
        print(f"    {name:24s} http={res['status']}  {str(res.get('text'))[:150]}")
        out[name] = res
    record("i5_image_errors", out)
    return out


def main() -> None:
    args = sys.argv[1:] or ["all"]
    print(f"Base = {BASE}")
    if "all" in args:
        args = ["i1", "i2", "i3", "i4", "i5"]

    submissions = {}
    if "i1" in args:
        submissions["i1"] = i1_submit_openai()
    if "i2" in args:
        submissions["i2"] = i2_submit_native()

    # 轮询 + 下载：只对成功提交的任务做
    for tag, res in submissions.items():
        body = res.get("json") or {}
        if res.get("status", 0) < 400:
            job_id = body.get("id") or body.get("job_id")
            if job_id:
                i3_poll(job_id)
                url = None
                data = body.get("data")
                if isinstance(data, list) and data and isinstance(data[0], dict):
                    url = data[0].get("url")
                if url:
                    i4_download(url, f"i4_{tag}")

    if "i5" in args:
        i5_errors()

    print("\n完成。结果在", OUT)


if __name__ == "__main__":
    main()
