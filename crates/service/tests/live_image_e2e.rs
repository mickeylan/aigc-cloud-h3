//! 真实栖枢的**生图**端到端测试（**默认不跑**，要显式加 `--ignored`）。
//!
//! 会真的花钱（一条图片比视频便宜很多）和等 2–3 分钟。
//!
//! 跑法：
//!
//! ```text
//! cargo test -p manju_service --test live_image_e2e -- --ignored --nocapture
//! ```

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use manju_service::state::{AppState, Settings};
use manju_service::worker;
use schema::Db;

fn repo_root() -> PathBuf {
    // CARGO_MANIFEST_DIR = <repo>/crates/service
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .unwrap()
        .to_path_buf()
}

/// 读 Key：先看环境变量，再看 `.local/keys.env`。
fn api_key() -> Option<String> {
    if let Ok(k) = std::env::var("QISHU_API_KEY") {
        if !k.trim().is_empty() {
            return Some(k.trim().to_string());
        }
    }
    let env_file = repo_root().join(".local").join("keys.env");
    let text = std::fs::read_to_string(env_file).ok()?;
    for line in text.lines() {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("QISHU_API_KEY=") {
            let v = v.trim().trim_matches('"').trim_matches('\'');
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

fn now() -> String {
    "2026-11-28T00:00:00Z".to_string()
}

#[test]
#[ignore = "会真的花钱并等 2–3 分钟，要显式加 --ignored 才跑"]
fn live_real_qishu_generates_an_image() {
    let key = api_key().expect("没有 QISHU_API_KEY，跳过");
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();

    let tmp = tempfile::tempdir().unwrap();
    let data_dir = tmp.path().to_path_buf();

    let db = rt.block_on(Db::open(&data_dir.join("manju.db"))).unwrap();
    let mut settings = Settings::default();
    settings.qishu_api_key = key;
    settings.image_quality = "low".into();
    settings.poll_interval_secs = 3;
    let state = AppState {
        db,
        data_dir,
        settings: Arc::new(tokio::sync::RwLock::new(settings)),
    };

    rt.block_on(async {
        state.db.create_project("p1", "生图实测", "1:1", &now()).await.unwrap();
        state
            .db
            .create_scene(
                "s1",
                "p1",
                1,
                0,
                "第一镜",
                "一张纯红色卡片，正中一个白色数字 1，摄影棚纯色背景",
                5,
                &now(),
            )
            .await
            .unwrap();
    });

    let (request, prompt) = rt
        .block_on(worker::build_image_request(&state, "s1"))
        .unwrap();
    println!("请求：size={} quality={} prompt={prompt}", request.size, request.quality);

    let image_id = rt
        .block_on(worker::create_pending_image(
            &state,
            "s1",
            &prompt,
            &request.size,
            &request.quality,
        ))
        .unwrap();

    let actions = rt.block_on(worker::tick(&state, None));
    println!("第一轮：{actions:?}");
    let img = rt.block_on(state.db.get_image(&image_id)).unwrap();
    let job_id = img.provider_job_id.clone().expect("应该拿到 job id");
    println!("云端 job id = {job_id}");

    let deadline = std::time::Instant::now() + Duration::from_secs(15 * 60);
    let mut last = String::new();
    loop {
        let actions = rt.block_on(worker::tick(&state, None));
        let img = rt.block_on(state.db.get_image(&image_id)).unwrap();
        let line = format!("{} {:?}", img.status, actions);
        if line != last {
            println!("{line}");
            last = line;
        }
        if img.status() == schema::models::CandidateStatus::Completed
            || img.status() == schema::models::CandidateStatus::Failed
            || img.status() == schema::models::CandidateStatus::Cancelled
        {
            break;
        }
        if std::time::Instant::now() > deadline {
            panic!("超时：{last}");
        }
        std::thread::sleep(Duration::from_secs(8));
    }

    let img = rt.block_on(state.db.get_image(&image_id)).unwrap();
    assert_eq!(
        img.status(),
        schema::models::CandidateStatus::Completed,
        "生成失败：{:?}",
        img.error
    );
    let path = PathBuf::from(img.file_path.clone().unwrap());
    assert!(path.exists(), "画面应该落盘：{}", path.display());
    println!(
        "画面：{} 大小 {} 字节 尺寸 {}x{}",
        path.display(),
        std::fs::metadata(&path).unwrap().len(),
        img.width.unwrap_or(0),
        img.height.unwrap_or(0)
    );
    assert_eq!(img.width, Some(1024));
    assert_eq!(img.height, Some(1024));

    // 存一份到仓库 .local/，方便人工看图
    let keep_dir = repo_root().join(".local");
    std::fs::create_dir_all(&keep_dir).unwrap();
    std::fs::copy(&path, keep_dir.join("live_image.png")).unwrap();

    // 抽主色，确认确实是张红图
    let (r, g, b) = first_frame_rgb(&path);
    println!("画面主色 rgb = ({r}, {g}, {b})");
    let (r, g, b) = (r as i32, g as i32, b as i32);
    assert!(
        r > g + 40 && r > b + 40,
        "画面应该偏红（提示词要的是红卡），实际 rgb=({r}, {g}, {b})"
    );
}

/// 取 PNG 的平均色（缩到 1x1）。
fn first_frame_rgb(path: &std::path::Path) -> (u8, u8, u8) {
    let out = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-vframes", "1", "-vf", "scale=1:1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .expect("调用 ffmpeg 失败");
    assert!(out.status.success(), "ffmpeg 抽帧失败");
    assert!(out.stdout.len() >= 3, "没有抽到像素");
    (out.stdout[0], out.stdout[1], out.stdout[2])
}
