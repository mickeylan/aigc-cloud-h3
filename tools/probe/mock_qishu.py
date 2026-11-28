"""本地 mock 的栖枢 API，用来在花钱前验证探测脚本本身没问题。

    python tools/probe/mock_qishu.py            # 监听 127.0.0.1:8899
    QISHU_BASE_URL=http://127.0.0.1:8899 QISHU_API_KEY=mock python tools/probe/qishu_probe.py auth t1 t3

实现：POST /v1/jobs 建任务（校验 duration/aspect/role），GET /v1/jobs/{id} 轮询，
DELETE 取消，GET /mock/out.mp4 返回一段 5 秒 480p 测试视频。
"""

import json
import subprocess
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlparse

sys.stdout.reconfigure(encoding="utf-8", errors="replace")

ROOT = Path(__file__).resolve().parents[2]
OUT_MP4 = ROOT / ".local" / "mock_out.mp4"

STATE = {}
LOCK = threading.Lock()
COUNTER = [0]
POLLS_NEEDED = 2


def make_video(path: str) -> None:
    subprocess.run(
        ["ffmpeg", "-y", "-v", "error", "-f", "lavfi", "-i", "color=c=green:s=854x480:d=5:r=24",
         "-f", "lavfi", "-i", "sine=frequency=440:duration=5", "-c:v", "libx264", "-pix_fmt", "yuv420p",
         "-c:a", "aac", "-shortest", path],
        check=True,
    )


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        sys.stdout.write("[mock] " + fmt % args + "\n")

    def _send(self, code: int, payload):
        body = json.dumps(payload).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _auth(self) -> bool:
        hdr = self.headers.get("Authorization", "")
        if not hdr.startswith("Bearer ") or len(hdr) < 10:
            self._send(401, {"error": {"message": "missing Authorization: Bearer header", "type": "authentication_error"}})
            return False
        return True

    def do_GET(self):
        path = urlparse(self.path).path
        if path == "/mock/out.mp4":
            data = OUT_MP4.read_bytes()
            self.send_response(200)
            self.send_header("Content-Type", "video/mp4")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            return
        if not self._auth():
            return
        if path == "/v1/jobs":
            self._send(200, {"object": "list", "data": [], "has_more": False})
            return
        if path.startswith("/v1/jobs/"):
            job_id = path.split("/")[-1]
            with LOCK:
                job = STATE.get(job_id)
                if not job:
                    self._send(404, {"error": {"message": "job not found", "type": "not_found_error"}})
                    return
                job["polls"] += 1
                if job["polls"] >= POLLS_NEEDED:
                    job["status"] = {
                        "state": "completed",
                        "outputs": [{"url": f"http://127.0.0.1:8899/mock/out.mp4?exp=9999999999&sig=deadbeef"}],
                    }
            self._send(200, job)
            return
        self._send(404, {"error": {"message": "not found"}})

    def do_POST(self):
        if not self._auth():
            return
        length = int(self.headers.get("Content-Length", 0))
        raw = self.rfile.read(length)
        try:
            body = json.loads(raw)
        except Exception:
            self._send(400, {"error": {"message": "bad json", "type": "invalid_request_error"}})
            return
        kind = body.get("kind") or {}
        dur = kind.get("duration_secs")
        if dur is not None and not isinstance(dur, int):
            self._send(422, {"error": {"message": f"duration_secs must be integer, got {dur}", "type": "invalid_request_error"}})
            return
        if isinstance(dur, int) and not (4 <= dur <= 15):
            self._send(422, {"error": {"message": f"duration_secs {dur} out of range (4-15)", "type": "invalid_request_error"}})
            return
        if kind.get("resolution") == "2k" and dur not in (5, 10, 15):
            self._send(422, {"error": {"message": "2k only supports 5/10/15", "type": "invalid_request_error"}})
            return
        if kind.get("aspect_ratio") not in (None, "16:9", "9:16", "4:3", "3:4", "21:9", "1:1"):
            self._send(422, {"error": {"message": "bad aspect_ratio", "type": "invalid_request_error"}})
            return
        for ref in kind.get("references") or []:
            if (ref.get("role") or "subject") not in ("subject", "scene", "style"):
                self._send(422, {"error": {"message": f"bad role {ref.get('role')}", "type": "invalid_request_error"}})
                return
        with LOCK:
            COUNTER[0] += 1
            job_id = f"mock-job-{COUNTER[0]}"
            job = {
                "id": job_id,
                "label": body.get("label"),
                "metadata": body.get("metadata"),
                "kind": kind,
                "status": {"state": "queued"},
                "polls": 0,
            }
            STATE[job_id] = job
        self._send(200, job)

    def do_DELETE(self):
        if not self._auth():
            return
        job_id = urlparse(self.path).path.split("/")[-1]
        with LOCK:
            job = STATE.get(job_id)
            if not job:
                self._send(404, {"error": {"message": "job not found", "type": "not_found_error"}})
                return
            job["status"] = {"state": "cancelled"}
        self._send(200, {"id": job_id, "status": {"state": "cancelled"}})


def main():
    OUT_MP4.parent.mkdir(parents=True, exist_ok=True)
    make_video(OUT_MP4)
    srv = ThreadingHTTPServer(("127.0.0.1", 8899), Handler)
    print("mock 栖枢 API 监听 http://127.0.0.1:8899")
    srv.serve_forever()


if __name__ == "__main__":
    main()
