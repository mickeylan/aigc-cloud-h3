"""用「故意写错类型」的方式探服务端 schema。

服务端在校验失败时会把「期望的字段」写进错误信息，这样不用创建任务就能拿到结构。
这些请求预期都是 400，不扣费；但如果某个写法被接受了，就真的会建任务（脚本会提示）。

    python tools/probe/schema_probe.py
"""

import importlib.util
import sys
from pathlib import Path

sys.stdout.reconfigure(encoding="utf-8", errors="replace")
ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("qp", ROOT / "tools" / "probe" / "qishu_probe.py")
qp = importlib.util.module_from_spec(spec)
spec.loader.exec_module(qp)

IMG = qp.data_uri(qp.FIX / "ref_1.png")

CASES = {
    "top_unknown_field": {"kind": {"kind": "video", "prompt": "p", "model": "rsclaw-video-v3"}, "unknown_top": 1},
    "top_user_id_type": {"kind": {"kind": "video", "prompt": "p", "model": "rsclaw-video-v3"}, "user_id": 123},
    "top_label_type": {"kind": {"kind": "video", "prompt": "p", "model": "rsclaw-video-v3"}, "label": 123},
    "top_metadata_type": {"kind": {"kind": "video", "prompt": "p", "model": "rsclaw-video-v3"}, "metadata": "x"},
    "prompt_optimizer_string": {"kind": {"kind": "video", "prompt": "p", "model": "rsclaw-video-v3", "prompt_optimizer": "x"}},
    "prompt_optimizer_unknown": {"kind": {"kind": "video", "prompt": "p", "model": "rsclaw-video-v3", "prompt_optimizer": {"zzz": 1}}},
    "frames_string": {"kind": {"kind": "video", "prompt": "p", "model": "rsclaw-video-v3", "frames": "x"}},
    "frames_start_unknown": {"kind": {"kind": "video", "prompt": "p", "model": "rsclaw-video-v3", "frames": {"start": {"zzz": 1}}}},
    "frames_start_url_field": {"kind": {"kind": "video", "prompt": "p", "model": "rsclaw-video-v3", "frames": {"start": {"type": "url"}}}},
    "frames_start_badtype": {"kind": {"kind": "video", "prompt": "p", "model": "rsclaw-video-v3", "frames": {"start": {"type": "zzz"}}}},
    "frames_end_unknown": {"kind": {"kind": "video", "prompt": "p", "model": "rsclaw-video-v3", "frames": {"end": {"zzz": 1}}}},
    "refs_not_array": {"kind": {"kind": "video", "prompt": "p", "model": "rsclaw-video-v3", "references": "x"}},
    "ref_unknown_field": {"kind": {"kind": "video", "prompt": "p", "model": "rsclaw-video-v3", "references": [{"zzz": 1}]}},
    "ref_asset_unknown": {"kind": {"kind": "video", "prompt": "p", "model": "rsclaw-video-v3", "references": [{"type": "image", "role": "subject", "asset": {"zzz": 1}}]}},
    "ref_asset_type_bad": {"kind": {"kind": "video", "prompt": "p", "model": "rsclaw-video-v3", "references": [{"type": "image", "role": "subject", "asset": {"type": "zzz"}}]}},
    "ref_no_asset": {"kind": {"kind": "video", "prompt": "p", "model": "rsclaw-video-v3", "references": [{"type": "image", "role": "subject"}]}},
    "ref_type_bad": {"kind": {"kind": "video", "prompt": "p", "model": "rsclaw-video-v3", "references": [{"type": "zzz", "role": "subject", "asset": {"type": "data_uri", "data_uri": IMG}}]}},
    "generate_audio_string": {"kind": {"kind": "video", "prompt": "p", "model": "rsclaw-video-v3", "generate_audio": "yes"}},
    "seed_string": {"kind": {"kind": "video", "prompt": "p", "model": "rsclaw-video-v3", "seed": "abc"}},
    "seed_negative": {"kind": {"kind": "video", "prompt": "p", "model": "rsclaw-video-v3", "seed": -1}},
    "kind_type_bad": {"kind": {"kind": "zzz", "prompt": "p", "model": "rsclaw-video-v3"}},
    "resolution_int": {"kind": {"kind": "video", "prompt": "p", "model": "rsclaw-video-v3", "resolution": 480}},
}


def main():
    for name, body in CASES.items():
        res = qp.http("POST", "/v1/jobs", body)
        body_txt = res.get("json") or res.get("text")
        flag = "!! 已建任务（花钱）" if res["status"] == 200 else ""
        print(f"{name:24s} HTTP {res['status']} {flag} {str(body_txt)[:330]}")
        if res["status"] == 200:
            job_id = (res.get("json") or {}).get("id")
            d = qp.http("DELETE", f"/v1/jobs/{job_id}")
            print(f"    -> 立即取消 {job_id} DELETE HTTP {d['status']}")
    qp.record("schema-probe", {"note": "故意写错类型，预期 400；被接受的立即取消"})


if __name__ == "__main__":
    main()
