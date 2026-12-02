//! 漫剧业务规则。
//!
//! 这一层不碰数据库也不碰网络，只做「业务语义 → 云端请求」的转换，
//! 所以能脱离 Tauri 单独测。

pub mod asset;
pub mod h3;
pub mod image;
pub mod keyframe;
pub mod merge;
pub mod prompt;
pub mod script;

pub use merge::{merge, probe, ClipInfo, MergeError};
pub use prompt::{
    build_reference_block, compose_prompt, normalize_picture_markers, number_references,
    prepare_video, PrepareError, PreparedReference, PreparedVideo, RefInput,
};

use qishu_client::{Frames, ImageAsset, ImageRequest, Reference, VideoRequest};

/// 把分镜提示词转成栖枢文生图请求。
///
/// - `size` 按项目画幅换算成像素（栖枢只认「宽x高」）
/// - `quality`：`low` 更快，`medium` 默认，`high` 更精细但更慢更贵
///
/// 文生图模型是中文友好的，所以这里直接用中文提示词；
/// 英文执行稿是给视频模型用的。
pub fn to_qishu_image_request(
    prompt: &str,
    aspect_ratio: &str,
    quality: &str,
) -> ImageRequest {
    ImageRequest {
        prompt: prompt.trim().to_string(),
        size: qishu_client::image_request::size_for_aspect_ratio(aspect_ratio).to_string(),
        quality: quality.to_string(),
        ..Default::default()
    }
}

/// 把拼装好的分镜素材转成栖枢请求。
///
/// - `resolution`：`480p` / `720p` / `1080p` / `2k`
/// - `aspect_ratio`：`16:9` / `9:16` / …（必须与项目画幅一致）
/// - `generate_audio`：栖枢默认会带音轨；不另做配音，台词靠它说出来
pub fn to_qishu_request(
    prepared: &PreparedVideo,
    resolution: &str,
    aspect_ratio: &str,
    duration_secs: u32,
    generate_audio: bool,
) -> VideoRequest {
    let references: Vec<Reference> = prepared
        .references
        .iter()
        .filter_map(|r| {
            r.role
                .qishu_reference_role()
                .map(|role| Reference::new(ImageAsset::from_data_uri(&r.data_uri), role))
        })
        .collect();

    let frames = prepared.start_frame.as_ref().map(|uri| Frames {
        start: Some(ImageAsset::from_data_uri(uri)),
        end: None,
    });

    VideoRequest {
        prompt: prepared.prompt.clone(),
        resolution: resolution.to_string(),
        aspect_ratio: aspect_ratio.to_string(),
        duration_secs,
        generate_audio,
        // 第一版固定关掉优化器：保证英文执行稿逐字提交。
        prompt_optimizer: false,
        references,
        frames,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use schema::models::ReferenceRole;

    #[test]
    fn 转成栖枢请求时顺序保持不变() {
        let refs = vec![
            RefInput::new(ReferenceRole::Subject, "甲", "data:image/png;base64,A"),
            RefInput::new(ReferenceRole::Scene, "乙", "data:image/png;base64,B"),
            RefInput::new(ReferenceRole::StartFrame, "首帧", "data:image/png;base64,S"),
        ];
        let prepared = prepare_video("正文", &refs).unwrap();
        let req = to_qishu_request(&prepared, "720p", "9:16", 5, false);

        assert_eq!(req.references.len(), 2);
        assert_eq!(req.references[0].role, "subject");
        assert_eq!(req.references[0].asset.data_uri, "data:image/png;base64,A");
        assert_eq!(req.references[1].role, "scene");
        // 首帧走 frames.start，不占 references
        assert_eq!(
            req.frames.as_ref().unwrap().start.as_ref().unwrap().data_uri,
            "data:image/png;base64,S"
        );
        assert_eq!(req.resolution, "720p");
        assert_eq!(req.aspect_ratio, "9:16");
        assert_eq!(req.duration_secs, 5);
        assert!(!req.prompt_optimizer);
        assert!(!req.generate_audio);
        assert!(req.validate().is_ok());
    }

    #[test]
    fn 生图请求按画幅换算尺寸() {
        let req = to_qishu_image_request("  一个红卡  ", "9:16", "low");
        assert_eq!(req.prompt, "一个红卡");
        assert_eq!(req.size, "720x1280");
        assert_eq!(req.quality, "low");
        assert_eq!(req.model, "rsclaw-image-v3");
        assert!(req.validate().is_ok());

        let req = to_qishu_image_request("x", "16:9", "high");
        assert_eq!(req.size, "1280x720");
    }
}
