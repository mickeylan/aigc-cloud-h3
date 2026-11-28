"""首帧约束实验：栖枢的 `frames.start` 到底约束不约束第一帧。

背景
----
T2/T2b 没能定论，因为那两次的提示词（「绿色卡片填满画面」）和首帧内容（米色空白）
互相冲突，模型画绿既可以解释成「听提示词」，也可以解释成「首帧输了」。
两个解释无法区分。

这里是两个不带 references 的探索性案例，首帧与提示词均不同，
并非只改变一个变量的严格对照。仅观察各自输出开头是否保留输入首帧：

| 变体 | 首帧 | 提示词 | 若首帧生效 | 若首帧无效 |
|---|---|---|---|---|
| A | 米色空白 | "A red card marked '1' fills the frame." | 第一帧偏米 | 第一帧偏红 |
| B | 红色卡片 1 | "A green card marked '2' fills the frame." | 第一帧偏红 | 第一帧偏绿 |

两个变体的提示词与首帧颜色始终**相反**，且都不带 references——
模型也可能从首帧过渡到提示词目标。不能用后续画面的颜色判断第 0 帧是否受约束，
也不能由两个案例推广到首帧与 references 同时使用的情况。

判定
----
对每个成片在 0 / 0.05 / 0.20 / 0.35 / 0.50 / 0.65 / 0.80 / 0.95 秒抽帧，
取画面中央区域的平均色，看它随时间怎么走：

- 首帧生效 → 开头几帧偏向**首帧色**，之后才过渡到提示词描述的内容
- 首帧无效 → 全程都是**提示词色**，开头也不例外

混用对照（`mixed`）
------------------
各自对应一个仅首帧案例，首帧与提示词完全相同，**只多加一张参考图**：

| 变体 | 对应 | 首帧 | 参考图 | 第 0 帧若首帧仍生效 | 若参考图压过首帧 |
|---|---|---|---|---|---|
| C | B | 红卡 1 | 绿卡 2（subject） | 红 | 绿 |
| D | A | 米色空白 | 红卡 1（subject） | 米 | 红 |

用法
----
    python tools/probe/start_frame_probe.py start_only   # A/B：只带首帧
    python tools/probe/start_frame_probe.py mixed        # C/D：首帧 + 一张参考图

费用：每组 2 个 5 秒 480p 任务，约 ¥0.5。每个变体固定幂等键，
中途断掉重跑只会复用原任务（T5 已验证同键同 job_id），不会重复扣费。
"""

from __future__ import annotations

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

FIX = Path(__file__).resolve().parent / "fixtures"
OUT = qp.OUT

# 绝对秒数，必须包含真正的第 0 帧；不是成片时长的比例。
SAMPLE_SECONDS = [0.0, 0.05, 0.20, 0.35, 0.50, 0.65, 0.80, 0.95]


def central_rgb(path: Image.Image) -> tuple[int, int, int]:
    """画面中央区域的平均色。"""
    w, h = path.size
    crop = path.crop((w // 4, h // 4, w * 3 // 4, h * 3 // 4)).resize((32, 32))
    px = list(crop.getdata())
    return tuple(sum(c[i] for c in px) // len(px) for i in range(3))


def hue_of(rgb: tuple[int, int, int]) -> str:
    """粗判色相，只用于人读。"""
    r, g, b = rgb
    mx, mn = max(rgb), min(rgb)
    if mx - mn < 30:
        return f"灰白({mx})"
    if r == mx:
        if g > b:
            return "黄橙"
        return "红"
    if g == mx:
        return "绿"
    if b == mx:
        return "蓝"
    return "紫"


def sample_frames(video: Path, tag: str) -> list[tuple[float, tuple[int, int, int], str]]:
    """在多个时间点抽帧，返回 [(秒, rgb, 色相描述)]。"""
    rows = []
    for ts in SAMPLE_SECONDS:
        png = OUT / f"sf_{tag}_ms{round(ts * 1000):04d}.png"
        subprocess.run(
            ["ffmpeg", "-y", "-v", "error", "-ss", f"{ts:.2f}", "-i", str(video), "-frames:v", "1", str(png)],
            capture_output=True,
            timeout=120,
            check=True,
        )
        if not png.exists():
            raise RuntimeError(f"抽帧未生成文件：{png}")
        rgb = central_rgb(Image.open(png).convert("RGB"))
        rows.append((ts, rgb, hue_of(rgb)))
    return rows


def variant(tag: str, start_png: str, prompt: str, ref_pngs: tuple[str, ...] = ()) -> dict:
    """跑一个变体：带首帧，可选带 subject 参考图。"""
    print(f"\n=== 变体 {tag} ===")
    print(f"  首帧：{start_png}")
    print(f"  参考图：{list(ref_pngs) or '无'}")
    print(f"  提示词：{prompt}")

    refs = [{"type": "image", "asset": qp.ref_asset(FIX / p), "role": "subject"} for p in ref_pngs]
    kind = qp.base_kind(
        prompt,
        references=refs,
        frames={"start": {"type": "data_uri", "data_uri": qp.data_uri(FIX / start_png)}},
        prompt_optimizer=False,
        generate_audio=False,
    )
    res, _ = qp.run_job(f"sf_{tag}", kind, tag, idem=f"probe-sf-{tag}-20261128")
    if res.get("final_state") != "completed":
        print(f"  终态 {res.get('final_state')}，跳过抽帧")
        return res

    video = OUT / f"sf_{tag}_{tag}.mp4"
    if not video.exists():
        print("  没下到成片")
        return res

    rows = sample_frames(video, tag)
    print(f"  抽帧结果（成片 {qp.video_meta(video).get('duration')}s）：")
    for ts, rgb, hue in rows:
        print(f"    t={ts:.2f}s  rgb={rgb}  {hue}")

    res["frames"] = [{"t": round(ts, 3), "rgb": list(rgb), "hue": hue} for ts, rgb, hue in rows]
    qp.record(f"sf_{tag}", res)
    return res


# 组名 → [(tag, 首帧, 提示词, 参考图)]
SETS = {
    "start_only": [
        ("a_beige_red_prompt", "start.png", "[Shot 1] A red card marked '1' fills the frame.", ()),
        ("b_red_beige_prompt", "ref_1.png", "[Shot 1] A green card marked '2' fills the frame.", ()),
    ],
    "mixed": [
        ("c_red_start_green_ref", "ref_1.png", "[Shot 1] A green card marked '2' fills the frame.", ("ref_2.png",)),
        ("d_beige_start_red_ref", "start.png", "[Shot 1] A red card marked '1' fills the frame.", ("ref_1.png",)),
    ],
}


def main() -> int:
    group = sys.argv[1] if len(sys.argv) > 1 else ""
    if group not in SETS:
        print(f"用法：python {Path(__file__).name} {{{'|'.join(SETS)}}}（会创建付费任务）")
        return 1
    print(f"Base URL: {qp.BASE}")
    qp.key()
    print("Key 已从本机配置加载（不回显）。")

    pre = qp.http("GET", "/v1/jobs?limit=1")
    if pre["status"] in (401, 403):
        print(f"预检失败：HTTP {pre['status']}，未创建任何任务。")
        return 2
    print(f"预检通过：HTTP {pre['status']}\n")

    summary = {}
    for tag, start_png, prompt, ref_pngs in SETS[group]:
        summary[tag] = variant(tag, start_png, prompt, ref_pngs).get("frames")

    print("\n=== 汇总 ===")
    for name, rows in summary.items():
        if not rows:
            print(f"  {name}: 无数据")
            continue
        first, last = rows[0], rows[-1]
        print(f"  {name}: 开头 rgb={first['rgb']} ({first['hue']}) → 结尾 rgb={last['rgb']} ({last['hue']})")
    print(f"\n结果在 {OUT}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
