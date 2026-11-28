"""对已下载的视频做多点抽帧，判断每个时间点画面里是第几张参考图。

    python tools/probe/analyze_frames.py .local/probe-results/t1_markers_red.mp4 ...
"""

import importlib.util
import subprocess
import sys
from pathlib import Path

from PIL import Image

sys.stdout.reconfigure(encoding="utf-8", errors="replace")
ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("qp", ROOT / "tools" / "probe" / "qishu_probe.py")
qp = importlib.util.module_from_spec(spec)
spec.loader.exec_module(qp)

REF_COLORS = {1: (220, 40, 40), 2: (40, 200, 60), 3: (60, 90, 230)}
TS = [0.05, 0.2, 0.35, 0.5, 0.65, 0.8, 0.95]


def classify(img: Image.Image) -> tuple:
    w, h = img.size
    crop = img.crop((w // 4, h // 4, w * 3 // 4, h * 3 // 4)).resize((32, 32))
    px = list(crop.getdata())
    rgb = tuple(sum(c[i] for c in px) // len(px) for i in range(3))
    best = min(REF_COLORS, key=lambda n: sum((rgb[i] - REF_COLORS[n][i]) ** 2 for i in range(3)))
    return rgb, best


def analyze(path: Path) -> None:
    meta = qp.video_meta(path)
    dur = meta.get("duration") or 0
    print(f"== {path.name}  时长 {dur}s  {meta.get('width')}x{meta.get('height')}  音轨={meta.get('has_audio')}")
    out = Path(".local/probe-results") / f"{path.stem}_frames.txt"
    lines = []
    for frac in TS:
        ts = max(0.05, dur * frac)
        png = out.parent / f"{out.stem}_{int(frac * 100):03d}.png"
        subprocess.run(["ffmpeg", "-y", "-v", "error", "-ss", f"{ts:.2f}", "-i", str(path), "-frames:v", "1", str(png)],
                       capture_output=True, timeout=120)
        if not png.exists():
            continue
        rgb, best = classify(Image.open(png).convert("RGB"))
        lines.append(f"  t={frac:.2f}s rgb={rgb} -> 参考图{best}")
    print("\n".join(lines))
    out.with_suffix(".txt").write_text("\n".join(lines), encoding="utf-8")


def main():
    targets = [Path(a) for a in sys.argv[1:]] or sorted(Path(".local/probe-results").glob("*.mp4"))
    for t in targets:
        analyze(t)


if __name__ == "__main__":
    main()
