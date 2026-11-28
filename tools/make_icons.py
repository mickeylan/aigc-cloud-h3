"""生成应用图标（不依赖 Pillow）：32x32 PNG + 32x32 ICO。

用深蓝底 + 白色「漫」字的简化图形（纯色块拼的），保证 tauri-build 能生成 Windows 资源文件。
"""
import os
import struct
import zlib

OUT_DIR = os.path.join(os.path.dirname(__file__), '..', 'crates', 'desktop', 'app', 'icons')
OUT_DIR = os.path.abspath(OUT_DIR)
os.makedirs(OUT_DIR, exist_ok=True)

SIZE = 32
BG = (18, 24, 38, 255)      # 深蓝
FG = (233, 236, 245, 255)   # 浅白
ACCENT = (86, 148, 255, 255)


def pixel(x, y):
    """画一个简单的「取景框」图形：外框 + 中间一条竖线。"""
    border = 2
    in_frame = border <= x < SIZE - border and border <= y < SIZE - border
    if not in_frame:
        return BG
    # 外框内再画一条竖线和一条横线，形成取景器的样子
    if x in (8, 9) and border <= y < SIZE - border:
        return ACCENT
    if y in (8, 9) and border <= x < SIZE - border:
        return ACCENT
    if border <= x < SIZE - border and border <= y < SIZE - border:
        # 只在边框上用前景色
        if x in (border, border + 1, SIZE - border - 1, SIZE - border - 2) or \
           y in (border, border + 1, SIZE - border - 1, SIZE - border - 2):
            return FG
    return BG


def png_bytes():
    raw = b''
    for y in range(SIZE):
        raw += b'\x00'
        for x in range(SIZE):
            raw += bytes(pixel(x, y))

    def chunk(tag, data):
        c = tag + data
        return struct.pack('>I', len(data)) + c + struct.pack('>I', zlib.crc32(c) & 0xffffffff)

    ihdr = struct.pack('>IIBBBBB', SIZE, SIZE, 8, 6, 0, 0, 0)
    return (b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', ihdr) +
            chunk(b'IDAT', zlib.compress(raw, 9)) + chunk(b'IEND', b''))


def ico_bytes():
    # 32 位 BMP（含 AND 掩码）
    header = struct.pack('<IiiHHIIiiII', 40, SIZE, SIZE * 2, 1, 32, 0, SIZE * SIZE * 4, 0, 0, 0, 0)
    pixels = b''
    for y in range(SIZE - 1, -1, -1):  # BMP 自下而上
        for x in range(SIZE):
            r, g, b, a = pixel(x, y)
            pixels += bytes((b, g, r, a))
    and_mask = b'\x00' * (SIZE * 4)  # 每行 32 位 = 4 字节，共 32 行
    image = header + pixels + and_mask

    icondir = struct.pack('<HHH', 0, 1, 1)
    entry = struct.pack('<BBBBHHII', SIZE, SIZE, 0, 0, 1, 32, len(image), 22)
    return icondir + entry + image


with open(os.path.join(OUT_DIR, 'icon.png'), 'wb') as f:
    f.write(png_bytes())
with open(os.path.join(OUT_DIR, 'icon.ico'), 'wb') as f:
    f.write(ico_bytes())
with open(os.path.join(OUT_DIR, '32x32.png'), 'wb') as f:
    f.write(png_bytes())
with open(os.path.join(OUT_DIR, '128x128.png'), 'wb') as f:
    f.write(png_bytes())

print('icons written to', OUT_DIR)
