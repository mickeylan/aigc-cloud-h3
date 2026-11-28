"""剩余探测项的批量执行器（每个子项一个 step，可分进程并行跑）。

    python tools/probe/batch2.py t1b t2 dur4      # 一个进程里顺序跑
    python tools/probe/batch2.py t4 t5 t6 t8 t7    # 另一个进程

子项：
  t1b  prompt_optimizer=false 时，提示词是否逐字提交、是否仍认 <Picture N>
  t2   首帧 + 参考图同时提交，看首帧占不占参考图名额
  t4   data_uri 传 1/3/5 MB，撞到上限就停
  t5   同一 Idempotency-Key 提交两次是否复用
  t6   取消进行中的任务，看终态与是否计费
  t7   成片 URL 能否免鉴权下载、是否有时效
  t8   generate_audio=false
  dur4 时长 4 秒 + 480p/9:16，用来确认分辨率与画幅的尺寸映射
"""

import importlib.util
import sys
import time
from pathlib import Path

sys.stdout.reconfigure(encoding="utf-8", errors="replace")
ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("qp", ROOT / "tools" / "probe" / "qishu_probe.py")
qp = importlib.util.module_from_spec(spec)
spec.loader.exec_module(qp)

FIX = qp.FIX
REFS = [{"type": "image", "asset": qp.ref_asset(FIX / f"ref_{n}.png"), "role": "subject"} for n in (1, 2, 3)]

GREEN_PROMPT = (
    "<Picture 1> is the red card marked '1'. <Picture 2> is the green card marked '2'. "
    "<Picture 3> is the blue card marked '3'. [Shot 1] A slow push-in on the green card marked '2'; "
    "the red card and the blue card are not in this shot. The green card fills the frame."
)


def t1b():
    """prompt_optimizer=false：提示词是否逐字提交。"""
    kind = qp.base_kind(GREEN_PROMPT, references=REFS, prompt_optimizer=False)
    res, job = qp.run_job("t1b", kind, "optimizer_off")
    out = {"step": "t1b", "job": res}
    qp.record("t1b", out)
    return out


def t2():
    """首帧 + 2 张参考图。"""
    kind = qp.base_kind(
        "<Picture 1> is the red card marked '1'. <Picture 2> is the green card marked '2'. "
        "[Shot 1] The green card marked '2' fills the frame.",
        references=REFS[:2],
        frames={"start": {"type": "data_uri", "data_uri": qp.data_uri(FIX / "start.png")}},
    )
    res, job = qp.run_job("t2", kind, "start_plus_refs")
    qp.record("t2", {"step": "t2", "job": res})
    return res


def t4():
    """data_uri 体积上限：1MB → 3MB → 5MB，撞到 400 就停。"""
    cases = {}
    for mb in (1, 3, 5):
        p = FIX / f"big_{mb}mb.png"
        kind = qp.base_kind(
            "A photo of a single object. Static camera.",
            references=[{"type": "image", "asset": qp.ref_asset(p), "role": "subject"}],
        )
        res = qp.submit(kind, label=f"probe-t4-{mb}mb")
        case = {"file_bytes": p.stat().st_size, "http": res["status"], "body": res.get("json") or res.get("text")}
        if res["status"] == 200:
            job, hist, elapsed = qp.poll(res["json"]["id"])
            case["final_state"] = ((job or {}).get("status") or {}).get("state")
            case["seconds"] = elapsed
            case["job_id"] = res["json"]["id"]
        cases[f"{mb}mb"] = case
        print(f"  [t4/{mb}mb] {p.stat().st_size / 1024 / 1024:.2f} MB -> HTTP {res['status']} 终态={case.get('final_state')}")
        if res["status"] != 200:
            break
    qp.record("t4", {"step": "t4", "cases": cases})
    return cases


def t5():
    """幂等键。"""
    idem = f"probe-t5-{int(time.time())}"
    kind = qp.base_kind("A green card marked '2' fills the frame. Slow push-in.")
    first = qp.submit(kind, idem=idem, label="probe-t5-first")
    second = qp.submit(kind, idem=idem, label="probe-t5-second")
    out = {
        "idem_key": idem,
        "first": {"http": first["status"], "job_id": (first.get("json") or {}).get("id")},
        "second": {"http": second["status"], "job_id": (second.get("json") or {}).get("id")},
    }
    out["same_job"] = out["first"]["job_id"] == out["second"]["job_id"] and out["first"]["job_id"] is not None
    print(f"  [t5] first={out['first']['job_id']} second={out['second']['job_id']} 复用={out['same_job']}")
    if out["first"]["job_id"]:
        job, hist, elapsed = qp.poll(out["first"]["job_id"])
        out["final_state"] = ((job or {}).get("status") or {}).get("state")
        out["seconds"] = elapsed
        url = qp.output_url(job or {})
        if url:
            out["signed_url_params"] = qp.signed_params(url)
            dest = qp.OUT / "t5_idem.mp4"
            out["download"] = qp.download(url, dest)
            out["video"] = qp.video_meta(dest)
    qp.record("t5", {"step": "t5", **out})
    return out


def t6():
    """取消进行中的任务。"""
    kind = qp.base_kind("A long slow camera move across a large empty room. Static lighting.")
    res = qp.submit(kind, label="probe-t6-cancel")
    job_id = (res.get("json") or {}).get("id")
    out = {"submit": {"http": res["status"], "job_id": job_id}}
    if job_id:
        time.sleep(20)
        d = qp.http("DELETE", f"/v1/jobs/{job_id}")
        out["delete"] = {"http": d["status"], "state": (((d.get("json") or {}).get("status") or {}).get("state"))}
        time.sleep(20)
        g = qp.http("GET", f"/v1/jobs/{job_id}")
        j = g.get("json") or {}
        out["after_delete"] = {
            "http": g["status"],
            "state": ((j.get("status") or {}).get("state")),
            "usage": j.get("usage"),
        }
        print(f"  [t6] DELETE HTTP {d['status']} 之后状态={out['after_delete']['state']} usage={out['after_delete']['usage']}")
    qp.record("t6", {"step": "t6", **out})
    return out


def t7():
    """成片 URL：免鉴权下载 + 时效。"""
    out = {"step": "t7"}
    listing = qp.http("GET", "/v1/jobs?limit=20")
    jobs = (listing["json"] or {}).get("data") or []
    url = None
    for j in jobs:
        if (j.get("status") or {}).get("state") == "completed":
            url = qp.output_url(j)
            if url:
                out["source_job"] = j["id"]
                break
    out["url_params"] = qp.signed_params(url) if url else None
    if url:
        dest = qp.OUT / "t7_dl_noauth.mp4"
        out["download_no_auth"] = qp.download(url, dest)
        print(f"  [t7] 免鉴权下载 HTTP {out['download_no_auth']['http']} 大小 {out['download_no_auth']['bytes']}")
        time.sleep(3)
        out["download_again"] = qp.download(url, qp.OUT / "t7_dl_again.mp4")
    qp.record("t7", out)
    return out


def t8():
    """generate_audio=false。"""
    kind = qp.base_kind("A red ball rolls slowly across a wooden table. Static camera.", generate_audio=False)
    res, job = qp.run_job("t8", kind, "audio_off")
    qp.record("t8", {"step": "t8", "job": res})
    return res


def dur4():
    """时长 4 秒 + 480p/9:16，确认尺寸映射。"""
    out = {}
    for tag, over in (("dur4", {"duration_secs": 4}), ("vertical_9x16", {"aspect_ratio": "9:16"})):
        kind = qp.base_kind("A red ball rolls slowly across a wooden table. Static camera.", **over)
        res, job = qp.run_job("dur4", kind, tag)
        out[tag] = res
    qp.record("dur4", {"step": "dur4", "jobs": out})
    return out


def t2b():
    """关掉优化器时，frames.start 是否真的约束第一帧。

    start.png 是米色空白，参考图是红/绿卡；提示词要求画面是绿色。
    若成片第 0 帧是米色 → 首帧生效；若是红色 → 首帧被忽略。
    """
    kind = qp.base_kind(
        "<Picture 1> is the red card marked '1'. <Picture 2> is the green card marked '2'. "
        "[Shot 1] The green card marked '2' fills the frame.",
        references=REFS[:2],
        frames={"start": {"type": "data_uri", "data_uri": qp.data_uri(FIX / "start.png")}},
        prompt_optimizer=False,
    )
    res, job = qp.run_job("t2b", kind, "start_frame_off")
    qp.record("t2b", {"step": "t2b", "job": res})
    return res


STEPS = {"t1b": t1b, "t2": t2, "t2b": t2b, "t4": t4, "t5": t5, "t6": t6, "t7": t7, "t8": t8, "dur4": dur4}


def main():
    steps = sys.argv[1:] or ["t1b"]
    for s in steps:
        if s not in STEPS:
            print(f"未知子项 {s}")
            continue
        print(f"== {s} ==", flush=True)
        try:
            STEPS[s]()
        except Exception as exc:
            print(f"  !! {s} 出错: {type(exc).__name__}: {exc}")
    print("完成")


if __name__ == "__main__":
    main()
