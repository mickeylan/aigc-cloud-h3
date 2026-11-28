//! 用旧仓库真实数据跑一遍完整链路（**默认不跑**，要显式加 `--ignored`，会真的花钱）。
//!
//! 数据来自旧仓库「李小虎」第 1 集前 3 镜（`.local/oldrepo/demo/demo.json`，由旧库只读导出）：
//! 角色档案 → 标准像（李小虎用旧仓库现成的标准像，其余两人现生成）→ 选定后自动挂到可见的镜
//! → 台词按 H3 语法拼进视频提示词 → 3 镜并发出片 → 合成一条。
//! 成片存到 `.local/live_oldrepo_demo.mp4` 人工看；运行目录留在 `.local/demo_run/` 方便排查。
//!
//! ```text
//! cargo test -p manju_service --test live_oldrepo_demo_e2e -- --ignored --nocapture
//! ```

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use manju_core::script::{video_prompt, Dialogue};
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

#[derive(serde::Deserialize)]
struct Demo {
    style: String,
    scenes: Vec<DemoScene>,
    characters: Vec<DemoCharacter>,
}

#[derive(serde::Deserialize)]
struct DemoScene {
    title: String,
    duration: i64,
    visible: Vec<String>,
    content: String,
    dialogues: Vec<Dialogue>,
}

#[derive(serde::Deserialize)]
struct DemoCharacter {
    name: String,
    gender: String,
    appearance: String,
    wardrobe: String,
}

#[test]
#[ignore = "会真的花钱并等 10–20 分钟，要显式加 --ignored 才跑"]
fn live_oldrepo_demo_three_shots() {
    let key = read_var("QISHU_API_KEY").expect("没有 QISHU_API_KEY");
    let local = repo_root().join(".local");
    let demo: Demo = serde_json::from_str(
        &std::fs::read_to_string(local.join("oldrepo").join("demo").join("demo.json")).expect("先导出 demo.json"),
    )
    .unwrap();
    let old_portrait = local.join("oldrepo").join("demo").join("李小虎.jpg");

    let run_dir = local.join("demo_run").join(chrono::Local::now().format("%Y%m%d-%H%M%S").to_string());
    std::fs::create_dir_all(&run_dir).unwrap();
    println!("运行目录：{}", run_dir.display());

    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let db = rt.block_on(Db::open(&run_dir.join("manju.db"))).unwrap();
    let mut settings = Settings::default();
    settings.qishu_api_key = key;
    settings.poll_interval_secs = 3;
    let state = AppState {
        db,
        data_dir: run_dir.clone(),
        settings: Arc::new(tokio::sync::RwLock::new(settings)),
    };
    let now = manju_service::now_iso();
    let t0 = std::time::Instant::now();

    // ---- 项目 / 角色 / 分镜 ----
    let scene_ids: Vec<String> = rt.block_on(async {
        state.db.create_project("p1", "李小虎", "16:9", &now).await.unwrap();
        for c in &demo.characters {
            let ch = Character {
                id: c.name.clone(),
                project_id: "p1".into(),
                name: c.name.clone(),
                gender: c.gender.clone(),
                appearance: c.appearance.clone(),
                wardrobe_detail: c.wardrobe.clone(),
                profile_status: "approved".into(),
                ..Default::default()
            };
            state.db.create_character(&ch, &now).await.unwrap();
        }
        let ep = state.db.upsert_episode("e1", "p1", 1, "夺桥", "", "", 30, 3, &now).await.unwrap();
        let drafts: Vec<SceneDraft> = demo
            .scenes
            .iter()
            .enumerate()
            .map(|(i, s)| SceneDraft {
                id: format!("s{}", i + 1),
                title: s.title.clone(),
                prompt_zh: video_prompt(&s.content, &s.dialogues),
                duration_secs: s.duration.clamp(4, 15),
                dialogues_json: serde_json::to_string(&s.dialogues).unwrap(),
                props_json: "[]".into(),
                // 群众没有角色档案，不挂
                cast: s
                    .visible
                    .iter()
                    .filter(|n| demo.characters.iter().any(|c| &c.name == *n))
                    .map(|n| (n.clone(), "visible".to_string()))
                    .collect(),
                ..Default::default()
            })
            .collect();
        state.db.replace_episode_scenes(&ep, "", &demo.style, &drafts, &now).await.unwrap();
        drafts.into_iter().map(|d| d.id).collect()
    });

    // ---- 标准像：李小虎用旧仓库现成的，其余现生成 ----
    let mut portraits: Vec<(String, String)> = Vec::new();
    rt.block_on(async {
        for c in &demo.characters {
            if c.name == "李小虎" {
                let dir = run_dir.join("projects").join("p1").join("characters");
                std::fs::create_dir_all(&dir).unwrap();
                let dest = dir.join("old_lixiaohu.jpg");
                std::fs::copy(&old_portrait, &dest).unwrap();
                let id = "old_lixiaohu".to_string();
                state.db.create_character_image(&id, &c.name, "import", "旧仓库标准像", "768x1364", "high", &now).await.unwrap();
                state.db.complete_character_image(&id, &dest.to_string_lossy(), 768, 1364, &now).await.unwrap();
                portraits.push((c.name.clone(), id));
            } else {
                let prompt = drama::build_reference_prompt(&state, &c.name).await.unwrap();
                println!("{} 标准像提示词：{prompt}", c.name);
                let id = drama::generate_portrait(&state, &c.name).await.unwrap();
                portraits.push((c.name.clone(), id));
            }
        }
    });
    wait(&rt, &state, t0, "标准像", || {
        rt.block_on(async {
            let mut done = true;
            for (name, id) in &portraits {
                let img = state.db.get_character_image(id).await.unwrap();
                assert_ne!(img.status, "failed", "{name} 标准像失败：{:?}", img.error);
                done &= img.status == "completed";
            }
            done
        })
    });
    rt.block_on(async {
        for (name, id) in &portraits {
            let affected = drama::select_portrait(&state, id).await.unwrap();
            let img = state.db.get_character_image(id).await.unwrap();
            println!("{name} 标准像：{} → 挂到 {affected:?}", img.file_path.unwrap_or_default());
        }
    });

    // ---- 3 镜并发出片 ----
    let mut candidates = Vec::new();
    rt.block_on(async {
        for sid in &scene_ids {
            let (request, sent) = worker::build_request(&state, sid).await.unwrap();
            assert!(request.generate_audio);
            assert!(sent.contains("<d>[Chinese] ") && sent.contains("No subtitles"), "{sent}");
            let refs = state.db.list_references(sid).await.unwrap();
            println!(
                "\n==== {sid}（{} 秒，参考图 {:?}）====\n{sent}",
                state.db.get_scene(sid).await.unwrap().duration_secs,
                refs.iter().map(|r| r.label.as_str()).collect::<Vec<_>>()
            );
            candidates.push(worker::create_pending_candidate(&state, sid, &sent).await.unwrap());
        }
    });
    wait(&rt, &state, t0, "视频", || {
        rt.block_on(async {
            let mut done = true;
            for id in &candidates {
                let c = state.db.get_candidate(id).await.unwrap();
                assert!(
                    !matches!(c.status(), CandidateStatus::Failed | CandidateStatus::Cancelled),
                    "{id} 失败：{:?}",
                    c.error
                );
                done &= c.status() == CandidateStatus::Completed;
            }
            done
        })
    });

    // ---- 合成 ----
    let mut clips = Vec::new();
    rt.block_on(async {
        for id in &candidates {
            state.db.select_candidate(id, &now).await.unwrap();
            let c = state.db.get_candidate(id).await.unwrap();
            let path = PathBuf::from(c.file_path.clone().unwrap());
            let info = manju_core::probe(&path).unwrap();
            println!("{} {:.2} 秒 {}x{} 音轨 {}", path.display(), info.duration, info.width, info.height, info.has_audio);
            assert!(info.has_audio, "应该带音轨");
            clips.push(info);
        }
    });
    let out = run_dir.join("final.mp4");
    let merged = manju_core::merge(&clips, &out).unwrap();
    std::fs::copy(&out, local.join("live_oldrepo_demo.mp4")).unwrap();
    println!(
        "合成：{:.2} 秒 {}x{}，总耗时 {:.0} 秒 → .local/live_oldrepo_demo.mp4",
        merged.duration,
        merged.width,
        merged.height,
        t0.elapsed().as_secs_f64()
    );
}

/// 每 10 秒跑一次 worker，直到 `done()` 为真；最多 25 分钟。
fn wait(
    rt: &tokio::runtime::Runtime,
    state: &AppState,
    t0: std::time::Instant,
    what: &str,
    mut done: impl FnMut() -> bool,
) {
    let deadline = std::time::Instant::now() + Duration::from_secs(25 * 60);
    loop {
        let actions = rt.block_on(worker::tick(state, None));
        if !actions.is_empty() {
            println!("[{:>5.1}s] {what} {actions:?}", t0.elapsed().as_secs_f64());
        }
        if done() {
            println!("[{:>5.1}s] {what}全部完成", t0.elapsed().as_secs_f64());
            return;
        }
        assert!(std::time::Instant::now() < deadline, "{what}超时");
        std::thread::sleep(Duration::from_secs(10));
    }
}
