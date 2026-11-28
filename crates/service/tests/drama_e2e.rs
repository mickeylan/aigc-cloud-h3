//! 剧本链路端到端：选题 → 创作方案（含一次 JSON 修复）→ 分集剧本 → 角色档案 → 标准像 → 自动挂参考图。
//!
//! 文本模型和栖枢都用本地 mock，不花钱、不出网。

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use manju_core::script::PlanInput;
use manju_service::state::{AppState, Settings};
use manju_service::{drama, worker};
use schema::Db;

/// 1×1 PNG。
const TINY_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

const BAD_PLAN: &str = r#"{"title":"逆光" "characters":[]}"#;
const PLAN: &str = r#"{"title":"逆光","logline":"实习生逆袭","characters":[{"name":"林小满","role":"女主","trait":"齐肩短发","appearance":"22岁青年女性，黑色齐肩短发","wardrobe_detail":"白衬衫"}],
 "episodes":[{"n":1,"title":"入职","brief":"被刁难","hook":"悬念钩","target_duration":60,"target_scenes":2}]}"#;
const SCRIPT: &str = r#"{"script":"【动作】林小满推门","visual_bible":"日系赛璐璐","scenes":[
 {"title":"推门","content":"林小满推门而入","image_prompt":"写字楼门口，短发女孩","duration":5,"visible_characters":["林小满"]},
 {"title":"训话","content":"王总拍桌","image_prompt":"办公室，中年男人拍桌","duration":6,"visible_characters":["王总"],"voice_characters":["林小满"],
  "dialogues":[{"character":"王总","speech_type":"dialogue","text":"迟到了！"}]}]}"#;
const PROFILE: &str = r#"{"name":"林小满","role":"女主","gender":"女性","appearance":"22岁青年女性，黑色齐肩短发，杏眼","wardrobe_detail":"白衬衫，黑色西裤，黑色平底鞋"}"#;

struct Mock {
    port: u16,
    /// 收到的 chat 请求的 system 提示词开头（判断调了哪一步）。
    chats: Arc<Mutex<Vec<String>>>,
}

fn sse_answer(content: &str) -> String {
    let chunk = serde_json::json!({"choices":[{"delta":{"content":content}}]});
    let stop = serde_json::json!({"choices":[{"delta":{},"finish_reason":"stop"}]});
    format!("data: {chunk}\n\ndata: {stop}\n\ndata: [DONE]\n\n")
}

fn start_mock(png: Arc<Vec<u8>>) -> Mock {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let chats = Arc::new(Mutex::new(Vec::new()));
    let chats_c = chats.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let chats = chats_c.clone();
            let png = png.clone();
            std::thread::spawn(move || {
                let mut stream = stream;
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                if reader.read_line(&mut request_line).is_err() || request_line.is_empty() {
                    return;
                }
                let mut len = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; len];
                let _ = reader.read_exact(&mut body);
                let path = request_line.split_whitespace().nth(1).unwrap_or("/").to_string();

                let (ctype, bytes): (&str, Vec<u8>) = if path == "/chat/completions" {
                    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
                    let system = v["messages"][0]["content"].as_str().unwrap_or("").to_string();
                    let answer = if system.contains("JSON 语法修复器") {
                        PLAN
                    } else if system.contains("微短剧编剧") {
                        BAD_PLAN // 第一次故意给坏 JSON，走修复
                    } else if system.contains("漫剧编剧与分镜师") {
                        SCRIPT
                    } else if system.contains("角色设计师") {
                        PROFILE
                    } else {
                        "{}"
                    };
                    chats.lock().unwrap().push(system.chars().take(20).collect());
                    ("text/event-stream", sse_answer(answer).into_bytes())
                } else if path == "/v1/images/generations" {
                    let j = format!(
                        r#"{{"data":[{{"url":"http://127.0.0.1:{port}/mock/portrait.png"}}],"id":"job_mock_portrait","status":"processing"}}"#
                    );
                    ("application/json", j.into_bytes())
                } else if path == "/v1/jobs/job_mock_portrait" {
                    ("application/json", br#"{"id":"job_mock_portrait","status":{"state":"completed"}}"#.to_vec())
                } else if path == "/mock/portrait.png" {
                    ("image/png", png.as_ref().clone())
                } else {
                    ("application/json", br#"{"error":"not_found"}"#.to_vec())
                };
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    bytes.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&bytes);
                let _ = stream.flush();
            });
        }
    });
    Mock { port, chats }
}

#[test]
fn end_to_end_script_and_portrait() {
    use base64::Engine;
    let tmp = tempfile::tempdir().unwrap();
    let png = base64::engine::general_purpose::STANDARD.decode(TINY_PNG).unwrap();
    let mock = start_mock(Arc::new(png));
    let base = format!("http://127.0.0.1:{}", mock.port);

    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let db = Db::open(&tmp.path().join("manju.db")).await.unwrap();
        let mut settings = Settings::default();
        settings.qishu_base_url = base.clone();
        settings.qishu_api_key = "mock-key".into();
        settings.text_base_url = base.clone();
        settings.text_api_key = "mock-text-key".into();
        let state = AppState {
            db,
            data_dir: tmp.path().to_path_buf(),
            settings: Arc::new(tokio::sync::RwLock::new(settings)),
        };
        let now = manju_service::now_iso();
        state.db.create_project("p1", "逆光", "9:16", &now).await.unwrap();

        // ---- 创作方案：坏 JSON → 修复一次 → 落库 ----
        let input = PlanInput { idea: "实习生逆袭".into(), episodes: 1, episode_seconds: 60, ..Default::default() };
        drama::begin_plan(&state, "p1", &input).await.unwrap();
        assert!(drama::begin_plan(&state, "p1", &input).await.is_err(), "生成中应拒绝重复触发");
        drama::run_plan(&state, "p1", &input).await;
        let plan = state.db.get_plan("p1").await.unwrap().unwrap();
        assert_eq!(plan.status, "ready", "error={:?}", plan.error);
        assert!(plan.plan_json.contains("逆光"));
        let chats = mock.chats.lock().unwrap().clone();
        assert_eq!(chats.len(), 2, "方案 1 次 + 修复 1 次，实际 {chats:?}");
        assert!(chats[1].contains("JSON 语法修复器"));

        let episodes = state.db.list_episodes("p1").await.unwrap();
        assert_eq!(episodes.len(), 1);
        assert_eq!((episodes[0].target_duration, episodes[0].target_scenes), (60, 2));
        let chars = state.db.list_characters("p1").await.unwrap();
        assert_eq!(chars.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), vec!["林小满"]);
        assert_eq!(chars[0].wardrobe_detail, "白衬衫");

        // ---- 分集剧本：整集写入分镜，画面里出现但方案没有的「王总」自动建草稿 ----
        let ep_id = episodes[0].id.clone();
        drama::begin_episode(&state, &ep_id).await.unwrap();
        drama::run_episode(&state, &ep_id).await;
        let ep = state.db.get_episode(&ep_id).await.unwrap();
        assert_eq!(ep.status, "ready", "error={:?}", ep.error);
        assert_eq!(ep.visual_bible, "日系赛璐璐");
        let scenes = state.db.list_scenes("p1").await.unwrap();
        assert_eq!(scenes.len(), 2);
        assert_eq!(scenes[0].image_prompt, "写字楼门口，短发女孩");
        assert_eq!(scenes[1].duration_secs, 6);
        assert!(scenes[1].dialogues_json.contains("迟到了"));
        // 台词逐字进视频提示词，靠视频自带音轨说出来
        assert!(scenes[0].prompt_zh.starts_with("林小满推门而入\n"), "{}", scenes[0].prompt_zh);
        assert!(scenes[0].prompt_zh.contains("No dialogue, human voice"), "{}", scenes[0].prompt_zh);
        assert!(
            scenes[1].prompt_zh.starts_with("王总拍桌\n王总 (S1) says: <d>[Chinese] 迟到了！</d>.\n"),
            "{}",
            scenes[1].prompt_zh
        );
        assert!(scenes[1].prompt_zh.contains("No subtitles"), "{}", scenes[1].prompt_zh);
        let (req, sent) = worker::build_request(&state, &scenes[1].id).await.unwrap();
        assert!(sent.contains("王总 (S1) says: <d>[Chinese] 迟到了！</d>."), "{sent}");
        assert!(req.generate_audio, "默认要带音轨");
        let wang = state.db.find_character_by_name("p1", "王总").await.unwrap().expect("自动建草稿");
        assert_eq!(wang.profile_status, "draft");
        let lin = state.db.find_character_by_name("p1", "林小满").await.unwrap().unwrap();
        let cast1 = state.db.list_scene_characters(&scenes[1].id).await.unwrap();
        assert!(cast1.iter().any(|c| c.character_id == lin.id && c.kind == "voice"));

        // 生图优先用剧本的静态画面提示词
        let (_, sent) = worker::build_image_request(&state, &scenes[0].id).await.unwrap();
        assert_eq!(sent, "写字楼门口，短发女孩");

        // ---- 角色档案 → 标准像提示词 ----
        drama::begin_profile(&state, &lin.id).await.unwrap();
        drama::run_profile(&state, &lin.id).await;
        let lin = state.db.get_character(&lin.id).await.unwrap();
        assert_eq!(lin.status, "idle", "error={:?}", lin.error);
        assert_eq!(lin.profile_status, "draft", "模型产出只能是草稿");
        assert!(lin.reference_prompt.starts_with("单人正面大头贴，性别：女性，画风：日系赛璐璐"), "{}", lin.reference_prompt);

        // 未审核不能生标准像
        assert!(drama::generate_portrait(&state, &lin.id).await.is_err());
        let mut approved = lin.clone();
        approved.profile_status = "approved".into();
        state.db.update_character_profile(&approved, &now).await.unwrap();

        // ---- 标准像：提交 → 轮询完成并落盘 ----
        let img_id = drama::generate_portrait(&state, &lin.id).await.unwrap();
        let a1 = worker::tick(&state, None).await;
        assert!(a1.iter().any(|a| a.contains("标准像已提交")), "{a1:?}");
        let a2 = worker::tick(&state, None).await;
        assert!(a2.iter().any(|a| a.contains("标准像已落盘")), "{a2:?}");
        let img = state.db.get_character_image(&img_id).await.unwrap();
        assert_eq!(img.size.as_deref(), Some("768x1344"));
        let portrait_path = img.file_path.clone().unwrap();
        assert!(portrait_path.contains("characters"));

        // 手动参考图先挂上，选定标准像后它要排到后面
        state
            .db
            .add_reference("manual1", &scenes[0].id, "style", &portrait_path, "手动画风", &now)
            .await
            .unwrap();

        // ---- 选定 → 只挂到可见的镜，排第一 ----
        let affected = drama::select_portrait(&state, &img_id).await.unwrap();
        assert_eq!(affected, vec![scenes[0].id.clone()], "第二镜林小满只发声，不挂");
        let refs0 = state.db.list_references(&scenes[0].id).await.unwrap();
        assert_eq!(refs0.len(), 2);
        assert_eq!(refs0[0].role, "subject");
        assert_eq!(refs0[0].character_id.as_deref(), Some(lin.id.as_str()));
        assert_eq!(refs0[0].label, "林小满 标准像");
        assert_eq!(refs0[1].id, "manual1");
        assert!(state.db.list_references(&scenes[1].id).await.unwrap().is_empty());

        // ---- 重新生成本集：旧分镜整集替换，标准像自动重挂到新分镜 ----
        drama::begin_episode(&state, &ep_id).await.unwrap();
        drama::run_episode(&state, &ep_id).await;
        let new_scenes = state.db.list_scenes("p1").await.unwrap();
        assert_eq!(new_scenes.len(), 2);
        assert_ne!(new_scenes[0].id, scenes[0].id);
        let refs_new = state.db.list_references(&new_scenes[0].id).await.unwrap();
        assert_eq!(refs_new.len(), 1, "手动参考图随旧分镜删除，标准像重挂");
        assert_eq!(refs_new[0].character_id.as_deref(), Some(lin.id.as_str()));
        assert_eq!(state.db.list_characters("p1").await.unwrap().len(), 2, "重跑不重复建角色");

        // ---- 删除角色：自动参考图随级联删除 ----
        state.db.delete_character(&lin.id).await.unwrap();
        assert!(state.db.list_references(&new_scenes[0].id).await.unwrap().is_empty());
    });
}

#[test]
fn script_requires_ready_plan_and_text_key() {
    let tmp = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let db = Db::open(&tmp.path().join("manju.db")).await.unwrap();
        let state = AppState {
            db,
            data_dir: tmp.path().to_path_buf(),
            settings: Arc::new(tokio::sync::RwLock::new(Settings::default())),
        };
        let now = manju_service::now_iso();
        state.db.create_project("p1", "x", "16:9", &now).await.unwrap();
        let ep = state.db.upsert_episode("e1", "p1", 1, "一", "", "", 60, 2, &now).await.unwrap();
        assert!(drama::begin_episode(&state, &ep).await.unwrap_err().contains("创作方案"));

        // 没配文本 Key：生成失败写进状态，不 panic
        let input = PlanInput { idea: "x".into(), episodes: 1, ..Default::default() };
        drama::begin_plan(&state, "p1", &input).await.unwrap();
        drama::run_plan(&state, "p1", &input).await;
        let plan = state.db.get_plan("p1").await.unwrap().unwrap();
        assert_eq!(plan.status, "failed");
        assert!(plan.error.unwrap_or_default().contains("Key"));
        assert!(drama::begin_plan(&state, "p1", &PlanInput { episodes: 21, ..input }).await.is_err());
    });
}
