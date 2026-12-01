//! 真实栖枢的**带台词视频**端到端测试（**默认不跑**，要显式加 `--ignored`）。
//!
//! 不另做配音：提交前由 MiniMax 写 H3 英文提示词，台词放进 `<d>`，靠视频自带音轨说出来。
//! 这里提交一条 5 秒 480p、带音轨的视频，断言成片有音轨且不是静音。
//! 台词说得对不对没法自动判，成片存到 `.local/live_dialogue.mp4` 人工听。
//!
//! ```text
//! cargo test -p manju_service --test live_dialogue_e2e -- --ignored --nocapture
//! ```

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use manju_core::script::Dialogue;
use manju_service::state::{AppState, Settings};
use manju_service::worker;
use schema::models::CandidateStatus;
use schema::Db;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().and_then(|p| p.parent()).unwrap().to_path_buf()
}

/// 先看环境变量，再看 `.local/keys.env`。
fn read_var(name: &str) -> Option<String> {
    if let Ok(v) = std::env::var(name) {
        if !v.trim().is_empty() {
            return Some(v.trim().to_string());
        }
    }
    let text = std::fs::read_to_string(repo_root().join(".local").join("keys.env")).ok()?;
    let prefix = format!("{name}=");
    text.lines().find_map(|l| {
        let v = l.trim().strip_prefix(&prefix)?.trim().trim_matches('"').trim_matches('\'');
        (!v.is_empty()).then(|| v.to_string())
    })
}

#[test]
#[ignore = "会真的花钱并等 5–10 分钟，要显式加 --ignored 才跑"]
fn live_real_qishu_speaks_the_dialogue() {
    let key = read_var("QISHU_API_KEY").expect("没有 QISHU_API_KEY");
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let tmp = tempfile::tempdir().unwrap();

    let db = rt.block_on(Db::open(&tmp.path().join("manju.db"))).unwrap();
    let mut settings = Settings::default();
    assert!(settings.video_generate_audio, "默认要带音轨");
    settings.qishu_api_key = key;
    settings.text_api_key = read_var("MINIMAX_API_KEY").expect("没有 MINIMAX_API_KEY（H3 提示词要用）");
    settings.video_resolution = "480p".into();
    settings.poll_interval_secs = 3;
    let state = AppState {
        db,
        data_dir: tmp.path().to_path_buf(),
        settings: Arc::new(tokio::sync::RwLock::new(settings)),
    };

    let content = "写字楼办公室，中年男老板站在办公桌后，拍了一下桌子，盯着镜头，中景，镜头固定";
    let dialogues = [Dialogue { character: "老板".into(), speech_type: "dialogue".into(), text: "你又迟到了！".into() }];
    let now = manju_service::now_iso();
    rt.block_on(async {
        state.db.create_project("p1", "台词实测", "9:16", &now).await.unwrap();
        let draft = schema::models::SceneDraft {
            id: "s1".into(),
            title: "训话".into(),
            prompt_zh: content.into(),
            duration_secs: 5,
            dialogues_json: serde_json::to_string(&dialogues).unwrap(),
            props_json: "[]".into(),
            ..Default::default()
        };
        let ep = state.db.upsert_episode("e1", "p1", 1, "训话", "", "", 5, 1, &now).await.unwrap();
        state.db.replace_episode_scenes(&ep, "", "", &[draft], &now).await.unwrap();
    });

    let (request, sent) = rt.block_on(worker::build_request(&state, "s1")).unwrap();
    assert!(request.generate_audio);
    println!("视频提示词：\n{sent}");
    assert!(sent.contains("(S1) says: <d>[Chinese] 你又迟到了！</d>."), "{sent}");
    let candidate_id = rt.block_on(worker::create_pending_candidate(&state, "s1", &sent)).unwrap();

    let t0 = std::time::Instant::now();
    let deadline = t0 + Duration::from_secs(20 * 60);
    let mut last = String::new();
    loop {
        let actions = rt.block_on(worker::tick(&state, None));
        let c = rt.block_on(state.db.get_candidate(&candidate_id)).unwrap();
        let line = format!("{} {:?}", c.status, actions);
        if line != last {
            println!("[{:>5.1}s] {line}", t0.elapsed().as_secs_f64());
            last = line;
        }
        if matches!(c.status(), CandidateStatus::Completed | CandidateStatus::Failed | CandidateStatus::Cancelled) {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "超时：{last}");
        std::thread::sleep(Duration::from_secs(10));
    }

    let c = rt.block_on(state.db.get_candidate(&candidate_id)).unwrap();
    assert_eq!(c.status(), CandidateStatus::Completed, "生成失败：{:?}", c.error);
    let path = PathBuf::from(c.file_path.clone().unwrap());
    std::fs::copy(&path, repo_root().join(".local").join("live_dialogue.mp4")).unwrap();
    println!(
        "成片：{:.1} 秒出片，{} 字节，时长 {:?}，音轨 {:?}，{}x{}",
        t0.elapsed().as_secs_f64(),
        std::fs::metadata(&path).unwrap().len(),
        c.duration_secs,
        c.has_audio,
        c.width.unwrap_or(0),
        c.height.unwrap_or(0)
    );
    assert_eq!(c.has_audio, Some(true), "应该带音轨");

    let (mean, max) = volume(&path);
    println!("音量：平均 {mean} dB，峰值 {max} dB");
    assert!(mean > -50.0, "音轨几乎是静音：平均 {mean} dB");
}

/// ffmpeg volumedetect 的平均 / 峰值音量（dB）。
fn volume(path: &Path) -> (f64, f64) {
    let out = std::process::Command::new("ffmpeg")
        .args(["-v", "info", "-i"])
        .arg(path)
        .args(["-vn", "-af", "volumedetect", "-f", "null", "-"])
        .output()
        .expect("调用 ffmpeg 失败");
    let log = String::from_utf8_lossy(&out.stderr);
    let pick = |key: &str| -> f64 {
        log.lines()
            .find_map(|l| l.split(key).nth(1))
            .and_then(|v| v.trim().trim_end_matches("dB").trim().parse().ok())
            .unwrap_or_else(|| panic!("ffmpeg 输出里没有 {key}"))
    };
    (pick("mean_volume:"), pick("max_volume:"))
}
