"""生成实测用的本地素材（不依赖任何真实项目数据）。

产出到 tools/probe/fixtures/：
  ref_1.png  红色卡片，中央写 1
  ref_2.png  绿色卡片，中央写 2
  ref_3.png  蓝色卡片，中央写 3
  start.png / end.png  首尾帧用的纯色图
  big_1mb.png / big_3mb.png / big_5mb.png  随机噪声，用于测 data_uri 大小上限

用法：python tools/probe/make_fixtures.py
"""

import os
import random
from pathlib import Path

from PIL import Image, ImageDraw

FIX = Path(__file__).resolve().parent / "fixtures"
COLORS = {1: (220, 40, 40), 2: (40, 200, 60), 3: (60, 90, 230)}


def card(n: int, size: int = 640) -> Image.Image:
    img = Image.new("RGB", (size, size), COLORS[n])
    d = ImageDraw.Draw(img)
    # 白色描边 + 白色大数字，方便从视频帧里判断是哪张参考图
    d.rectangle([20, 20, size - 20, size - 20], outline=(255, 255, 255), width=12)
    d.text((size // 2 - 60, size // 2 - 90), str(n), fill=(255, 255, 255))
    d.text((size // 2 - 110, size // 2 + 20), f"REF-{n}", fill=(255, 255, 255))
    return img


def noise(target_mb: float) -> Image.Image:
    """随机噪声 PNG，几乎不可压缩，体积接近像素数。"""
    random.seed(1234 + int(target_mb))
    side = int((target_mb * 1024 * 1024 / 3) ** 0.5)
    side = max(64, side)
    raw = bytes(random.getrandbits(8) for _ in range(side * side * 3))
    img = Image.frombytes("RGB", (side, side), raw)
    return img


def main() -> None:
    FIX.mkdir(parents=True, exist_ok=True)
    for n in (1, 2, 3):
        p = FIX / f"ref_{n}.png"
        card(n).save(p)
        print(f"{p.name}: {p.stat().st_size / 1024:.0f} KB")

    for name, color in (("start", (250, 240, 210)), ("end", (20, 30, 40))):
        p = FIX / f"{name}.png"
        Image.new("RGB", (640, 360), color).save(p)
        print(f"{p.name}: {p.stat().st_size / 1024:.0f} KB")

    for mb in (1, 3, 5):
        p = FIX / f"big_{mb}mb.png"
        noise(mb).save(p)
        print(f"{p.name}: {p.stat().st_size / 1024:.0f} KB")


if __name__ == "__main__":
    main()
