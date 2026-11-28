//! 栖枢文生图请求（OpenAI Images 兼容形状）。
//!
//! 实测（2026-11-28，见 `tools/probe/image_probe.py`）：
//!
//! - 提交 `POST {BASE}/v1/images/generations`，请求体是**扁平的**：
//!   `{"model":"rsclaw-image-v3","prompt":"...","size":"1024x1024","quality":"low"}`
//! - 响应立刻返回 `{created, data:[{url}], id:"job_...", status:"processing"}`，
//!   图片还没生成完；轮询 `GET {BASE}/v1/jobs/{id}` 看进度，
//!   直接 GET `data[0].url` 在生成期间返回 **409**，完成后返回 PNG。
//! - `size` 任意「宽x高」都收（1024x1023 也收），不像原生形状那么严。
//! - `quality` 只收 `auto / low / medium / high / standard / hd`，
//!   其中 `standard` == `medium`、`hd` == `high`。
//! - 模型名写错会返回 **429**（不是 400）：`no_backend available for model ...`。
//!
//! 另有一条栖枢原生形状 `POST /v1/jobs` + `kind:"image"`，但它要求
//! `width`/`height` 必须是「产品尺寸」集合里的值（实测只有 1280x720、1920x1080、
//! 720x1280、2048x2048 能过，**1024x1024 反而不行**），所以这里用 OpenAI 形状。

use serde::{Deserialize, Serialize};

/// 栖枢目前只认这一个图片模型。
pub const IMAGE_MODEL: &str = "rsclaw-image-v3";

/// 服务端接受的画质档位。
pub const IMAGE_QUALITIES: [&str; 6] = ["auto", "low", "medium", "high", "standard", "hd"];

/// 默认尺寸。
pub const DEFAULT_IMAGE_SIZE: &str = "1024x1024";

/// 画幅 → 图片尺寸。栖枢只认像素，这里按常见比例取边长。
pub fn size_for_aspect_ratio(aspect_ratio: &str) -> &'static str {
    match aspect_ratio {
        "16:9" => "1280x720",
        "9:16" => "720x1280",
        "4:3" => "1024x768",
        "3:4" => "768x1024",
        "21:9" => "1536x656",
        "1:1" => "1024x1024",
        _ => DEFAULT_IMAGE_SIZE,
    }
}

/// 一次文生图请求。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageRequest {
    pub model: String,
    pub prompt: String,
    /// `宽x高`，像素。
    pub size: String,
    pub quality: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
}

impl Default for ImageRequest {
    fn default() -> Self {
        Self {
            model: IMAGE_MODEL.into(),
            prompt: String::new(),
            size: DEFAULT_IMAGE_SIZE.into(),
            quality: "medium".into(),
            seed: None,
        }
    }
}

impl ImageRequest {
    /// 校验服务端会拒的组合。栖枢图片侧错误请求不扣费，但提前拦下更省事。
    pub fn validate(&self) -> Result<(), super::request::ValidationError> {
        use super::request::ValidationError;
        if self.prompt.trim().is_empty() {
            return Err(ValidationError("提示词为空".into()));
        }
        if self.model != IMAGE_MODEL {
            return Err(ValidationError(format!(
                "栖枢目前只支持图片模型 {IMAGE_MODEL}，收到 {:?}",
                self.model
            )));
        }
        if !is_valid_size(&self.size) {
            return Err(ValidationError(format!(
                "尺寸要写成 宽x高（像素），收到 {:?}",
                self.size
            )));
        }
        if !IMAGE_QUALITIES.contains(&self.quality.as_str()) {
            return Err(ValidationError(format!(
                "画质必须是 {} 之一，收到 {:?}",
                IMAGE_QUALITIES.join(" / "),
                self.quality
            )));
        }
        Ok(())
    }

    /// 请求体是扁平的，不像视频那样包一层 `kind`。
    pub fn to_body(&self) -> serde_json::Value {
        let mut body = serde_json::json!({
            "model": self.model,
            "prompt": self.prompt,
            "size": self.size,
            "quality": self.quality,
        });
        if let Some(seed) = self.seed {
            body["seed"] = serde_json::json!(seed);
        }
        body
    }
}

/// `宽x高` 格式检查。
fn is_valid_size(size: &str) -> bool {
    let mut parts = size.split('x');
    let w = parts.next().and_then(|s| s.parse::<u32>().ok());
    let h = parts.next().and_then(|s| s.parse::<u32>().ok());
    match (w, h, parts.next()) {
        (Some(w), Some(h), None) => w >= 64 && w <= 4096 && h >= 64 && h <= 4096,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_measured_contract() {
        let r = ImageRequest { prompt: "a red card".into(), ..Default::default() };
        assert_eq!(r.model, "rsclaw-image-v3");
        assert_eq!(r.size, "1024x1024");
        assert_eq!(r.quality, "medium");
        assert!(r.validate().is_ok());
    }

    #[test]
    fn body_is_flat_and_uses_measured_field_names() {
        let r = ImageRequest {
            prompt: "hi".into(),
            size: "1280x720".into(),
            quality: "low".into(),
            seed: Some(7),
            ..Default::default()
        };
        let b = r.to_body();
        // 不是视频那种 {"kind": {...}} 包裹
        assert!(b.get("kind").is_none());
        assert_eq!(b["model"], "rsclaw-image-v3");
        assert_eq!(b["size"], "1280x720");
        assert_eq!(b["quality"], "low");
        assert_eq!(b["prompt"], "hi");
        assert_eq!(b["seed"], 7);
    }

    #[test]
    fn bad_quality_and_size_rejected_locally() {
        let r = ImageRequest { prompt: "x".into(), quality: "ultra".into(), ..Default::default() };
        assert!(r.validate().unwrap_err().to_string().contains("画质"));

        let r = ImageRequest { prompt: "x".into(), size: "abc".into(), ..Default::default() };
        assert!(r.validate().unwrap_err().to_string().contains("尺寸"));

        let r = ImageRequest { prompt: "x".into(), size: "1024".into(), ..Default::default() };
        assert!(r.validate().is_err());
    }

    #[test]
    fn empty_prompt_rejected() {
        assert!(ImageRequest::default().validate().is_err());
    }

    #[test]
    fn aspect_ratio_maps_to_pixel_sizes() {
        assert_eq!(size_for_aspect_ratio("16:9"), "1280x720");
        assert_eq!(size_for_aspect_ratio("9:16"), "720x1280");
        assert_eq!(size_for_aspect_ratio("1:1"), "1024x1024");
        // 兜底
        assert_eq!(size_for_aspect_ratio("???"), DEFAULT_IMAGE_SIZE);
    }
}
