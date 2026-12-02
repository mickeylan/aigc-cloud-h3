//! 本地图片嗅探：按文件内容判断类型，并读出宽高。
//!
//! 上传入口只收 PNG / JPEG / WebP。这里不引入图像解码依赖——只读文件头，
//! 够用来决定落盘扩展名和 `scene_images.width/height`。
//!
//! **扩展名必须由内容决定**：`manju_service::utils::guess_mime` 是按扩展名出 MIME 的，
//! 把 WebP 字节存成 `.png`，将来提交给栖枢的 `data_uri` 就会标错类型。

/// 嗅探结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SniffedImage {
    /// `image/png` / `image/jpeg` / `image/webp`。
    pub mime: &'static str,
    /// 落盘扩展名，不带点。
    pub ext: &'static str,
    pub width: i64,
    pub height: i64,
}

const UNSUPPORTED: &str = "不是支持的图片格式（只收 PNG / JPEG / WebP）";

/// 按文件内容识别格式与尺寸。认不出就报错，不猜。
pub fn sniff(bytes: &[u8]) -> Result<SniffedImage, String> {
    if bytes.len() >= 8 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return png(bytes);
    }
    if bytes.len() >= 3 && bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return jpeg(bytes);
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return webp(bytes);
    }
    Err(UNSUPPORTED.to_string())
}

/// PNG：IHDR 就是第一个 chunk，宽高在第 16–24 字节（大端 u32）。
fn png(bytes: &[u8]) -> Result<SniffedImage, String> {
    if bytes.len() < 24 || &bytes[12..16] != b"IHDR" {
        return Err("PNG 文件头不完整".to_string());
    }
    let width = be32(&bytes[16..20]) as i64;
    let height = be32(&bytes[20..24]) as i64;
    if width <= 0 || height <= 0 {
        return Err("PNG 宽高不合法".to_string());
    }
    Ok(SniffedImage { mime: "image/png", ext: "png", width, height })
}

/// JPEG：从 SOI 往后走段，找 SOFn（C0–C3 / C5–C7 / C9–CB / CD–CF）。
///
/// SOF 段载荷：精度 1 字节，高 2 字节，宽 2 字节。
/// 走到 SOS（FFDA）或 EOI（FFD9）还没见到 SOF 就认定文件不完整。
fn jpeg(bytes: &[u8]) -> Result<SniffedImage, String> {
    let mut i = 2;
    while i + 4 <= bytes.len() {
        if bytes[i] != 0xFF {
            return Err("JPEG 段结构不合法".to_string());
        }
        let marker = bytes[i + 1];
        // 无长度字段的标记：SOI / TEM / RSTn
        if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            i += 2;
            continue;
        }
        // EOI / SOS：图像数据开始，SOF 不可能再出现了
        if marker == 0xD9 || marker == 0xDA {
            break;
        }
        let len = be16(&bytes[i + 2..i + 4]) as usize;
        if len < 2 {
            return Err("JPEG 段长度不合法".to_string());
        }
        if is_sof(marker) {
            if i + 9 > bytes.len() {
                return Err("JPEG 文件头不完整".to_string());
            }
            let height = be16(&bytes[i + 5..i + 7]) as i64;
            let width = be16(&bytes[i + 7..i + 9]) as i64;
            if width <= 0 || height <= 0 {
                return Err("JPEG 宽高不合法".to_string());
            }
            return Ok(SniffedImage { mime: "image/jpeg", ext: "jpg", width, height });
        }
        i += 2 + len;
    }
    Err("JPEG 里找不到 SOF 段（文件可能不完整）".to_string())
}

fn is_sof(marker: u8) -> bool {
    matches!(
        marker,
        0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
    )
}

/// WebP：RIFF 容器里认 VP8（有损）/ VP8L（无损）/ VP8X（扩展）三种 chunk。
fn webp(bytes: &[u8]) -> Result<SniffedImage, String> {
    if bytes.len() < 16 {
        return Err("WebP 文件头不完整".to_string());
    }
    let chunk = &bytes[12..16];
    let (width, height) = match chunk {
        b"VP8 " => {
            // 帧头：3 字节 frame tag，然后固定起始码 9D 01 2A
            if bytes.len() < 30 || bytes[23..26] != [0x9D, 0x01, 0x2A] {
                return Err("WebP（VP8）文件头不完整".to_string());
            }
            (
                (u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3FFF) as i64,
                (u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3FFF) as i64,
            )
        }
        b"VP8L" => {
            if bytes.len() < 25 || bytes[20] != 0x2F {
                return Err("WebP（VP8L）文件头不完整".to_string());
            }
            let packed = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
            (
                (packed & 0x3FFF) as i64 + 1,
                ((packed >> 14) & 0x3FFF) as i64 + 1,
            )
        }
        b"VP8X" => {
            // 10 字节载荷：1 标志 + 3 保留 + 3 宽-1 + 3 高-1（小端 24 位）
            if bytes.len() < 30 {
                return Err("WebP（VP8X）文件头不完整".to_string());
            }
            let w = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], 0]);
            let h = u32::from_le_bytes([bytes[27], bytes[28], bytes[29], 0]);
            (w as i64 + 1, h as i64 + 1)
        }
        _ => return Err(UNSUPPORTED.to_string()),
    };
    if width <= 0 || height <= 0 {
        return Err("WebP 宽高不合法".to_string());
    }
    Ok(SniffedImage { mime: "image/webp", ext: "webp", width, height })
}

fn be16(b: &[u8]) -> u16 {
    u16::from_be_bytes([b[0], b[1]])
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_bytes(w: u32, h: u32) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n".to_vec();
        b.extend_from_slice(&13u32.to_be_bytes());
        b.extend_from_slice(b"IHDR");
        b.extend_from_slice(&w.to_be_bytes());
        b.extend_from_slice(&h.to_be_bytes());
        b.extend_from_slice(&[8, 6, 0, 0, 0]);
        b
    }

    /// SOI → APP0 → SOF0
    fn jpeg_bytes(w: u16, h: u16) -> Vec<u8> {
        let mut b = vec![0xFF, 0xD8, 0xFF, 0xE0];
        b.extend_from_slice(&16u16.to_be_bytes());
        b.extend_from_slice(&[0u8; 14]);
        b.extend_from_slice(&[0xFF, 0xC0]);
        b.extend_from_slice(&17u16.to_be_bytes());
        b.push(8);
        b.extend_from_slice(&h.to_be_bytes());
        b.extend_from_slice(&w.to_be_bytes());
        b.extend_from_slice(&[3, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        b
    }

    fn webp_lossless(w: u32, h: u32) -> Vec<u8> {
        let mut b = b"RIFF".to_vec();
        b.extend_from_slice(&17u32.to_le_bytes());
        b.extend_from_slice(b"WEBP");
        b.extend_from_slice(b"VP8L");
        b.extend_from_slice(&5u32.to_le_bytes());
        b.push(0x2F);
        let packed = (w - 1) | ((h - 1) << 14);
        b.extend_from_slice(&packed.to_le_bytes());
        b
    }

    fn webp_extended(w: u32, h: u32) -> Vec<u8> {
        let mut b = b"RIFF".to_vec();
        b.extend_from_slice(&22u32.to_le_bytes());
        b.extend_from_slice(b"WEBP");
        b.extend_from_slice(b"VP8X");
        b.extend_from_slice(&10u32.to_le_bytes());
        b.extend_from_slice(&[0, 0, 0, 0]);
        b.extend_from_slice(&(w - 1).to_le_bytes()[..3]);
        b.extend_from_slice(&(h - 1).to_le_bytes()[..3]);
        b
    }

    fn webp_lossy(w: u16, h: u16) -> Vec<u8> {
        let mut b = b"RIFF".to_vec();
        b.extend_from_slice(&30u32.to_le_bytes());
        b.extend_from_slice(b"WEBP");
        b.extend_from_slice(b"VP8 ");
        b.extend_from_slice(&10u32.to_le_bytes());
        b.extend_from_slice(&[0, 0, 0]); // frame tag
        b.extend_from_slice(&[0x9D, 0x01, 0x2A]);
        b.extend_from_slice(&(w | 0x4000).to_le_bytes()); // 高位是缩放标志，要掩掉
        b.extend_from_slice(&h.to_le_bytes());
        b
    }

    #[test]
    fn 认_png_并读宽高() {
        let s = sniff(&png_bytes(1920, 1080)).unwrap();
        assert_eq!(s.mime, "image/png");
        assert_eq!(s.ext, "png");
        assert_eq!((s.width, s.height), (1920, 1080));
    }

    #[test]
    fn 认_jpeg_并读宽高() {
        let s = sniff(&jpeg_bytes(1280, 720)).unwrap();
        assert_eq!(s.mime, "image/jpeg");
        assert_eq!(s.ext, "jpg");
        assert_eq!((s.width, s.height), (1280, 720));
    }

    #[test]
    fn 认三种_webp_变体() {
        let s = sniff(&webp_lossless(640, 360)).unwrap();
        assert_eq!((s.mime, s.ext), ("image/webp", "webp"));
        assert_eq!((s.width, s.height), (640, 360));

        let s = sniff(&webp_extended(1080, 1920)).unwrap();
        assert_eq!((s.width, s.height), (1080, 1920));

        let s = sniff(&webp_lossy(320, 240)).unwrap();
        assert_eq!((s.width, s.height), (320, 240));
    }

    #[test]
    fn 非图片和截断文件都拒绝() {
        assert!(sniff(b"hello world").is_err());
        assert!(sniff(b"GIF89a....").is_err());
        // 只有 PNG 签名，没有 IHDR
        assert!(sniff(b"\x89PNG\r\n\x1a\n\x00\x00").is_err());
        // JPEG 只有 SOI
        assert!(sniff(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00]).is_err());
    }

    #[test]
    fn 扩展名跟内容走而不是跟文件名走() {
        // 用户把 JPEG 改名成 .png 是合法的：这里按内容认出 jpeg
        let s = sniff(&jpeg_bytes(4, 4)).unwrap();
        assert_eq!(s.ext, "jpg");
    }
}