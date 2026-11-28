"""栖枢云端视频第 0 步实测脚本（T1–T11）。

用法：
    python tools/probe/qishu_probe.py auth t1 t5 ...
    python tools/probe/qishu_probe.py all

密钥来源（按顺序）：
    1) 环境变量 QISHU_API_KEY
    2) .local/keys.env 里的 QISHU_API_KEY=...

安全：脚本不会打印 Key；落盘结果会做一次脱敏（把 Key 替换成 ***）。
费用：每个成功的视频任务都按栖枢定价扣费（480p ¥0.05/秒起）。错误请求不扣费。
"""

from __future__ import annotations

import argparse
import base64
import json
import os
import subprocess
import sys
import time
from pathlib import Path

import requests
from PIL import Image

ROOT = Path(__file__).resolve().parents[2]
LOCAL = ROOT / ".local"
FIX = Path(__file__).resolve().parent / "fixtures"
OUT = LOCAL / "probe-results"
BASE = os.environ.get("QISHU_BASE_URL", "https://art.qishu.chenganhd.cn/api/gen").rstrip("/")
DEFAULT_MODEL = "rsclaw-video-v3"


def proxies() -> dict | None:
    """本机出网走本地代理（环境变量 ALL_PROXY / HTTPS_PROXY），直连会被重置。"""
    p = os.environ.get("HTTPS_PROXY") or os.environ.get("https_proxy") or os.environ.get("ALL_PROXY") or os.environ.get("all_proxy")
    if not p:
        return None
    return {"http": p, "https": p}

REF_COLORS = {1: (220, 40, 40), 2: (40, 200, 60), 3: (60, 90, 230)}

# 栖枢公开定价（credits = 1 分钱），用于估算每个探测任务的花费
PRICE_PER_SEC = {"480p": 0.05, "720p": 0.1, "1080p": 0.15, "2k": 0.2}


# ---------------------------------------------------------------- 基础设施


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


_KEY_CACHE: dict = {}


def key() -> str:
    if "v" not in _KEY_CACHE:
        _KEY_CACHE["v"] = load_key()
    return _KEY_CACHE["v"]


def redact(text: str) -> str:
    k = _KEY_CACHE.get("v", "")
    return text.replace(k, "***REDACTED***") if k else text


def http(method: str, path: str, body=None, idem: str | None = None, timeout: int = 120, retries: int = 3):
    headers = {"Authorization": f"Bearer {key()}"}
    if body is not None:
        headers["Content-Type"] = "application/json"
    if idem:
        headers["Idempotency-Key"] = idem
    t0 = time.time()
    last_exc = None
    for attempt in range(retries):
        try:
            r = requests.request(method, BASE + path, headers=headers, json=body, timeout=timeout, proxies=proxies())
            break
        except Exception as exc:  # 本机出网代理不稳，会有连接重置
            last_exc = exc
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
    else:  # pragma: no cover
        raise last_exc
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
        "error": None,
        "json": obj,
        "text": None if obj is not None else redact(r.text[:4000]),
    }


def record(step: str, payload: dict) -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    safe = json.loads(redact(json.dumps(payload, ensure_ascii=False)))
    with (OUT / f"{step}.json").open("w", encoding="utf-8") as f:
        json.dump(safe, f, ensure_ascii=False, indent=2)
    with (OUT / "results.jsonl").open("a", encoding="utf-8") as f:
        f.write(json.dumps({"step": step, "ts": time.strftime("%Y-%m-%d %H:%M:%S"), **safe}, ensure_ascii=False) + "\n")
    print(f"  -> {step}.json 已写入 {OUT / (step + '.json')}")


def data_uri(path: Path) -> str:
    mime = "image/png" if path.suffix.lower() == ".png" else "image/jpeg"
    return f"data:{mime};base64," + base64.b64encode(path.read_bytes()).decode()


def ref_asset(path: Path) -> dict:
    """参考图素材：本地文件没有公网 URL，用 data_uri（字段名是 data_uri，不是 url）。"""
    return {"type": "data_uri", "data_uri": data_uri(path)}


def submit(kind: dict, idem: str | None = None, label: str | None = None, metadata: dict | None = None):
    body: dict = {"kind": kind}
    if label:
        body["label"] = label
    if metadata:
        body["metadata"] = metadata
    res = http("POST", "/v1/jobs", body, idem=idem)
    res["request_kind"] = json.loads(redact(json.dumps(kind, ensure_ascii=False)))
    return res


def poll(job_id: str, max_wait: int = 1200, interval: int = 3):
    t0 = time.time()
    hist = []
    last = None
    while time.time() - t0 < max_wait:
        res = http("GET", f"/v1/jobs/{job_id}")
        last = res
        if res["status"] != 200 or not res.get("json"):
            hist.append({"t": round(time.time() - t0, 1), "http": res["status"]})
            time.sleep(interval)
            continue
        job = res["json"]
        state = ((job.get("status") or {}).get("state")) or "?"
        hist.append({"t": round(time.time() - t0, 1), "state": state})
        if state in ("completed", "failed", "cancelled"):
            return job, hist, round(time.time() - t0, 1)
        time.sleep(interval)
    return last, hist, round(time.time() - t0, 1)


def output_url(job: dict) -> str | None:
    outs = ((job.get("status") or {}).get("outputs")) or []
    if outs and isinstance(outs[0], dict):
        return outs[0].get("url")
    return None


def download(url: str, dest: Path):
    t0 = time.time()
    r = requests.get(url, timeout=600, stream=True, proxies=proxies())
    dest.parent.mkdir(parents=True, exist_ok=True)
    with dest.open("wb") as f:
        for chunk in r.iter_content(1 << 20):
            f.write(chunk)
    return {
        "http": r.status_code,
        "bytes": dest.stat().st_size,
        "elapsed": round(time.time() - t0, 2),
        "path": str(dest.relative_to(ROOT)) if dest.is_relative_to(ROOT) else str(dest),
    }


def video_meta(path: Path) -> dict:
    try:
        out = subprocess.run(
            ["ffprobe", "-v", "error", "-print_format", "json", "-show_format", "-show_streams", str(path)],
            capture_output=True, text=True, timeout=60,
        )
        data = json.loads(out.stdout or "{}")
    except Exception as exc:
        return {"error": str(exc)}
    streams = data.get("streams", [])
    video = next((s for s in streams if s.get("codec_type") == "video"), None)
    audio = next((s for s in streams if s.get("codec_type") == "audio"), None)
    fmt = data.get("format", {})
    return {
        "duration": float(fmt.get("duration", 0) or 0),
        "size_bytes": int(fmt.get("size", 0) or 0),
        "has_audio": audio is not None,
        "audio_codec": (audio or {}).get("codec_name"),
        "width": (video or {}).get("width"),
        "height": (video or {}).get("height"),
        "nb_frames": (video or {}).get("nb_frames"),
    }


def frame_colors(path: Path, tag: str) -> dict:
    """抽出中间帧，判断画面主色（用来判断模型到底用了哪张参考图）。"""
    meta = video_meta(path)
    dur = meta.get("duration") or 0
    ts = max(0.1, dur / 2) if dur else 1.0
    png = OUT / f"{tag}_mid.png"
    subprocess.run(
        ["ffmpeg", "-y", "-v", "error", "-ss", f"{ts:.2f}", "-i", str(path), "-frames:v", "1", str(png)],
        capture_output=True, timeout=120,
    )
    if not png.exists():
        return {"error": "抽帧失败", "video": meta}
    img = Image.open(png).convert("RGB")
    w, h = img.size
    crop = img.crop((w // 4, h // 4, w * 3 // 4, h * 3 // 4)).resize((32, 32))
    px = list(crop.getdata())
    rgb = tuple(sum(c[i] for c in px) // len(px) for i in range(3))
    best = min(REF_COLORS, key=lambda n: sum((rgb[i] - REF_COLORS[n][i]) ** 2 for i in range(3)))
    dist = {n: round(sum((rgb[i] - REF_COLORS[n][i]) ** 2 for i in range(3)) ** 0.5, 1) for n in REF_COLORS}
    return {"mean_rgb": rgb, "closest_ref": best, "distance": dist, "frame_png": str(png.name), "video": meta}


def cost_estimate(kind: dict) -> float:
    res = (kind.get("resolution") or "480p").lower()
    secs = kind.get("duration_secs") or 5
    return round(PRICE_PER_SEC.get(res, 0.05) * secs, 3)


def run_job(step: str, kind: dict, tag: str, idem: str | None = None, do_poll: bool = True):
    """提交 -> 轮询 -> 下载 -> 记录。返回结果字典。"""
    res = submit(kind, idem=idem, label=f"probe-{step}-{tag}", metadata={"probe_step": step, "probe_tag": tag})
    out = {
        "step": step,
        "tag": tag,
        "kind": res["request_kind"],
        "est_cost_cny": cost_estimate(kind),
        "submit_http": res["status"],
        "submit_elapsed": res["elapsed"],
        "submit_error": res["error"],
    }
    job = res.get("json")
    if res["status"] != 200 or not job:
        out["submit_body"] = res.get("text") or res.get("json")
        print(f"  [{step}/{tag}] 提交失败 HTTP {res['status']}: {str(out['submit_body'])[:300]}")
        return out, None
    job_id = job.get("id")
    out["job_id"] = job_id
    out["job_echo"] = job
    print(f"  [{step}/{tag}] 已提交 job={job_id} 预计 ¥{out['est_cost_cny']}")
    if not do_poll:
        return out, job
    job, hist, elapsed = poll(job_id)
    out["poll_history"] = hist
    out["total_seconds"] = elapsed
    state = ((job or {}).get("status") or {}).get("state")
    out["final_state"] = state
    out["job_final"] = job
    print(f"  [{step}/{tag}] 终态={state} 用时 {elapsed}s")
    url = output_url(job or {})
    if url:
        out["signed_url_params"] = signed_params(url)
        dest = OUT / f"{step}_{tag}.mp4"
        dl = download(url, dest)
        out["download"] = dl
        out["video"] = video_meta(dest)
        print(f"  [{step}/{tag}] 下载 {dl['bytes'] / 1024:.0f} KB 音轨={out['video'].get('has_audio')} 时长={out['video'].get('duration')}s")
        if step in ("t1", "t8"):
            out["frames"] = frame_colors(dest, f"{step}_{tag}")
            print(f"  [{step}/{tag}] 主色判定：{out['frames'].get('mean_rgb')} → 参考图 {out['frames'].get('closest_ref')}")
    return out, job


def signed_params(url: str) -> dict:
    from urllib.parse import urlparse, parse_qs

    q = parse_qs(urlparse(url).query)
    info = {k: (v[0][:12] + "…" if len(v[0]) > 12 else v[0]) for k, v in q.items()}
    if "exp" in q:
        try:
            info["exp_epoch"] = int(q["exp"][0])
            info["exp_human"] = time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(int(q["exp"][0])))
            info["ttl_seconds"] = int(q["exp"][0]) - int(time.time())
        except Exception:
            pass
    return info


def base_kind(prompt: str, **over):
    kind = {
        "kind": "video",
        "prompt": prompt,
        "model": DEFAULT_MODEL,
        "resolution": "480p",
        "aspect_ratio": "16:9",
        "duration_secs": 5,
        "generate_audio": True,
    }
    kind.update(over)
    return kind


# ---------------------------------------------------------------- 各探测项


def step_auth():
    """T0：鉴权 + 最小任务，确认 Job 对象结构、下载、耗时。"""
    print("== auth / 最小任务 ==")
    out = {"step": "auth"}
    out["list"] = http("GET", "/v1/jobs?limit=1")
    out["list_summary"] = {"http": out["list"]["status"], "body": out["list"].get("text") or out["list"].get("json")}
    kind = base_kind("A red ball rolls slowly across a wooden table. Static camera.")
    res, job = run_job("auth", kind, "minimal")
    out["job"] = res
    record("auth", out)
    return out


def step_t1():
    """T1（决策门）：云端认不认 <Picture N> / [Shot N]，references 顺序是否对应。"""
    print("== T1 提示词复用与参考图顺序 ==")
    out = {"step": "t1"}
    refs = []
    for n in (1, 2, 3):
        refs.append({"type": "image", "asset": ref_asset(FIX / f"ref_{n}.png"), "role": "subject"})

    prompts = {
        "markers_green": (
            "<Picture 1> is a red card marked '1'. <Picture 2> is a green card marked '2'. "
            "<Picture 3> is a blue card marked '3'. [Shot 1] A slow push-in on the green card marked '2'; "
            "the red card and the blue card are not in this shot. The green card fills the frame."
        ),
        "markers_red": (
            "<Picture 1> is a red card marked '1'. <Picture 2> is a green card marked '2'. "
            "<Picture 3> is a blue card marked '3'. [Shot 1] A slow push-in on the red card marked '1'; "
            "the green card and the blue card are not in this shot. The red card fills the frame."
        ),
        "plain_green": (
            "A green card marked '2' fills the frame. Slow push-in. The other cards are not in the shot."
        ),
    }
    out["jobs"] = []
    for tag, prompt in prompts.items():
        kind = base_kind(prompt, references=refs)
        res, _ = run_job("t1", kind, tag)
        out["jobs"].append(res)
    record("t1", out)
    return out


def step_t2():
    """T2：首帧 + 参考图同时提交，看首帧是否占参考图名额。"""
    print("== T2 首帧 + 参考图 ==")
    out = {"step": "t2"}
    refs = [
        {"type": "image", "asset": ref_asset(FIX / "ref_1.png"), "role": "subject"},
        {"type": "image", "asset": ref_asset(FIX / "ref_2.png"), "role": "subject"},
    ]
    kind = base_kind(
        "<Picture 1> is a red card marked '1'. <Picture 2> is a green card marked '2'. "
        "[Shot 1] The green card marked '2' fills the frame.",
        references=refs,
        frames={"start": {"type": "data_uri", "data_uri": data_uri(FIX / "start.png")}},
    )
    res, _ = run_job("t2", kind, "start_plus_refs")
    out["jobs"] = [res]
    record("t2", out)
    return out


def step_t3():
    """T3：成功/失败任务的真实响应结构（错误请求不扣费）。"""
    print("== T3 响应与错误结构 ==")
    out = {"step": "t3"}
    cases = {
        "bad_model": base_kind("test", model="no-such-model-xyz"),
        "bad_duration": base_kind("test", duration_secs=16),
        "bad_aspect": base_kind("test", aspect_ratio="2.39:1"),
        "missing_prompt": {"kind": "video", "model": DEFAULT_MODEL, "resolution": "480p", "duration_secs": 5},
        "bad_refs_type": base_kind("test", references=[{"type": "image", "asset": {"type": "url", "url": "https://example.com/a.png"}, "role": "unknown_role"}]),
    }
    out["cases"] = {}
    for name, kind in cases.items():
        res = submit(kind, label=f"probe-t3-{name}")
        out["cases"][name] = {
            "http": res["status"],
            "elapsed": res["elapsed"],
            "body": res.get("json") or res.get("text"),
        }
        print(f"  [t3/{name}] HTTP {res['status']} {str(out['cases'][name]['body'])[:200]}")
    out["get_missing_job"] = http("GET", "/v1/jobs/does-not-exist-000")
    out["get_missing_job"]["body"] = out["get_missing_job"].get("json") or out["get_missing_job"].get("text")
    record("t3", out)
    return out


def step_t4():
    """T4：data_uri 传 1/3/5 MB，测单张与请求体大小上限。"""
    print("== T4 data_uri 大小上限 ==")
    out = {"step": "t4"}
    out["cases"] = {}
    for mb in (1, 3, 5):
        p = FIX / f"big_{mb}mb.png"
        kind = base_kind(
            "A photo of a single object. Static camera.",
            references=[{"type": "image", "asset": ref_asset(p), "role": "subject"}],
        )
        res = submit(kind, label=f"probe-t4-{mb}mb")
        case = {
            "file_bytes": p.stat().st_size,
            "http": res["status"],
            "elapsed": res["elapsed"],
            "body": res.get("json") or res.get("text"),
        }
        if res["status"] == 200 and res.get("json"):
            case["job_id"] = res["json"].get("id")
        out["cases"][f"{mb}mb"] = case
        print(f"  [t4/{mb}mb] {p.stat().st_size / 1024 / 1024:.2f} MB → HTTP {res['status']}")
        if res["status"] == 200 and res.get("json"):
            job, hist, elapsed = poll(res["json"]["id"])
            case["final_state"] = ((job or {}).get("status") or {}).get("state")
            case["seconds"] = elapsed
            print(f"  [t4/{mb}mb] 终态 {case['final_state']} 用时 {elapsed}s")
    record("t4", out)
    return out


def step_t5():
    """T5：同一 Idempotency-Key 连续提交两次，是否复用原任务。"""
    print("== T5 幂等键 ==")
    out = {"step": "t5"}
    idem = f"probe-t5-{int(time.time())}"
    kind = base_kind("A green card marked '2' fills the frame. Slow push-in.")
    first = submit(kind, idem=idem, label="probe-t5-first")
    second = submit(kind, idem=idem, label="probe-t5-second")
    out["idem_key"] = idem
    out["first"] = {"http": first["status"], "job_id": (first.get("json") or {}).get("id")}
    out["second"] = {"http": second["status"], "job_id": (second.get("json") or {}).get("id")}
    out["same_job"] = out["first"]["job_id"] == out["second"]["job_id"] and out["first"]["job_id"] is not None
    print(f"  [t5] 第一次={out['first']['job_id']} 第二次={out['second']['job_id']} 复用={out['same_job']}")
    if out["first"]["job_id"]:
        job, hist, elapsed = poll(out["first"]["job_id"])
        out["final_state"] = ((job or {}).get("status") or {}).get("state")
        out["seconds"] = elapsed
        url = output_url(job or {})
        if url:
            dest = OUT / "t5_idem.mp4"
            out["download"] = download(url, dest)
            out["video"] = video_meta(dest)
    record("t5", out)
    return out


def step_t6():
    """T6：取消进行中的任务，看 DELETE 行为与终态。"""
    print("== T6 取消任务 ==")
    out = {"step": "t6"}
    kind = base_kind("A long slow camera move across a large empty room. Static lighting.")
    res = submit(kind, label="probe-t6-cancel")
    out["submit"] = {"http": res["status"], "job_id": (res.get("json") or {}).get("id")}
    job_id = out["submit"]["job_id"]
    if job_id:
        time.sleep(6)
        d = http("DELETE", f"/v1/jobs/{job_id}")
        out["delete"] = {"http": d["status"], "body": d.get("json") or d.get("text")}
        print(f"  [t6] DELETE HTTP {d['status']} {str(out['delete']['body'])[:200]}")
        time.sleep(6)
        g = http("GET", f"/v1/jobs/{job_id}")
        out["after_delete"] = {"http": g["status"], "state": (((g.get("json") or {}).get("status") or {}).get("state"))}
        print(f"  [t6] 取消后状态={out['after_delete']['state']}")
    record("t6", out)
    return out


def step_t7():
    """T7：签名 URL 有效期（从 exp 参数读），并重复下载。"""
    print("== T7 签名 URL ==")
    out = {"step": "t7"}
    # 复用 auth 阶段已完成的 job（若没有就新跑一个）
    src = OUT / "auth_minimal.mp4"
    auth_path = OUT / "auth.json"
    job = None
    if auth_path.exists():
        data = json.loads(auth_path.read_text(encoding="utf-8"))
        job = (data.get("job") or {}).get("job_final")
    if not job:
        res, job = run_job("t7", base_kind("A red ball rolls slowly across a wooden table."), "url")
    url = output_url(job or {})
    out["signed_url_params"] = signed_params(url) if url else None
    out["has_url"] = bool(url)
    if url:
        dest = OUT / "t7_dl1.mp4"
        out["download_1"] = download(url, dest)
        time.sleep(2)
        out["download_2"] = download(url, OUT / "t7_dl2.mp4")
        print(f"  [t7] 参数={out['signed_url_params']} 两次下载 HTTP {out['download_1']['http']} / {out['download_2']['http']}")
    record("t7", out)
    return out


def step_t8():
    """T8：generate_audio true / false 的差别（音轨、价格）。"""
    print("== T8 自带音轨 ==")
    out = {"step": "t8"}
    for flag in (True, False):
        kind = base_kind("A red ball rolls slowly across a wooden table. Static camera.", generate_audio=flag)
        res, _ = run_job("t8", kind, f"audio_{str(flag).lower()}")
        out.setdefault("jobs", []).append(res)
    record("t8", out)
    return out


def step_t9():
    """T9：不同 model 名（缺省 / rsclaw-video-v3 / MiniMax-Hailuo-H3）实际调到哪个模型。"""
    print("== T9 模型名 ==")
    out = {"step": "t9"}
    cases = {
        "rsclaw": base_kind("A red ball rolls slowly across a wooden table."),
        "omitted": {k: v for k, v in base_kind("A red ball rolls slowly across a wooden table.").items() if k != "model"},
        "hailuo": base_kind("A red ball rolls slowly across a wooden table.", model="MiniMax-Hailuo-H3"),
    }
    out["cases"] = {}
    for name, kind in cases.items():
        res = submit(kind, label=f"probe-t9-{name}")
        case = {"http": res["status"], "body": res.get("json") or res.get("text")}
        if res["status"] == 200 and res.get("json"):
            case["job_id"] = res["json"].get("id")
            case["job_echo_model"] = (res["json"].get("kind") or {}).get("model")
        out["cases"][name] = case
        print(f"  [t9/{name}] HTTP {res['status']} 回显 model={case.get('job_echo_model')} body={str(case['body'])[:160]}")
    record("t9", out)
    return out


def step_t10():
    """T10：时长越界与 2K 限制的错误信息。"""
    print("== T10 时长与档位边界 ==")
    out = {"step": "t10"}
    cases = {
        "dur_4": base_kind("A red ball rolls.", duration_secs=4),
        "dur_3": base_kind("A red ball rolls.", duration_secs=3),
        "dur_16": base_kind("A red ball rolls.", duration_secs=16),
        "dur_float": base_kind("A red ball rolls.", duration_secs=4.6),
        "res_2k_dur_7": base_kind("A red ball rolls.", resolution="2k", duration_secs=7),
        "res_2k_dur_5": base_kind("A red ball rolls.", resolution="2k", duration_secs=5),
    }
    out["cases"] = {}
    for name, kind in cases.items():
        res = submit(kind, label=f"probe-t10-{name}")
        case = {"http": res["status"], "body": res.get("json") or res.get("text"), "est_cost_cny": cost_estimate(kind)}
        if res["status"] == 200 and res.get("json"):
            case["job_id"] = res["json"].get("id")
            job, hist, elapsed = poll(res["json"]["id"])
            case["final_state"] = ((job or {}).get("status") or {}).get("state")
            case["seconds"] = elapsed
        out["cases"][name] = case
        print(f"  [t10/{name}] HTTP {res['status']} {str(case['body'])[:160]} 终态={case.get('final_state')}")
    record("t10", out)
    return out


def step_t11():
    """T11：把已跑过的任务耗时汇总（排队 + 生成）。"""
    print("== T11 耗时汇总 ==")
    out = {"step": "t11", "jobs": []}
    for path in sorted(OUT.glob("*.json")):
        if path.name == "t11.json":
            continue
        data = json.loads(path.read_text(encoding="utf-8"))
        for job in collect_jobs(data):
            out["jobs"].append(job)
    out["summary"] = {
        "count": len(out["jobs"]),
        "max_seconds": max([j["total_seconds"] for j in out["jobs"] if j.get("total_seconds")] or [0]),
        "avg_seconds": round(sum(j["total_seconds"] for j in out["jobs"] if j.get("total_seconds")) / max(1, len(out["jobs"])), 1),
        "est_total_cny": round(sum(j.get("est_cost_cny", 0) for j in out["jobs"]), 2),
    }
    print(f"  {out['summary']}")
    record("t11", out)
    return out


def collect_jobs(data) -> list:
    jobs = []
    if isinstance(data, dict):
        if "job_id" in data and ("final_state" in data or "submit_http" in data):
            jobs.append(data)
        for v in data.values():
            if isinstance(v, (dict, list)):
                jobs.extend(collect_jobs(v))
    elif isinstance(data, list):
        for v in data:
            jobs.extend(collect_jobs(v))
    return jobs


STEPS = {
    "auth": step_auth,
    "t1": step_t1,
    "t2": step_t2,
    "t3": step_t3,
    "t4": step_t4,
    "t5": step_t5,
    "t6": step_t6,
    "t7": step_t7,
    "t8": step_t8,
    "t9": step_t9,
    "t10": step_t10,
    "t11": step_t11,
}


def main():
    for stream in (sys.stdout, sys.stderr):
        try:
            stream.reconfigure(encoding="utf-8", errors="replace")
        except Exception:
            pass
    ap = argparse.ArgumentParser()
    ap.add_argument("steps", nargs="*", default=["auth"], help="要跑的探测项：auth t1 t2 t3 t4 t5 t6 t7 t8 t9 t10 t11 all")
    ap.add_argument("--list", action="store_true", help="只列出计划与预估花费")
    args = ap.parse_args()

    if not (FIX / "ref_1.png").exists():
        print("缺少素材，先跑 python tools/probe/make_fixtures.py")
        return 1

    steps = list(STEPS) if "all" in args.steps else args.steps
    if args.list:
        plan = {
            "auth": "1 个任务（¥0.25）",
            "t1": "3 个任务（¥0.75）",
            "t2": "1 个任务（¥0.25）",
            "t3": "错误请求（免费）",
            "t4": "1~3 个任务（¥0.25~0.75）",
            "t5": "1 个任务（幂等复用，¥0.25）",
            "t6": "1 个任务（取消，可能仍计费）",
            "t7": "复用 auth 的任务（免费）",
            "t8": "2 个任务（¥0.5）",
            "t9": "最多 3 个任务（¥0.75）",
            "t10": "最多 3 个任务（¥0.75）",
            "t11": "汇总（免费）",
        }
        for s in steps:
            print(f"  {s:5s} {plan.get(s, '')}")
        return 0

    print(f"Base URL: {BASE}")
    k = key()
    print(f"Key: {k[:4]}****{k[-4:] if len(k) > 8 else ''} (len={len(k)})")

    # 预检：先用最便宜的一步确认鉴权通不通，避免后面白花钱
    pre = http("GET", "/v1/jobs?limit=1")
    if pre["status"] in (401, 403):
        print(f"预检失败：HTTP {pre['status']} {pre.get('json') or pre.get('text')}")
        print("Key 未被接受，已中止（没有创建任何任务，没有扣费）。")
        return 2
    print(f"预检通过：HTTP {pre['status']}\n")

    for s in steps:
        if s not in STEPS:
            print(f"未知探测项：{s}")
            continue
        STEPS[s]()
    print(f"\n全部结果在 {OUT}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
