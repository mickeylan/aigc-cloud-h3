//! 真实栖枢的**角色标准像**端到端测试（**默认不跑**，要显式加 `--ignored`）。
//!
//! 不调文本模型：手写一份已审核档案 + 一集两镜（第一镜出镜、第二镜只发声），
//! 生成 768x1344 标准像 → 落盘 → 选定 → 断言只挂到第一镜且排第一。
//! 会花钱并等 2–3 分钟。
//!
//! ```text
//! cargo test -p manju_service --test live_portrait_e2e -- --ignored --nocapture
//! ```

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use manju_service::state::{AppState, Settings};
use manju_service::{drama, worker};
use schema::models::{CandidateStatus, Character, SceneDraft};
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
#[ignore = "会真的花钱并等 2–3 分钟，要显式加 --ignored 才跑"]
fn live_real_qishu_generates_a_portrait() {
    let key = read_var("QISHU_API_KEY").expect("没有 QISHU_API_KEY");
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let tmp = tempfile::tempdir().unwrap();

    let db = rt.block_on(Db::open(&tmp.path().join("manju.db"))).unwrap();
    let mut settings = Settings::default();
    settings.qishu_api_key = key;
    settings.image_quality = "low".into();
    settings.poll_interval_secs = 3;
    let state = AppState {
        db,
        data_dir: tmp.path().to_path_buf(),
        settings: Arc::new(tokio::sync::RwLock::new(settings)),
    };
    let now = manju_service::now_iso();

    let (char_id, scene_ids) = rt.block_on(async {
        state.db.create_project("p1", "标准像实测", "9:16", &now).await.unwrap();
        let c = state
            .db
            .create_character(
                &Character {
                    id: "c1".into(),
                    project_id: "p1".into(),
                    name: "林小满".into(),
                    gender: "女性".into(),
                    appearance: "女性，视觉年龄二十出头，黑色齐肩短发，杏眼，皮肤白皙，鹅蛋脸".into(),
                    wardrobe_detail: "白衬衫，浅蓝色工牌挂绳".into(),
                    profile_status: "approved".into(),
                    ..Default::default()
                },
                &now,
            )
            .await
            .unwrap();
        let ep = state.db.upsert_episode("e1", "p1", 1, "第一集", "", "", 10, 2, &now).await.unwrap();
        let draft = |id: &str, kind: &str| SceneDraft {
            id: id.into(),
            title: id.into(),
            prompt_zh: "办公室里，林小满抬头看向镜头".into(),
            duration_secs: 5,
            props_json: "[]".into(),
            dialogues_json: "[]".into(),
            cast: vec![(c.id.clone(), kind.into())],
            ..Default::default()
        };
        state
            .db
            .replace_episode_scenes(&ep, "剧本", "", &[draft("s1", "visible"), draft("s2", "voice")], &now)
            .await
            .unwrap();
        (c.id, vec!["s1".to_string(), "s2".to_string()])
    });

    let prompt = rt.block_on(drama::build_reference_prompt(&state, &char_id)).unwrap();
    println!("标准像提示词：{prompt}");
    let image_id = rt.block_on(drama::generate_portrait(&state, &char_id)).unwrap();

    let deadline = std::time::Instant::now() + Duration::from_secs(15 * 60);
    let mut last = String::new();
    let t0 = std::time::Instant::now();
    loop {
        let actions = rt.block_on(worker::tick(&state, None));
        let img = rt.block_on(state.db.get_character_image(&image_id)).unwrap();
        let line = format!("{} {:?}", img.status, actions);
        if line != last {
            println!("[{:>5.1}s] {line}", t0.elapsed().as_secs_f64());
            last = line;
        }
        if matches!(img.status(), CandidateStatus::Completed | CandidateStatus::Failed | CandidateStatus::Cancelled) {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "超时：{last}");
        std::thread::sleep(Duration::from_secs(8));
    }

    let img = rt.block_on(state.db.get_character_image(&image_id)).unwrap();
    assert_eq!(img.status(), CandidateStatus::Completed, "生成失败：{:?}", img.error);
    let path = PathBuf::from(img.file_path.clone().unwrap());
    assert!(path.exists(), "标准像应该落盘：{}", path.display());
    assert!(path.starts_with(tmp.path().join("projects").join("p1").join("characters")));
    println!(
        "标准像：{:.1} 秒，{} 字节，{}x{}",
        t0.elapsed().as_secs_f64(),
        std::fs::metadata(&path).unwrap().len(),
        img.width.unwrap_or(0),
        img.height.unwrap_or(0)
    );
    assert_eq!((img.width, img.height), (Some(768), Some(1344)));

    // 存一份到仓库 .local/，方便人工看图
    std::fs::copy(&path, repo_root().join(".local").join("live_portrait.png")).unwrap();

    let affected = rt.block_on(drama::select_portrait(&state, &image_id)).unwrap();
    assert_eq!(affected, vec![scene_ids[0].clone()], "只发声的第二镜不挂");
    let refs = rt.block_on(state.db.list_references(&scene_ids[0])).unwrap();
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0].role, "subject");
    assert_eq!(refs[0].label, "林小满 标准像");
    assert!(rt.block_on(state.db.list_references(&scene_ids[1])).unwrap().is_empty());
}
