//! 真实文本模型（MiniMax）的剧本链路测试（**默认不跑**，要显式加 `--ignored`）。
//!
//! 只调文本模型：1 集小方案 → 第 1 集剧本 → 第一个角色的档案。**不调栖枢**，不生标准像。
//! 文本模型按 token 计费，一次大约几万 token（方案提示词约 60 KB）。
//!
//! Key 读 `MINIMAX_API_KEY` 环境变量或 `.local/keys.env`；
//! 可选 `MINIMAX_BASE_URL` / `MINIMAX_MODEL` 覆盖默认值。
//!
//! ```text
//! cargo test -p manju_service --test live_drama_e2e -- --ignored --nocapture
//! ```

use std::path::PathBuf;
use std::sync::Arc;

use manju_core::script::PlanInput;
use manju_service::state::{AppState, Settings};
use manju_service::drama;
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
#[ignore = "调真实 MiniMax，按 token 计费"]
fn live_plan_script_profile() {
    let Some(key) = read_var("MINIMAX_API_KEY") else {
        panic!("没有 MINIMAX_API_KEY（环境变量或 .local/keys.env）");
    };
    let tmp = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let db = Db::open(&tmp.path().join("manju.db")).await.unwrap();
        let mut settings = Settings::default();
        settings.text_api_key = key;
        if let Some(b) = read_var("MINIMAX_BASE_URL") {
            settings.text_base_url = b;
        }
        if let Some(m) = read_var("MINIMAX_MODEL") {
            settings.text_model = m;
        }
        println!("文本模型：{} @ {}", settings.text_model, settings.text_base_url);
        let state = AppState {
            db,
            data_dir: tmp.path().to_path_buf(),
            settings: Arc::new(tokio::sync::RwLock::new(settings)),
        };
        let now = manju_service::now_iso();
        state.db.create_project("p1", "live", "9:16", &now).await.unwrap();

        let t0 = std::time::Instant::now();
        let input = PlanInput {
            idea: "外卖员在暴雨夜送错一单，意外卷入豪门认亲".into(),
            genre: "都市逆袭".into(),
            episodes: 1,
            episode_seconds: 30,
        };
        drama::begin_plan(&state, "p1", &input).await.unwrap();
        drama::run_plan(&state, "p1", &input).await;
        let plan = state.db.get_plan("p1").await.unwrap().unwrap();
        println!("方案：{:?}，{:.1} 秒，{} 字节", plan.status, t0.elapsed().as_secs_f64(), plan.plan_json.len());
        assert_eq!(plan.status, "ready", "方案失败：{:?}", plan.error);
        let chars = state.db.list_characters("p1").await.unwrap();
        println!("角色：{:?}", chars.iter().map(|c| &c.name).collect::<Vec<_>>());
        assert!(!chars.is_empty());

        let t1 = std::time::Instant::now();
        let ep = state.db.list_episodes("p1").await.unwrap().remove(0);
        drama::begin_episode(&state, &ep.id).await.unwrap();
        drama::run_episode(&state, &ep.id).await;
        let ep = state.db.get_episode(&ep.id).await.unwrap();
        let scenes = state.db.list_scenes("p1").await.unwrap();
        println!("剧本：{:?}，{:.1} 秒，{} 镜", ep.status, t1.elapsed().as_secs_f64(), scenes.len());
        assert_eq!(ep.status, "ready", "剧本失败：{:?}", ep.error);
        assert!(!scenes.is_empty());
        assert!(scenes.iter().all(|s| (4..=15).contains(&s.duration_secs)));
        let visible: usize = {
            let mut n = 0;
            for s in &scenes {
                n += state.db.list_scene_characters(&s.id).await.unwrap().iter().filter(|c| c.kind == "visible").count();
            }
            n
        };
        println!("可见角色出场次数：{visible}");

        let t2 = std::time::Instant::now();
        let c = &chars[0];
        drama::begin_profile(&state, &c.id).await.unwrap();
        drama::run_profile(&state, &c.id).await;
        let c = state.db.get_character(&c.id).await.unwrap();
        println!("档案：{:?}，{:.1} 秒，性别={}，标准像提示词 {} 字", c.status, t2.elapsed().as_secs_f64(), c.gender, c.reference_prompt.chars().count());
        assert_eq!(c.status, "idle", "档案失败：{:?}", c.error);
        assert!(!c.appearance.is_empty());
    });
}
