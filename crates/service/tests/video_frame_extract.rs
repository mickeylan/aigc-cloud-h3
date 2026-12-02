use std::{path::Path, sync::Arc};
use manju_service::{drama, state::{AppState, Settings}, utils};
use schema::Db;

fn make_video(path: &Path) {
    let out = std::process::Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-f", "lavfi", "-i", "testsrc=size=322x242:rate=24:duration=1", "-c:v", "libx264", "-pix_fmt", "yuv420p"])
        .arg(path).output().expect("ffmpeg required");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn probes_fps_and_extracts_original_png_without_selecting_or_using_it() {
    let tmp = tempfile::tempdir().unwrap();
    let video = tmp.path().join("source.mp4");
    make_video(&video);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let db = rt.block_on(Db::open(&tmp.path().join("data/manju.db"))).unwrap();
    let state = AppState { db, data_dir: tmp.path().join("data"), settings: Arc::new(tokio::sync::RwLock::new(Settings::default())) };
    rt.block_on(async {
        let now = utils::now_iso();
        state.db.create_project("p", "p", "16:9", &now).await.unwrap();
        state.db.create_scene("s", "p", 1, 0, "s", "", 4, &now).await.unwrap();
        state.db.create_candidate("c", "s", "test", None, "", &now).await.unwrap();
        state.db.complete_candidate("c", &video.to_string_lossy(), 1.0, false, 322, 242, &now).await.unwrap();
        let info = drama::video_frame_info(&state, "c").await.unwrap();
        assert!((info.fps.unwrap() - 24.0).abs() < 0.001);
        let image = drama::extract_video_frame(&state, "c", 0.5, "keyframe", "half second").await.unwrap();
        assert_eq!(image.provider, "video_frame");
        assert_eq!(image.target, "keyframe");
        assert_eq!(image.moment, "half second");
        assert_eq!((image.width, image.height), (Some(322), Some(242)));
        assert_eq!(image.selected, 0);
        assert!(image.file_path.as_deref().unwrap().ends_with(".png"));
        assert!(state.db.list_references("s").await.unwrap().is_empty());
        assert!(drama::extract_video_frame(&state, "c", 0.0, "keyframe", "").await.unwrap_err().contains("必须说明"));
        assert!(drama::extract_video_frame(&state, "c", 2.0, "start", "").await.unwrap_err().contains("超过视频时长"));
    });
}
