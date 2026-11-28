//! 栖枢请求组装与本地校验。
//!
//! 为什么要本地校验：栖枢**提交阶段不拦大部分字段**（实测 `duration_secs: 3`
//! 被接受并真的建了任务），错误要到生成阶段才报，用户白等几分钟。
//! 所以这里把服务端会拒的组合全部在本地拦下，错误信息也写成人话。

use serde::{Deserialize, Serialize};

/// 栖枢目前只认这一个视频模型。
pub const DEFAULT_MODEL: &str = "rsclaw-video-v3";

/// 支持的分辨率档位（大小写敏感）。
pub const RESOLUTIONS: [&str; 4] = ["480p", "720p", "1080p", "2k"];

/// 支持的画幅。
pub const ASPECT_RATIOS: [&str; 6] = ["16:9", "9:16", "4:3", "3:4", "21:9", "1:1"];

/// 时长下界（含）。
pub const MIN_DURATION_SECS: u32 = 4;
/// 时长上界（含）。
pub const MAX_DURATION_SECS: u32 = 15;

/// 2K 分辨率只收这几个时长（其他档位是 4–15 连续整数）。
pub const DURATIONS_FOR_2K: [u32; 3] = [5, 10, 15];

/// 一张图片素材。目前只支持把本地图片编码成 `data_uri` 提交。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageAsset {
    /// 固定为 `data_uri`。
    #[serde(rename = "type")]
    pub asset_type: String,
    /// `data:image/png;base64,...` 完整串。
    pub data_uri: String,
}

impl ImageAsset {
    pub fn from_data_uri(data_uri: impl Into<String>) -> Self {
        Self { asset_type: "data_uri".into(), data_uri: data_uri.into() }
    }
}

/// 参考图。顺序即 `<Picture N>` 的顺序。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reference {
    /// 固定为 `image`。
    #[serde(rename = "type")]
    pub reference_type: String,
    pub asset: ImageAsset,
    /// `subject` / `scene` / `style`。
    pub role: String,
}

impl Reference {
    pub fn new(asset: ImageAsset, role: impl Into<String>) -> Self {
        Self { reference_type: "image".into(), asset, role: role.into() }
    }
}

/// 首帧 / 尾帧。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Frames {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<ImageAsset>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<ImageAsset>,
}

/// 一次视频生成请求。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VideoRequest {
    pub kind: String,
    pub prompt: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub negative_prompt: Option<String>,
    pub model: String,
    pub resolution: String,
    pub aspect_ratio: String,
    pub duration_secs: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    pub generate_audio: bool,
    /// 第一版固定 false：保证英文执行稿逐字提交。
    pub prompt_optimizer: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frames: Option<Frames>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<Reference>,
}

impl Default for VideoRequest {
    fn default() -> Self {
        Self {
            kind: "video".into(),
            prompt: String::new(),
            negative_prompt: None,
            model: DEFAULT_MODEL.into(),
            resolution: "720p".into(),
            aspect_ratio: "16:9".into(),
            duration_secs: 5,
            seed: None,
            generate_audio: false,
            prompt_optimizer: false,
            frames: None,
            references: Vec::new(),
        }
    }
}

/// 本地校验失败。消息直接给用户看。
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ValidationError(pub String);

impl ValidationError {
    fn new(msg: impl Into<String>) -> Self {
        Self(msg.into())
    }
}

impl VideoRequest {
    /// 校验本地能拦下的错误。服务端会拒的组合，这里先拒。
    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.prompt.trim().is_empty() && self.references.is_empty() {
            return Err(ValidationError::new("提示词为空，也没有参考图"));
        }
        if self.kind != "video" {
            return Err(ValidationError::new(format!(
                "kind 只支持 video，收到 {:?}",
                self.kind
            )));
        }
        if self.model != DEFAULT_MODEL {
            return Err(ValidationError::new(format!(
                "栖枢目前只支持模型 {DEFAULT_MODEL}，收到 {:?}",
                self.model
            )));
        }
        if !RESOLUTIONS.contains(&self.resolution.as_str()) {
            return Err(ValidationError::new(format!(
                "分辨率必须是 {} 之一（大小写敏感），收到 {:?}",
                RESOLUTIONS.join(" / "),
                self.resolution
            )));
        }
        if !ASPECT_RATIOS.contains(&self.aspect_ratio.as_str()) {
            return Err(ValidationError::new(format!(
                "画幅必须是 {} 之一，收到 {:?}",
                ASPECT_RATIOS.join(" / "),
                self.aspect_ratio
            )));
        }
        if !(MIN_DURATION_SECS..=MAX_DURATION_SECS).contains(&self.duration_secs) {
            return Err(ValidationError::new(format!(
                "时长必须是 {MIN_DURATION_SECS}–{MAX_DURATION_SECS} 秒之间的整数，收到 {}",
                self.duration_secs
            )));
        }
        // 2K 只收 5 / 10 / 15（官方接口说明 + 兼容接口的 duration 约束一致）
        if self.resolution == "2k" && !DURATIONS_FOR_2K.contains(&self.duration_secs) {
            return Err(ValidationError::new(format!(
                "2K 分辨率的时长只能是 {} 秒之一，收到 {}",
                DURATIONS_FOR_2K
                    .iter()
                    .map(|d| d.to_string())
                    .collect::<Vec<_>>()
                    .join(" / "),
                self.duration_secs
            )));
        }
        for (idx, r) in self.references.iter().enumerate() {
            if !["subject", "scene", "style"].contains(&r.role.as_str()) {
                return Err(ValidationError::new(format!(
                    "第 {} 张参考图的 role 只能是 subject / scene / style，收到 {:?}",
                    idx + 1,
                    r.role
                )));
            }
            if r.asset.asset_type != "data_uri" {
                return Err(ValidationError::new(format!(
                    "第 {} 张参考图的素材类型只支持 data_uri，收到 {:?}",
                    idx + 1,
                    r.asset.asset_type
                )));
            }
        }
        Ok(())
    }

    /// 组装成提交请求体：`{"kind": {...}}`。
    pub fn to_body(&self) -> serde_json::Value {
        serde_json::json!({ "kind": self })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok_request() -> VideoRequest {
        VideoRequest { prompt: "a red card".into(), ..Default::default() }
    }

    #[test]
    fn defaults_match_measured_contract() {
        let r = ok_request();
        assert_eq!(r.model, "rsclaw-video-v3");
        assert_eq!(r.resolution, "720p");
        assert_eq!(r.aspect_ratio, "16:9");
        assert_eq!(r.duration_secs, 5);
        assert!(!r.generate_audio);
        assert!(!r.prompt_optimizer, "第一版必须关掉优化器，保证逐字提交");
        assert!(r.validate().is_ok());
    }

    #[test]
    fn out_of_range_duration_rejected_locally() {
        for bad in [0, 3, 16, 30] {
            let r = VideoRequest { duration_secs: bad, ..ok_request() };
            let err = r.validate().unwrap_err().to_string();
            assert!(err.contains("时长"), "bad={bad} err={err}");
        }
    }

    #[test]
    fn resolution_is_case_sensitive() {
        let r = VideoRequest { resolution: "480P".into(), ..ok_request() };
        assert!(r.validate().is_err());
        let r = VideoRequest { resolution: "480p".into(), ..ok_request() };
        assert!(r.validate().is_ok());
    }

    #[test]
    fn aspect_ratio_and_model_must_be_valid() {
        let r = VideoRequest { aspect_ratio: "2.39:1".into(), ..ok_request() };
        assert!(r.validate().is_err());
        let r = VideoRequest { model: "MiniMax-Hailuo-H3".into(), ..ok_request() };
        assert!(r.validate().is_err());
    }

    #[test]
    fn reference_order_is_picture_order() {
        let r = VideoRequest {
            references: vec![
                Reference::new(ImageAsset::from_data_uri("data:image/png;base64,AAA"), "subject"),
                Reference::new(ImageAsset::from_data_uri("data:image/png;base64,BBB"), "scene"),
            ],
            ..ok_request()
        };
        let body = r.to_body();
        let refs = body["kind"]["references"].as_array().unwrap();
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0]["asset"]["data_uri"], "data:image/png;base64,AAA");
        assert_eq!(refs[1]["role"], "scene");
    }

    #[test]
    fn request_body_field_names_match_server() {
        let r = VideoRequest {
            frames: Some(Frames {
                start: Some(ImageAsset::from_data_uri("data:image/png;base64,CCC")),
                end: None,
            }),
            ..ok_request()
        };
        let body = r.to_body();
        assert_eq!(body["kind"]["kind"], "video");
        // 字段名必须是 data_uri，写成 url 服务端会 400。
        assert_eq!(body["kind"]["frames"]["start"]["type"], "data_uri");
        assert_eq!(body["kind"]["frames"]["start"]["data_uri"], "data:image/png;base64,CCC");
        assert!(body["kind"]["prompt_optimizer"].as_bool().unwrap() == false);
    }

    #[test]
    fn empty_prompt_without_references_rejected() {
        let r = VideoRequest::default();
        assert!(r.validate().is_err());
    }

    #[test]
    fn invalid_reference_role_rejected() {
        let r = VideoRequest {
            references: vec![Reference::new(
                ImageAsset::from_data_uri("data:image/png;base64,AAA"),
                "start_frame",
            )],
            ..ok_request()
        };
        assert!(r.validate().is_err());
    }

    #[test]
    fn two_k_only_accepts_5_10_15_seconds() {
        for ok in [5u32, 10, 15] {
            let r = VideoRequest {
                resolution: "2k".into(),
                duration_secs: ok,
                ..ok_request()
            };
            assert!(r.validate().is_ok(), "2k {ok}s 应该能过");
        }
        for bad in [4u32, 6, 7, 8, 9, 11, 12, 13, 14] {
            let r = VideoRequest {
                resolution: "2k".into(),
                duration_secs: bad,
                ..ok_request()
            };
            let err = r.validate().unwrap_err().to_string();
            assert!(err.contains("2K"), "bad={bad} err={err}");
        }
        // 其他分辨率不受这条限制
        let r = VideoRequest {
            resolution: "1080p".into(),
            duration_secs: 7,
            ..ok_request()
        };
        assert!(r.validate().is_ok());
    }
}
