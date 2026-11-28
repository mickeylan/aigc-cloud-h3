//! 真实栖枢的端到端测试（**默认不跑**，要显式加 `--ignored`）。
//!
//! 会真的花钱（一条 5 秒 480p 视频约 ¥0.25）和等 5–10 分钟。
//!
//! 跑法：
//!
//! ```text
//! set QISHU_API_KEY=sk-rsclaw-...
//! cargo test -p manju_service --test live_e2e -- --ignored --nocapture
//! ```
//!
//! Key 也可以放在仓库根的 `.local/keys.env`（`QISHU_API_KEY=...`），
//! 这个文件不入库。

use std::path::{Path, PathBuf};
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
#[ignore = "会真的花钱并等 5–10 分钟，要显式加 --ignored 才跑"]
fn live_real_qishu_generates_a_video() {
    let key = api_key().expect("没有 QISHU_API_KEY，跳过");
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();

    let tmp = tempfile::tempdir().unwrap();
    let data_dir = tmp.path().to_path_buf();
    let fixtures = repo_root().join("tools").join("probe").join("fixtures");

    let db = rt.block_on(Db::open(&data_dir.join("manju.db"))).unwrap();
    let mut settings = Settings::default();
    settings.qishu_api_key = key;
    settings.video_resolution = "480p".into();
    settings.video_generate_audio = false;
    settings.poll_interval_secs = 3;
    let state = AppState {
        db,
        data_dir,
        settings: Arc::new(tokio::sync::RwLock::new(settings)),
    };

    // 建项目 + 分镜 + 参考图
    rt.block_on(async {
        state.db.create_project("p1", "实测项目", "16:9", &now()).await.unwrap();
        state
            .db
            .create_scene("s1", "p1", 1, 0, "第一镜", "红色卡片", 5, &now())
            .await
            .unwrap();
        state
            .db
            .add_reference(
                "r1",
                "s1",
                "subject",
                &fixtures.join("ref_1.png").to_string_lossy(),
                "红色编号卡",
                &now(),
            )
            .await
            .unwrap();
        state
            .db
            .update_scene_prompts(
                "s1",
                "红色卡片",
                "[Shot 1] The red card marked '1' fills the frame, held steady.",
                5,
                &now(),
            )
            .await
            .unwrap();
    });

    // 提交
    let candidate_id = rt
        .block_on(worker::create_pending_candidate(
            &state,
            "s1",
            "[Shot 1] The red card marked '1' fills the frame, held steady.",
        ))
        .unwrap();
    println!("候选 id = {candidate_id}");

    let actions = rt.block_on(worker::tick(&state, None));
    println!("第一轮：{actions:?}");
    let c = rt.block_on(state.db.get_candidate(&candidate_id)).unwrap();
    let job_id = c
        .provider_job_id
        .clone()
        .expect("应该拿到 job id，说明提交成功");
    println!("云端 job id = {job_id}");

    // 轮询到终态（实测 5–10 分钟）
    let deadline = std::time::Instant::now() + Duration::from_secs(20 * 60);
    let mut last = String::new();
    loop {
        let actions = rt.block_on(worker::tick(&state, None));
        let c = rt.block_on(state.db.get_candidate(&candidate_id)).unwrap();
        let line = format!("{} {:?}", c.status, actions);
        if line != last {
            println!("[{:.0}s] {line}", deadline.elapsed().as_secs_f64().abs());
            last = line;
        }
        if c.status() == schema::models::CandidateStatus::Completed
            || c.status() == schema::models::CandidateStatus::Failed
            || c.status() == schema::models::CandidateStatus::Cancelled
        {
            break;
        }
        if std::time::Instant::now() > deadline {
            panic!("超时：{last}");
        }
        std::thread::sleep(Duration::from_secs(10));
    }

    let c = rt.block_on(state.db.get_candidate(&candidate_id)).unwrap();
    assert_eq!(
        c.status(),
        schema::models::CandidateStatus::Completed,
        "生成失败：{:?}",
        c.error
    );
    let path = PathBuf::from(c.file_path.clone().unwrap());
    assert!(path.exists(), "成片应该落盘：{}", path.display());

    // 存一份到仓库 .local/（临时目录会随测试结束被删掉）
    let keep_dir = repo_root().join(".local");
    std::fs::create_dir_all(&keep_dir).unwrap();
    let keep = keep_dir.join("live_out.mp4");
    std::fs::copy(&path, &keep).unwrap();

    println!(
        "成片：{} 大小 {} 字节 时长 {:?} 音轨 {:?} 尺寸 {}x{}",
        path.display(),
        std::fs::metadata(&path).unwrap().len(),
        c.duration_secs,
        c.has_audio,
        c.width.unwrap_or(0),
        c.height.unwrap_or(0)
    );

    // 抽首帧主色，验证参考图真的被模型用上了（ref_1 是红卡）
    let (r, g, b) = first_frame_rgb(&path);
    println!("首帧主色 rgb = ({r}, {g}, {b})");
    let r = r as i32;
    let g = g as i32;
    let b = b as i32;
    assert!(
        r > g + 40 && r > b + 40,
        "首帧应该偏红（参考图是红色编号卡），实际 rgb=({r}, {g}, {b})"
    );

    // 合并（只有一个分镜，验证合并链路能跑）
    let out = tmp.path().join("final.mp4");
    let info = manju_core::probe(&path).unwrap();
    let merged = manju_core::merge(&[info], &out).unwrap();
    assert!(merged.path.exists());
    println!("合并成片：{} 时长 {}", merged.path.display(), merged.duration);
}

/// 取视频第一帧的平均色（把一帧缩到 1x1）。
fn first_frame_rgb(path: &Path) -> (u8, u8, u8) {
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
