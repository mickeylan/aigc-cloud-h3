"""一批纯错误请求（都不建任务、不扣费），用来摸清参数校验与错误码。

    python tools/probe/error_matrix.py
"""

import importlib.util
import json
import sys
from pathlib import Path

sys.stdout.reconfigure(encoding="utf-8", errors="replace")
ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("qp", ROOT / "tools" / "probe" / "qishu_probe.py")
qp = importlib.util.module_from_spec(spec)
spec.loader.exec_module(qp)


def base(**over):
    kind = {
        "kind": "video",
        "prompt": "probe",
        "model": "rsclaw-video-v3",
        "resolution": "480p",
        "aspect_ratio": "16:9",
        "duration_secs": 5,
    }
    kind.update(over)
    return kind


CASES = {
    "duration_3": base(duration_secs=3),
    "duration_16": base(duration_secs=16),
    "duration_float_4.6": base(duration_secs=4.6),
    "duration_0": base(duration_secs=0),
    "resolution_4k": base(resolution="4k"),
    "resolution_480P_upper": base(resolution="480P"),
    "aspect_21:9": base(aspect_ratio="21:9"),
    "aspect_2.39:1": base(aspect_ratio="2.39:1"),
    "model_empty": base(model=""),
    "model_hailuo": base(model="MiniMax-Hailuo-H3"),
    "model_seedance": base(model="doubao-seedance-2-5"),
    "model_sora_v1": base(model="rsclaw-video-v1"),
    "kind_image": {"kind": "image", "prompt": "probe"},
    "unknown_kind_field": base(unknown_field=1),
    "negative_prompt_ok": base(negative_prompt="text, watermark"),
    "seed_ok": base(seed=12345),
    "prompt_empty": base(prompt=""),
    "prompt_too_long": base(prompt="x" * 30000),
    "ref_role_style": base(references=[{"type": "image", "asset": {"type": "data_uri", "data_uri": qp.data_uri(qp.FIX / "ref_1.png")}, "role": "style"}]),
    "ref_type_video": base(references=[{"type": "video", "asset": {"type": "data_uri", "data_uri": qp.data_uri(qp.FIX / "ref_1.png")}, "role": "motion"}]),
    "ref_asset_type_url": base(references=[{"type": "image", "asset": {"type": "url", "url": "https://example.com/a.png"}, "role": "subject"}]),
    "frame_start_ok": base(frames={"start": {"type": "data_uri", "data_uri": qp.data_uri(qp.FIX / "start.png")}}),
    "frame_type_job_output": base(frames={"start": {"type": "job_output", "job_output": "job_x"}}),
    "metadata_ok": base(),
}


def main():
    results = {}
    for name, kind in CASES.items():
        body = {"kind": kind, "label": f"probe-err-{name}"}
        if name == "metadata_ok":
            body["metadata"] = {"probe": name}
        res = qp.http("POST", "/v1/jobs", body)
        results[name] = {
            "http": res["status"],
            "elapsed": res["elapsed"],
            "body": res.get("json") or res.get("text"),
        }
        print(f"{name:24s} HTTP {res['status']}  {json.dumps(results[name]['body'], ensure_ascii=False)[:170]}")
    qp.record("error-matrix", {"step": "error-matrix", "cases": results})


if __name__ == "__main__":
    main()
