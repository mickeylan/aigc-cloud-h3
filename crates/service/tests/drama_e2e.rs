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
 {"title":"推门","content":"林小满推门而入","image_prompt":"写字楼门口，短发女孩","location":"写字楼门口","duration":5,"visible_characters":["林小满"]},
 {"title":"训话","content":"王总拍桌","image_prompt":"办公室，中年男人拍桌","duration":6,"visible_characters":["王总"],"voice_characters":["林小满"],
  "dialogues":[{"character":"王总","speech_type":"dialogue","text":"迟到了！"}]}]}"#;
const PROFILE: &str = r#"{"name":"林小满","role":"女主","gender":"女性","appearance":"22岁青年女性，黑色齐肩短发，杏眼","wardrobe_detail":"白衬衫，黑色西裤，黑色平底鞋"}"#;

const H3_BAD: &str = "[Shot 1] 中年男人拍桌。 [[D1]]";
const H3_REPAIRED: &str = "```\n[Shot 1] A middle-aged man slams his palm on the desk and glares forward. [[D1]]\n```";
const H3_DOOR: &str = "[Shot 1] 林小满 pushes the office door open and steps inside.";
const BLOCKING: &str = r#"{"schema_version":2,"facts":["人物在办公室内"],"suggestions":[],"characters":[{"name":"王总","position":"桌后画面中央","facing":"正对镜头","gaze":"前方","visibility":"半身"}],"camera":"正面","start":"","end":"","summary":"王总坐在桌后"}"#;
const KEYFRAME_BAD: &str = r#"{"rewritten_prompt":"中近景固定平视，林小满站在写字楼门口画面中央，镜头推进到她脸上。","wh_ratio":"9:16"}"#;
const KEYFRAME_OK: &str = r#"{"rewritten_prompt":"请生成一张中近景固定平视的画面，林小满站在写字楼门口画面中央，身体正对摄影机，右手按在玻璃门把上。整体构图是中近景。","wh_ratio":"9:16"}"#;
const BRIEF: &str = r#"{"summary":"A single 6-second shot: a middle-aged man slams the desk and glares forward.","retention":["The man stays behind the desk at frame center for the whole video."]}"#;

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
    start_mock_with(png, SCRIPT)
}

fn start_mock_with(png: Arc<Vec<u8>>, script: &'static str) -> Mock {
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
                    let user = v["messages"][1]["content"].as_str().unwrap_or("").to_string();
                    let answer = if system.contains("MiniMax H3 Ref2VA") {
                        if user.starts_with("Rewrite the draft") {
                            H3_REPAIRED
                        } else if user.contains("王总拍桌") {
                            H3_BAD // 第一稿故意留中文，走修复
                        } else {
                            H3_DOOR
                        }
                    } else if system.contains("影视场面调度助手") {
                        BLOCKING
                    } else if system.contains("MiniMax H3 Ref2V 视频导演") {
                        BRIEF
                    } else if system.starts_with("You are the Qwen-Image-2.1 text-to-image") {
                        // 第一稿带运镜词，走一次重写
                        if user.contains("上一次输出被静止首帧规则拒绝") { KEYFRAME_OK } else { KEYFRAME_BAD }
                    } else if system.contains("JSON 语法修复器") {
                        PLAN
                    } else if system.contains("微短剧编剧") {
                        BAD_PLAN // 第一次故意给坏 JSON，走修复
                    } else if system.contains("漫剧编剧与分镜师") {
                        script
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
        // 存剧本原文；提交视频时才由 H3 编写器编译成英文，台词在 dialogues_json
        assert_eq!(scenes[0].prompt_zh, "林小满推门而入");
        assert_eq!(scenes[1].prompt_zh, "王总拍桌");
        let before = mock.chats.lock().unwrap().len();
        let (req, sent) = worker::build_request(&state, &scenes[1].id).await.unwrap();
        let h3_calls: Vec<String> = mock.chats.lock().unwrap()[before..].to_vec();
        // 站位 → 初稿留中文 → 修复 1 次 → 导演简报；占位符齐全不调台词规划
        assert_eq!(h3_calls.len(), 4, "{h3_calls:?}");
        assert!(h3_calls[0].contains("影视场面调度助手"), "{h3_calls:?}");
        assert!(h3_calls[1].contains("Ref2VA") && h3_calls[2].contains("Ref2VA"), "{h3_calls:?}");
        assert!(h3_calls[3].ends_with("Ref2V "), "导演简报（mock 只记 system 前 20 字）：{h3_calls:?}");
        assert!(sent.contains("summary:\n[reference generation] A single 6-second shot: a middle-aged man slams the desk"), "{sent}");
        assert!(sent.contains("The man stays behind the desk at frame center for the whole video.\n\ndetailed_description:"), "{sent}");
        // 王总没挂标准像：不写中文名也不编 Subject，台词指回这一拍的说话人
        assert!(
            sent.contains("glares forward. The speaker in this beat (S1) says: <d>[Chinese] 迟到了！</d>."),
            "{sent}"
        );
        assert!(sent.contains("detailed_description:\nThe target video uses a cinematic style.\n[Shot 1]"), "{sent}");
        assert!(sent.ends_with("non_diegetic_music:\nN/A"), "{sent}");
        assert!(!sent.contains("王总") && !sent.contains("```"), "{sent}");
        assert!(req.generate_audio, "默认要带音轨");
        let wang = state.db.find_character_by_name("p1", "王总").await.unwrap().expect("自动建草稿");
        assert_eq!(wang.profile_status, "draft");
        let lin = state.db.find_character_by_name("p1", "林小满").await.unwrap().unwrap();
        let cast1 = state.db.list_scene_characters(&scenes[1].id).await.unwrap();
        assert!(cast1.iter().any(|c| c.character_id == lin.id && c.kind == "voice"));

        // 生图优先用剧本的静态画面提示词；本镜有可见角色，不加零人物约束
        let (req, sent) = worker::build_image_request(&state, &scenes[0].id).await.unwrap();
        assert_eq!(sent, "写字楼门口，短发女孩");
        assert_eq!(req.size, manju_core::keyframe::keyframe_size(&state.db.get_project("p1").await.unwrap().aspect_ratio));

        // AI 重新设计画面提示词：第一稿被静止首帧规则拒绝，带原因重写一次，写回 image_prompt
        let before = mock.chats.lock().unwrap().len();
        let designed = drama::redesign_scene_image_prompt(&state, &scenes[0].id).await.unwrap();
        assert_eq!(mock.chats.lock().unwrap().len() - before, 2, "拒绝一次再写一次");
        assert!(designed.starts_with("中近景固定平视的画面，林小满"), "去掉「请生成一张」：{designed}");
        assert_eq!(state.db.get_scene(&scenes[0].id).await.unwrap().image_prompt, designed);
        let (_, sent) = worker::build_image_request(&state, &scenes[0].id).await.unwrap();
        assert_eq!(sent, designed);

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
        // 提交时：编写器写的中文角色名换成 <Subject 1>，标准像只管长相不管白底；没台词就不要人声
        let (_, sent) = worker::build_request(&state, &scenes[0].id).await.unwrap();
        assert!(sent.starts_with("subject_definitions:\n<Subject 1> is the character named 「林小满」"), "{sent}");
        assert!(sent.contains("ignore its plain background"), "{sent}");
        assert!(sent.contains("\n[Shot 1] <Subject 1> pushes the office door open"), "{sent}");
        assert!(sent.contains("<Subject 1> (appears in [Shot 1])"), "{sent}");
        assert!(sent.contains("No dialogue, human voice"), "{sent}");
        // 地点作为剧情第一行交给编写器（实测只顺带一句「街面」时整段拍成了白底棚拍）
        // 候选里存的提示词交给 worker 提交，不再调文本模型
        let cid = worker::create_pending_candidate(&state, &scenes[0].id, &sent).await.unwrap();
        assert_eq!(state.db.get_candidate(&cid).await.unwrap().prompt_sent.as_deref(), Some(sent.as_str()));
        state.db.fail_candidate(&cid, "测试不提交", &now).await.unwrap();

        // ---- 场景空镜：方案没写 locations 时按分镜地点名补建 → 生成 → 选定 → 挂到同名地点的镜 ----
        let locations = drama::sync_locations(&state, "p1").await.unwrap();
        assert_eq!(locations.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), vec!["写字楼门口"]);
        let loc_img = drama::generate_location_image(&state, &locations[0].id).await.unwrap();
        let li = state.db.get_location_image(&loc_img).await.unwrap();
        assert!(li.prompt_sent.as_deref().unwrap().starts_with("【主体类型硬约束】这是无人物的环境场景空镜"), "{:?}", li.prompt_sent);
        let project = state.db.get_project("p1").await.unwrap();
        assert_eq!(li.size.as_deref(), Some(manju_core::asset::location_image_size(&project.aspect_ratio)));
        assert!(drama::select_location_image(&state, &loc_img).await.is_err(), "没落盘不能选");
        let a1 = worker::tick(&state, None).await;
        assert!(a1.iter().any(|a| a.contains("场景空镜已提交")), "{a1:?}");
        let a2 = worker::tick(&state, None).await;
        assert!(a2.iter().any(|a| a.contains("场景空镜已落盘")), "{a2:?}");
        let affected = drama::select_location_image(&state, &loc_img).await.unwrap();
        assert_eq!(affected, vec![scenes[0].id.clone()], "第二镜没写地点，不挂");
        let refs0 = state.db.list_references(&scenes[0].id).await.unwrap();
        assert_eq!(refs0.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), vec!["林小满 标准像", "写字楼门口", "手动画风"]);
        assert_eq!(refs0[1].role, "scene");

        // ---- 重新生成本集：旧分镜整集替换，标准像自动重挂到新分镜 ----
        drama::begin_episode(&state, &ep_id).await.unwrap();
        drama::run_episode(&state, &ep_id).await;
        let new_scenes = state.db.list_scenes("p1").await.unwrap();
        assert_eq!(new_scenes.len(), 2);
        assert_ne!(new_scenes[0].id, scenes[0].id);
        let refs_new = state.db.list_references(&new_scenes[0].id).await.unwrap();
        assert_eq!(refs_new.len(), 2, "手动参考图随旧分镜删除，标准像和场景空镜重挂");
        assert_eq!(refs_new[0].character_id.as_deref(), Some(lin.id.as_str()));
        assert_eq!(refs_new[1].label, "写字楼门口");
        assert_eq!(state.db.list_characters("p1").await.unwrap().len(), 2, "重跑不重复建角色");

        // ---- 删除角色：自动参考图随级联删除，场景空镜不动 ----
        state.db.delete_character(&lin.id).await.unwrap();
        let left = state.db.list_references(&new_scenes[0].id).await.unwrap();
        assert_eq!(left.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), vec!["写字楼门口"]);
    });
}

/// 群体角色：正文只泛指「队伍」的镜也算它出镜；参考图出群像，自动挂上时标成群像。
const GROUP_SCRIPT: &str = r#"{"script":"x","visual_bible":"真人写实","scenes":[
 {"title":"出征","content":"李小虎下令，三马路群众齐声呐喊","duration":8,"visible_characters":["李小虎","三马路群众"]},
 {"title":"对话","content":"两人对视，保留周围队伍蓄势待发的背景","duration":8,"visible_characters":["李小虎"]},
 {"title":"车内","content":"李小虎独自坐在车里","duration":5,"visible_characters":["李小虎"]}]}"#;

#[test]
fn group_character_gets_group_shot_and_implied_scenes() {
    use base64::Engine;
    let tmp = tempfile::tempdir().unwrap();
    let png = base64::engine::general_purpose::STANDARD.decode(TINY_PNG).unwrap();
    let mock = start_mock_with(Arc::new(png), GROUP_SCRIPT);
    let base = format!("http://127.0.0.1:{}", mock.port);
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let db = Db::open(&tmp.path().join("manju.db")).await.unwrap();
        let mut settings = Settings::default();
        settings.qishu_base_url = base.clone();
        settings.qishu_api_key = "mock-key".into();
        settings.text_base_url = base;
        settings.text_api_key = "mock-text-key".into();
        let state = AppState { db, data_dir: tmp.path().to_path_buf(), settings: Arc::new(tokio::sync::RwLock::new(settings)) };
        let now = manju_service::now_iso();
        state.db.create_project("p1", "李小虎", "16:9", &now).await.unwrap();
        state.db.set_plan_json("p1", r#"{"characters":[{"name":"李小虎"}],"episodes":[{"n":1,"title":"一"}]}"#, &now).await.unwrap();
        let ep = state.db.upsert_episode("e1", "p1", 1, "一", "", "", 30, 3, &now).await.unwrap();
        drama::begin_episode(&state, &ep).await.unwrap();
        drama::run_episode(&state, &ep).await;
        assert_eq!(state.db.get_episode(&ep).await.unwrap().status, "ready");
        let scenes = state.db.list_scenes("p1").await.unwrap();
        let crowd = state.db.find_character_by_name("p1", "三马路群众").await.unwrap().expect("自动建群体角色");
        let visible_in = |i: usize| {
            let id = scenes[i].id.clone();
            let crowd_id = crowd.id.clone();
            let db = &state.db;
            async move { db.list_scene_characters(&id).await.unwrap().iter().any(|c| c.character_id == crowd_id && c.kind == "visible") }
        };
        assert!(visible_in(0).await);
        assert!(visible_in(1).await, "正文写了「队伍」：群众也出镜");
        assert!(!visible_in(2).await, "没写人群：不挂");

        // 群像提示词不要求性别，尺寸横版
        let prompt = drama::build_reference_prompt(&state, &crowd.id).await.unwrap();
        assert!(prompt.starts_with("群像参考图，画面中是「三马路群众」里的8到10名普通成员"), "{prompt}");
        let mut approved = state.db.get_character(&crowd.id).await.unwrap();
        approved.profile_status = "approved".into();
        state.db.update_character_profile(&approved, &now).await.unwrap();
        let img = drama::generate_portrait(&state, &crowd.id).await.unwrap();
        assert_eq!(state.db.get_character_image(&img).await.unwrap().size.as_deref(), Some(manju_core::script::GROUP_SIZE));
        worker::tick(&state, None).await;
        worker::tick(&state, None).await;
        let affected = drama::select_portrait(&state, &img).await.unwrap();
        assert_eq!(affected.len(), 2);
        let refs = state.db.list_references(&scenes[1].id).await.unwrap();
        assert_eq!(refs.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), vec!["三马路群众 群像"]);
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
