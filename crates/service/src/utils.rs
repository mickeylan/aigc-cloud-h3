//! 小工具：时间戳、文件转 data URI。

use std::path::Path;

/// 当前时间（UTC ISO8601）。
pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// 按扩展名猜 MIME。
pub fn guess_mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("bmp") => "image/bmp",
        _ => "image/png",
    }
}

/// 读本地图片并编码成 `data:` URI。
///
/// 栖枢接受 `data_uri`，服务端会自己转存成公网地址。
pub fn file_to_data_uri(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("读不到文件 {}：{e}", path.display()))?;
    use base64::Engine;
    let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(format!("data:{};base64,{encoded}", guess_mime(path)))
}

/// 新 uuid。
pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mime_by_extension() {
        assert_eq!(guess_mime(Path::new("a.PNG")), "image/png");
        assert_eq!(guess_mime(Path::new("a.jpeg")), "image/jpeg");
        assert_eq!(guess_mime(Path::new("a")), "image/png");
    }

    #[test]
    fn local_image_to_data_uri() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.png");
        std::fs::write(&p, b"hello").unwrap();
        let uri = file_to_data_uri(&p).unwrap();
        assert!(uri.starts_with("data:image/png;base64,"));
        assert!(uri.ends_with("aGVsbG8="));
    }
}
