//! 本地上传分镜画面：校验、拷贝、落库。
//!
//! 不联网、不调模型：导入路径只碰文件系统和 SQLite。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use manju_service::state::{AppState, Settings};
use manju_service::{drama, utils};
use schema::Db;

/// 1×1 PNG（真实字节，base64）。和 `e2e.rs` 用的是同一张。
const TINY_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

fn make_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

fn state_for(rt: &tokio::runtime::Runtime, data_dir: &Path) -> AppState {
    let db = rt.block_on(Db::open(&data_dir.join("manju.db"))).expect("打开数据库");
    AppState {
        db,
        data_dir: data_dir.to_path_buf(),
        settings: Arc::new(tokio::sync::RwLock::new(Settings::default())),
    }
}

fn seed_project(rt: &tokio::runtime::Runtime, state: &AppState) {
    let now = utils::now_iso();
    rt.block_on(async {
        state.db.create_project("p1", "上传测试", "16:9", &now).await.unwrap();
        state
            .db
            .create_scene("s1", "p1", 1, 0, "第一镜", "女孩推开门", 5, &now)
            .await
            .unwrap();
    });
}

fn tiny_png() -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(TINY_PNG).unwrap()
}

/// SOI → APP0 → SOF0，宽高 1280×720（头部够嗅探用）
fn jpeg_1280x720() -> Vec<u8> {
    let mut b = vec![0xFF, 0xD8, 0xFF, 0xE0];
    b.extend_from_slice(&16u16.to_be_bytes());
    b.extend_from_slice(&[0u8; 14]);
    b.extend_from_slice(&[0xFF, 0xC0]);
    b.extend_from_slice(&17u16.to_be_bytes());
    b.push(8);
    b.extend_from_slice(&720u16.to_be_bytes());
    b.extend_from_slice(&1280u16.to_be_bytes());
    b.extend_from_slice(&[3, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    b
}

/// RIFF/WEBP/VP8L，宽高 640×360
fn webp_640x360() -> Vec<u8> {
    let mut b = b"RIFF".to_vec();
    b.extend_from_slice(&17u32.to_le_bytes());
    b.extend_from_slice(b"WEBP");
    b.extend_from_slice(b"VP8L");
    b.extend_from_slice(&5u32.to_le_bytes());
    b.push(0x2F);
    let packed: u32 = 639 | (359 << 14);
    b.extend_from_slice(&packed.to_le_bytes());
    b
}

fn files_in(dir: &Path) -> Vec<PathBuf> {
    match std::fs::read_dir(dir) {
        Ok(entries) => entries.map(|e| e.unwrap().path()).collect(),
        Err(_) => Vec::new(),
    }
}

#[test]
fn 导入_png_落成_completed_且不碰源文件() {
    let tmp = tempfile::tempdir().unwrap();
    let data_dir = tmp.path().join("data");
    let rt = make_runtime();
    let state = state_for(&rt, &data_dir);
    seed_project(&rt, &state);

    let src = tmp.path().join("我的 图.png");
    let original = tiny_png();
    std::fs::write(&src, &original).unwrap();

    let img = rt
        .block_on(drama::import_scene_image(&state, "s1", &src.to_string_lossy()))
        .unwrap();

    assert_eq!(img.provider, "import");
    assert_eq!(img.status, "completed");
    assert_eq!((img.width, img.height), (Some(1), Some(1)));
    assert!(img.provider_job_id.is_none());
    assert_eq!(img.selected, 0);
    // 模板里的「— · —」不会出现：size/quality 留空
    assert!(img.size.is_none() && img.quality.is_none());

    let dest = PathBuf::from(img.file_path.clone().unwrap());
    assert!(dest.starts_with(data_dir.join("projects").join("p1").join("images")));
    assert_eq!(dest.extension().unwrap(), "png");
    assert_eq!(std::fs::read(&dest).unwrap(), original, "副本字节要和源一致");

    // 源文件原样还在（只读，不移动/不覆盖）
    assert!(src.exists());
    assert_eq!(std::fs::read(&src).unwrap(), original);

    // 关键不变量：导入行绝不能被 worker 当成待提交任务
    assert!(rt.block_on(state.db.list_active_images()).unwrap().is_empty());
    assert_eq!(rt.block_on(state.db.list_images("s1")).unwrap().len(), 1);
}

#[test]
fn 扩展名按内容定_jpeg_和_webp_都能导入() {
    let tmp = tempfile::tempdir().unwrap();
    let data_dir = tmp.path().join("data");
    let rt = make_runtime();
    let state = state_for(&rt, &data_dir);
    seed_project(&rt, &state);

    // 用户把 JPEG 存成 .png 也是常见操作：按内容认，落盘改成 .jpg
    let jpeg_src = tmp.path().join("其实是 jpeg.png");
    std::fs::write(&jpeg_src, jpeg_1280x720()).unwrap();
    let jpg = rt
        .block_on(drama::import_scene_image(&state, "s1", &jpeg_src.to_string_lossy()))
        .unwrap();
    assert_eq!((jpg.width, jpg.height), (Some(1280), Some(720)));
    assert!(jpg.file_path.as_deref().unwrap().ends_with(".jpg"));

    let webp_src = tmp.path().join("图.webp");
    std::fs::write(&webp_src, webp_640x360()).unwrap();
    let webp = rt
        .block_on(drama::import_scene_image(&state, "s1", &webp_src.to_string_lossy()))
        .unwrap();
    assert_eq!((webp.width, webp.height), (Some(640), Some(360)));
    assert!(webp.file_path.as_deref().unwrap().ends_with(".webp"));

    // 两次导入是两条独立候选，各自一个文件
    let images = rt.block_on(state.db.list_images("s1")).unwrap();
    assert_eq!(images.len(), 2);
    assert_ne!(images[0].file_path, images[1].file_path);
    assert!(rt.block_on(state.db.list_active_images()).unwrap().is_empty());
}

#[test]
fn 非图片被拒绝且不留文件不留记录() {
    let tmp = tempfile::tempdir().unwrap();
    let data_dir = tmp.path().join("data");
    let rt = make_runtime();
    let state = state_for(&rt, &data_dir);
    seed_project(&rt, &state);

    let fake = tmp.path().join("伪装.png");
    std::fs::write(&fake, b"this is not an image at all").unwrap();

    let err = rt
        .block_on(drama::import_scene_image(&state, "s1", &fake.to_string_lossy()))
        .unwrap_err();
    assert!(err.contains("PNG / JPEG / WebP"), "err={err}");

    assert!(rt.block_on(state.db.list_images("s1")).unwrap().is_empty());
    assert!(files_in(&data_dir.join("projects").join("p1").join("images")).is_empty());

    // 不存在的路径也报错，不落库
    let err = rt
        .block_on(drama::import_scene_image(&state, "s1", "/nope/missing.png"))
        .unwrap_err();
    assert!(err.contains("文件不存在"), "err={err}");
    assert!(rt.block_on(state.db.list_images("s1")).unwrap().is_empty());
}

#[test]
fn first_frame_upload_becomes_picture_five_and_explicit_start_without_network() {
    let tmp = tempfile::tempdir().unwrap();
    let rt = make_runtime();
    let state = state_for(&rt, &tmp.path().join("data"));
    seed_project(&rt, &state);
    rt.block_on(async {
        let now = utils::now_iso();
        let src = tmp.path().join("reference.png");
        std::fs::write(&src, tiny_png()).unwrap();
        for (i, role) in ["subject", "subject", "subject", "scene"].iter().enumerate() {
            state.db.add_reference(&format!("r{i}"), "s1", role, &src.to_string_lossy(), &format!("ref{i}"), &now).await.unwrap();
        }
        state.db.update_scene_prompts("s1", "", "Start from <Picture 5>.", 10, &now).await.unwrap();
        let image = drama::import_scene_image_bytes(&state, "s1", &tiny_png()).await.unwrap();
        manju_service::worker::use_image_as_reference(&state, &image.id).await.unwrap();
        let (request, prompt) = manju_service::worker::build_request(&state, "s1").await.unwrap();
        assert_eq!(request.references.len(), 5);
        assert_eq!(request.references[4].role, "scene");
        assert_eq!(request.references[4].asset, request.frames.unwrap().start.unwrap());
        assert!(prompt.contains("<Picture 5>"));
        assert!(!request.prompt_optimizer);
    });
}

#[test]
fn 导入的图可以走既有选定和用于视频流程() {
    let tmp = tempfile::tempdir().unwrap();
    let data_dir = tmp.path().join("data");
    let rt = make_runtime();
    let state = state_for(&rt, &data_dir);
    seed_project(&rt, &state);

    let src = tmp.path().join("pic.png");
    std::fs::write(&src, tiny_png()).unwrap();
    let img = rt
        .block_on(drama::import_scene_image(&state, "s1", &src.to_string_lossy()))
        .unwrap();

    // 「选它」：既有 select_image
    rt.block_on(state.db.select_image(&img.id, &utils::now_iso())).unwrap();
    let images = rt.block_on(state.db.list_images("s1")).unwrap();
    assert_eq!(images[0].selected, 1);

    // 新需求：默认首帧不能被当成通用关键帧。
    let reference = rt.block_on(manju_service::worker::use_image_as_reference(&state, &img.id)).unwrap();
    assert_eq!(reference.role, "start_frame");
    assert_eq!(reference.label, "分镜画面首帧");
    assert_eq!(reference.file_path, img.file_path.unwrap());
    for (target, moment, label) in [("end", "", "分镜画面结束状态"), ("keyframe", "三毛举刀的一瞬", "分镜画面关键帧")] {
        rt.block_on(state.db.set_scene_storyboard_target("s1", target, moment, &utils::now_iso())).unwrap();
        let image = rt.block_on(drama::import_scene_image(&state, "s1", &src.to_string_lossy())).unwrap();
        assert_eq!(image.target, target);
        assert_eq!(image.moment, moment);
        let reference = rt.block_on(manju_service::worker::use_image_as_reference(&state, &image.id)).unwrap();
        assert_eq!(reference.role, "scene");
        assert_eq!(reference.storyboard_target, target);
        assert_eq!(reference.moment, moment);
        assert_eq!(reference.label, label);
        assert_eq!(rt.block_on(state.db.list_references("s1")).unwrap().len(), 1);
    }
    let error = rt.block_on(manju_service::worker::build_image_request(&state, "s1")).unwrap_err();
    assert!(error.contains("用途已改变"));
}