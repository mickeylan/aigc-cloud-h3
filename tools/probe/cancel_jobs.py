"""按 label 前缀取消批量任务（用于误建任务的止损）。

    python tools/probe/cancel_jobs.py probe-err-          # 取消所有 label 以此开头的任务
    python tools/probe/cancel_jobs.py probe-err- --dry    # 只列出来不取消
"""

import importlib.util
import sys
from pathlib import Path

sys.stdout.reconfigure(encoding="utf-8", errors="replace")
ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("qp", ROOT / "tools" / "probe" / "qishu_probe.py")
qp = importlib.util.module_from_spec(spec)
spec.loader.exec_module(qp)


def main():
    prefix = sys.argv[1]
    dry = "--dry" in sys.argv
    listing = qp.http("GET", "/v1/jobs?limit=100")
    if listing["status"] != 200:
        print("列表拉取失败:", listing["status"], listing.get("text"))
        return 1
    jobs = listing["json"].get("data") or []
    hit = 0
    for job in jobs:
        label = ((job.get("metadata") or {}).get("label")) or ""
        if not label.startswith(prefix):
            continue
        hit += 1
        state = (job.get("status") or {}).get("state")
        if dry:
            print(f"[dry] {job['id']} label={label} state={state}")
            continue
        res = qp.http("DELETE", f"/v1/jobs/{job['id']}")
        print(f"{job['id']} label={label} state={state} -> DELETE HTTP {res['status']} {str(res.get('json') or res.get('text'))[:120]}")
    print(f"匹配 {hit} 个任务（label 前缀 {prefix}）")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
