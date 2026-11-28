//! 成片合成：用 ffmpeg 把各分镜的成片按顺序拼起来。
//!
//! 旧仓库的合成链路（`merge_audio.go` / `merge_execution.go`）是服务端跑 ffmpeg；
//! 桌面端自己跑 ffmpeg 更直接：素材都在本地，合成也可以在本地做。
//!
//! 为了兼容「有的分镜有音轨、有的没有」，统一重编码并给缺音轨的片段补静音。

use std::path::{Path, PathBuf};
use std::process::Command;

/// 合成失败。
#[derive(Debug, thiserror::Error)]
pub enum MergeError {
    #[error("调用 {program} 失败：{stderr}")]
    Process { program: &'static str, stderr: String },
    #[error("解析 ffprobe 输出失败：{0}")]
    Probe(String),
    #[error("没有可合并的片段")]
    NoClips,
    #[error("文件操作失败：{0}")]
    Io(#[from] std::io::Error),
}

/// 一段视频的信息。
#[derive(Clone, Debug, PartialEq)]
pub struct ClipInfo {
    pub path: PathBuf,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub has_audio: bool,
}

/// 探测一个视频文件。
pub fn probe(path: &Path) -> Result<ClipInfo, MergeError> {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .arg(path)
        .output()
        .map_err(|_| MergeError::Process { program: "ffprobe", stderr: "找不到 ffprobe，请确认已安装 ffmpeg 并在 PATH 中".into() })?;
    if !out.status.success() {
        return Err(MergeError::Process {
            program: "ffprobe",
            stderr: String::from_utf8_lossy(&out.stderr).to_string(),
        });
    }
    let value: serde_json::Value = serde_json::from_slice(&out.stdout)
        .map_err(|e| MergeError::Probe(format!("{e}：{}", String::from_utf8_lossy(&out.stdout))))?;

    let streams = value["streams"].as_array().cloned().unwrap_or_default();
    let video = streams
        .iter()
        .find(|s| s["codec_type"].as_str() == Some("video"))
        .ok_or_else(|| MergeError::Probe("没有视频流".into()))?;
    let has_audio = streams.iter().any(|s| s["codec_type"].as_str() == Some("audio"));

    let duration = value["format"]["duration"]
        .as_str()
        .and_then(|d| d.parse::<f64>().ok())
        .or_else(|| {
            video["duration"]
                .as_str()
                .and_then(|d| d.parse::<f64>().ok())
        })
        .unwrap_or(0.0);

    Ok(ClipInfo {
        path: path.to_path_buf(),
        duration,
        width: video["width"].as_u64().unwrap_or(0) as u32,
        height: video["height"].as_u64().unwrap_or(0) as u32,
        has_audio,
    })
}

/// 按顺序合并若干片段，输出到 `output`。
///
/// 统一分辨率到第一段的尺寸，缺音轨的片段补静音，重新编码（libx264 + aac）。
pub fn merge(clips: &[ClipInfo], output: &Path) -> Result<ClipInfo, MergeError> {
    if clips.is_empty() {
        return Err(MergeError::NoClips);
    }
    let width = clips[0].width.max(2);
    let height = clips[0].height.max(2);

    let mut args: Vec<String> = vec!["-y".into(), "-hide_banner".into(), "-loglevel".into(), "error".into()];
    for c in clips {
        args.push("-i".into());
        args.push(c.path.to_string_lossy().to_string());
    }

    let mut filters: Vec<String> = Vec::new();
    let mut concat_parts: Vec<String> = Vec::new();
    for (i, c) in clips.iter().enumerate() {
        filters.push(format!(
            "[{i}:v]scale={width}:{height}:force_original_aspect_ratio=decrease,\
             pad={width}:{height}:(ow-iw)/2:(oh-ih)/2,setsar=1,fps=24[v{i}]"
        ));
        if c.has_audio {
            filters.push(format!("[{i}:a]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo[a{i}]"));
        } else {
            filters.push(format!(
                "anullsrc=channel_layout=stereo:sample_rate=48000,atrim=duration={:.3}[a{i}]",
                c.duration.max(0.1)
            ));
        }
        concat_parts.push(format!("[v{i}][a{i}]"));
    }
    filters.push(format!(
        "{parts}concat=n={n}:v=1:a=1[outv][outa]",
        parts = concat_parts.join(""),
        n = clips.len()
    ));
    args.push("-filter_complex".into());
    args.push(filters.join(";"));
    args.push("-map".into());
    args.push("[outv]".into());
    args.push("-map".into());
    args.push("[outa]".into());
    args.push("-c:v".into());
    args.push("libx264".into());
    args.push("-preset".into());
    args.push("veryfast".into());
    args.push("-pix_fmt".into());
    args.push("yuv420p".into());
    args.push("-c:a".into());
    args.push("aac".into());
    args.push(output.to_string_lossy().to_string());

    let out = Command::new("ffmpeg")
        .args(&args)
        .output()
        .map_err(|_| MergeError::Process { program: "ffmpeg", stderr: "找不到 ffmpeg，请确认已安装并在 PATH 中".into() })?;
    if !out.status.success() {
        return Err(MergeError::Process {
            program: "ffmpeg",
            stderr: String::from_utf8_lossy(&out.stderr).to_string(),
        });
    }
    probe(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn make_clip(path: &Path, seconds: u32, with_audio: bool) {
        let mut args = vec![
            "-y".to_string(),
            "-hide_banner".to_string(),
            "-loglevel".to_string(),
            "error".to_string(),
            "-f".to_string(),
            "lavfi".to_string(),
            "-i".to_string(),
            format!("testsrc=size=320x240:rate=24:duration={seconds}"),
        ];
        if with_audio {
            args.push("-f".into());
            args.push("lavfi".into());
            args.push("-i".into());
            args.push(format!("sine=frequency=440:duration={seconds}"));
        }
        args.push("-c:v".into());
        args.push("libx264".into());
        args.push("-pix_fmt".into());
        args.push("yuv420p".into());
        if with_audio {
            args.push("-c:a".into());
            args.push("aac".into());
        }
        args.push(path.to_string_lossy().to_string());
        let out = Command::new("ffmpeg").args(&args).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }

    #[test]
    fn probe_reads_duration_and_audio_flag() {
        let dir = tempfile::tempdir().unwrap();
        let clip = dir.path().join("a.mp4");
        make_clip(&clip, 1, true);
        let info = probe(&clip).unwrap();
        assert!(info.has_audio);
        assert!((info.duration - 1.0).abs() < 0.3, "duration={}", info.duration);
        assert_eq!(info.width, 320);
    }

    #[test]
    fn merge_concatenates_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.mp4");
        let b = dir.path().join("b.mp4");
        make_clip(&a, 1, true);
        make_clip(&b, 2, false); // 第二段没有音轨

        let info_a = probe(&a).unwrap();
        let info_b = probe(&b).unwrap();
        let out_path = dir.path().join("merged.mp4");
        let merged = merge(&[info_a, info_b], &out_path).unwrap();
        assert!(merged.has_audio, "合成后应该有音轨");
        assert!(
            (merged.duration - 3.0).abs() < 0.5,
            "合成时长应该接近 3 秒，实际 {}",
            merged.duration
        );
    }

    #[test]
    fn empty_clip_list_is_rejected() {
        assert!(matches!(merge(&[], Path::new("x.mp4")), Err(MergeError::NoClips)));
    }
}
