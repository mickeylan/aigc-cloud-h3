//! 旧仓库「李小虎」第 1 集**真正第一镜**（`scenes.id=199`，场景1：三马路集结，6 秒，无对白）。
//!
//! 数据来自旧仓库 `new-aigc-comfyui-minimax-h3`（只读导出，见 `.local/oldrepo/demo/demo_199.json`）：
//! - 分镜正文、画面提示词、旧仓库同镜英文成片提示词（留档对照，不提交）；
//! - 角色档案（旧库 characters 17–26；李小虎 / 魏景龙 / 大憨 用 demo.json 里核对过的版本）；
//! - 素材（`.local/oldrepo/demo/199/`）：李小虎 / 魏景龙 / 三毛 / 刘大龙 / 陈峰 / 亮子 / 大憨 的旧四视图、
//!   三马路群众挑选过的群像、三马路街面空镜、旧关键帧 `keyframe_199.png`（`SHOT199_KEYFRAME=1` 才挂）。
//!
//! 与旧仓库同镜的已知差别：
//! - 旧仓库那版把金虎（本镜只是被提及）也挂成 `<Picture 7>`，且把关键帧挂成 `<Picture 9>`；
//!   本仓库规则只给 visible 角色挂图，所以这里挂 8 名出镜角色 + 场景空镜（+ 可选关键帧）。
//!   因此旧英文提示词的 `<Picture>` 编号对不上，只留档不逐字提交；英文稿由当前 H3 编写器按实际编号重写。
//! - 三马路群众按用户选定用旧库角色四视图（char_sheet_26，与 `.local/oldrepo/demo/三马路群众.jpg` 字节一致），
//!   标签写「四视图」，不再用后来挑的 11 人群像。
//!
//! 每次组装都会把每张图的源文件、落盘文件、实际提交 data URI 的 SHA-256 与 `<Picture>/<Subject>`
//! 绑定写入运行目录的 `bindings.json`；任何一张图复制后字节变化、发送图与落盘图不一致、
//! Subject 与 Picture 编号串位，测试都直接失败。
//!
//! 栖枢请求体上限实测：9 张原图一起提交（base64 约 26 MB）返回 413。所以运行目录里落的是
//! 长边 1600 的 JPEG 代理（源图不动，不生成新素材），`bindings.json` 同时记源图与实际发送图的
//! SHA-256，可以核对没有换图；代理只是为了过请求体上限。
//!
//! ```text
//! cargo test -p manju_service --test live_oldrepo_199_e2e oldrepo_199_setup   # 不花钱：只校验本地数据与挂图编号
//! cargo test -p manju_service --test live_oldrepo_199_e2e -- --ignored --nocapture   # 真出片
//! SHOT199_DRY_RUN=1 cargo test ...   # 只组装/打印提示词，不提交、不花钱出片
//! SHOT199_KEYFRAME=1 cargo test ...  # 只在 setup 里验证 10 张；live 会被 assert 拦住（本次规则不挂关键帧）
//! ```

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use manju_service::state::{AppState, Settings};
use manju_service::worker;
use schema::models::{CandidateStatus, Character, ReferenceRole, SceneDraft};
use schema::Db;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().and_then(|p| p.parent()).unwrap().to_path_buf()
}

fn demo_dir() -> PathBuf {
    repo_root().join(".local").join("oldrepo").join("demo")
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
struct Demo199 {
    style: String,
    scenes: Vec<Demo199Scene>,
    characters: Vec<Demo199Character>,
    locations: Vec<Demo199Location>,
    images: Demo199Images,
}

#[derive(serde::Deserialize)]
struct Demo199Images {
    /// 角色名 → 文件（相对 `.local/oldrepo/demo/`）。
    characters: HashMap<String, String>,
    location: String,
    keyframe: String,
}

#[derive(serde::Deserialize)]
struct Demo199Location {
    name: String,
    description: String,
}

#[derive(serde::Deserialize)]
struct Demo199Scene {
    old_id: i64,
    title: String,
    duration: i64,
    location: String,
    visible: Vec<String>,
    content: String,
    dialogues: Vec<serde_json::Value>,
    #[serde(default)]
    props: Vec<String>,
    #[serde(default)]
    image_prompt: String,
    /// 旧仓库同镜的英文成片提示词：只留档对照，编号与本仓库挂图不一致，不提交。
    #[serde(default)]
    old_video_full_prompt: String,
}

#[derive(serde::Deserialize)]
struct Demo199Character {
    name: String,
    gender: String,
    appearance: String,
    wardrobe: String,
}

impl Demo199 {
    fn load() -> Self {
        let path = demo_dir().join("demo_199.json");
        serde_json::from_str(&std::fs::read_to_string(&path).expect("缺 demo_199.json"))
            .unwrap_or_else(|e| panic!("{} 解析失败：{e}", path.display()))
    }

    fn scene(&self) -> &Demo199Scene {
        self.scenes.first().expect("demo_199.json 没有分镜")
    }

    fn locations_desc(&self, name: &str) -> String {
        self.locations.iter().find(|l| l.name == name).map(|l| l.description.clone()).unwrap_or_default()
    }

    fn image_path(&self, rel: &str) -> PathBuf {
        let p = demo_dir().join(rel);
        assert!(p.exists(), "缺素材 {}", p.display());
        p
    }
}

/// 不花钱的前置校验：本地数据、挂图顺序（即 `<Picture N>` 编号）、时长与无对白。
#[test]
fn oldrepo_199_setup() {
    let demo = Demo199::load();
    let scene = demo.scene();
    assert_eq!(scene.old_id, 199, "只认旧仓库 199 镜");
    assert_eq!(scene.title, "场景1：三马路集结");
    assert_eq!(scene.duration, 6, "旧镜 199 是 6 秒");
    assert!(scene.dialogues.is_empty(), "旧镜 199 无对白");
    assert_eq!(scene.location, "三马路街面");
    assert!(scene.content.contains("一百多名三马路群众集结在街面"), "正文应是旧库 199 原文（仅两处绰号按名字/挂图角色改写）");
    assert!(!scene.content.contains("四大金刚") && !scene.content.contains("核心兄弟"), "绰号留着会被 H3 编写器原样写成中文");
    assert_eq!(
        scene.visible,
        ["李小虎", "魏景龙", "三毛", "刘大龙", "陈峰", "亮子", "大憨", "三马路群众"],
        "出镜名单取旧库 visible_characters，顺序即 <Subject N>"
    );

    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let state = open_state(&rt, dir.path(), String::new(), String::new());
    let labels = prepare_shot(&rt, &state, &demo, dir.path(), false);

    let expected: Vec<String> = ["李小虎", "魏景龙", "三毛", "刘大龙", "陈峰", "亮子", "大憨"]
        .iter()
        .map(|n| format!("{n} 四视图"))
        .chain(["三马路群众 四视图".to_string(), "三马路街面".to_string()])
        .collect();
    assert_eq!(labels, expected, "参考图顺序：角色四视图/群像（出场顺序）→ 场景空镜");
    rt.block_on(async {
        let refs = state.db.list_references("s199").await.unwrap();
        assert_eq!(refs.len(), 9);
        assert!(refs[..8].iter().all(|r| r.role() == ReferenceRole::Subject));
        assert_eq!(refs[8].role(), ReferenceRole::Scene);
        assert!(refs[..8].iter().all(|r| r.character_id.is_some()));
        assert_eq!(state.db.list_scene_characters("s199").await.unwrap().len(), 8);
        let scene = state.db.get_scene("s199").await.unwrap();
        assert_eq!(scene.duration_secs, 6);
        assert_eq!(scene.dialogues_json, "[]");
        assert_eq!(scene.prompt_zh, demo.scene().content);
    });

    // 关键帧可选：挂上后压尾，仍然是 10 张
    let dir2 = tempfile::tempdir().unwrap();
    let state2 = open_state(&rt, dir2.path(), String::new(), String::new());
    let with_keyframe = prepare_shot(&rt, &state2, &demo, dir2.path(), true);
    assert_eq!(with_keyframe.len(), 10);
    assert_eq!(with_keyframe.last().unwrap(), "分镜画面关键帧");
}

/// 只组装并打印英文提示词：验证 H3 编写器、挂图编号、无对白音轨段。**不提交视频**（只花文本模型 token）。
#[test]
#[ignore = "会调用文本模型（不提交视频、不花视频钱），要显式加 --ignored 才跑"]
fn live_oldrepo_199_prompt() {
    let with_keyframe = std::env::var("SHOT199_KEYFRAME").is_ok_and(|v| v.trim() == "1");
    let (rt, state, run_dir, demo) = start_run(with_keyframe, None);
    let (_, labels) = build_prompt(&rt, &state, &demo, &run_dir, with_keyframe);
    println!(
        "只组装提示词，未提交视频：{} 张参考图 {labels:?}，运行目录 {}",
        labels.len(),
        run_dir.display()
    );
}

#[test]
#[ignore = "会真的花钱并等 5–10 分钟，要显式加 --ignored 才跑"]
fn live_oldrepo_199_video() {
    let key = read_var("QISHU_API_KEY").expect("没有 QISHU_API_KEY");
    let with_keyframe = std::env::var("SHOT199_KEYFRAME").is_ok_and(|v| v.trim() == "1");
    let (rt, state, run_dir, demo) = start_run(with_keyframe, Some(key));
    let t0 = std::time::Instant::now();
    let (sent, _) = build_prompt(&rt, &state, &demo, &run_dir, with_keyframe);

    // ---- 出片 ----
    submit_and_collect(&rt, &state, t0, &sent);
}

/// 重投一个已经组装好提示词的运行目录（只用于栖枢 502 这类瞬时失败，不重写提示词、不多花文本 token）。
#[test]
#[ignore = "重投已有运行目录；要设 SHOT199_RUN_DIR"]
fn live_oldrepo_199_resubmit() {
    let run_dir = std::env::var("SHOT199_RUN_DIR").map(PathBuf::from).unwrap_or_else(|_| {
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(repo_root().join(".local").join("demo_run"))
            .unwrap()
            .filter_map(|e| {
                let p = e.unwrap().path();
                (p.is_dir() && p.join("prompt_sent.txt").exists()).then_some(p)
            })
            .collect();
        dirs.sort();
        dirs.pop().expect("没有带 prompt_sent.txt 的运行目录")
    });
    let sent = std::fs::read_to_string(run_dir.join("prompt_sent.txt")).expect("运行目录缺 prompt_sent.txt");
    let key = read_var("QISHU_API_KEY").expect("没有 QISHU_API_KEY");
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let state = open_state(&rt, &run_dir, key, String::new());
    println!("重投运行目录 {}（{} 字提示词）", run_dir.display(), sent.chars().count());
    submit_and_collect(&rt, &state, std::time::Instant::now(), &sent);
}

fn submit_and_collect(rt: &tokio::runtime::Runtime, state: &AppState, t0: std::time::Instant, sent: &str) {
    let candidate = rt.block_on(worker::create_pending_candidate(state, "s199", sent)).unwrap();
    wait(rt, state, t0, "视频", || {
        rt.block_on(async {
            let c = state.db.get_candidate(&candidate).await.unwrap();
            assert!(!matches!(c.status(), CandidateStatus::Failed | CandidateStatus::Cancelled), "视频失败：{:?}", c.error);
            c.status() == CandidateStatus::Completed
        })
    });
    rt.block_on(async {
        state.db.select_candidate(&candidate, &manju_service::now_iso()).await.unwrap();
    });
    let c = rt.block_on(state.db.get_candidate(&candidate)).unwrap();
    let path = PathBuf::from(c.file_path.clone().expect("成片没落盘"));
    let info = manju_core::probe(&path).unwrap();
    println!("{} {:.2} 秒 {}x{} 音轨 {}", path.display(), info.duration, info.width, info.height, info.has_audio);
    assert!(info.duration > 0.0 && path.metadata().unwrap().len() > 0, "成片为空");
    let out = repo_root().join(".local").join("live_199.mp4");
    std::fs::copy(&path, &out).unwrap();
    println!(
        "第一镜 199：{:.2} 秒 {}x{}，总耗时 {:.0} 秒 → {}",
        info.duration,
        info.width,
        info.height,
        t0.elapsed().as_secs_f64(),
        out.display()
    );
}

/// 建本次运行目录与状态。`qishu_key` 为 `None` 时只跑文本模型（组装提示词）。
fn start_run(
    with_keyframe: bool,
    qishu_key: Option<String>,
) -> (tokio::runtime::Runtime, AppState, PathBuf, Demo199) {
    let demo = Demo199::load();
    let scene = demo.scene();
    println!(
        "旧镜 199：{}（{} 秒，{}，{} 名出镜人员，对白 {} 句；关键帧 {}）",
        scene.title,
        scene.duration,
        scene.location,
        scene.visible.len(),
        scene.dialogues.len(),
        if with_keyframe { "挂" } else { "不挂" }
    );
    println!(
        "旧仓库同镜英文提示词留档 {} 字（不提交：其 Picture 编号含金虎与图 9 关键帧，与本镜实际挂图不一致）",
        scene.old_video_full_prompt.chars().count()
    );
    let run_dir = repo_root()
        .join(".local")
        .join("demo_run")
        .join(format!("199-{}", chrono::Local::now().format("%Y%m%d-%H%M%S")));
    std::fs::create_dir_all(&run_dir).unwrap();
    println!("运行目录：{}", run_dir.display());
    let text_key = read_var("MINIMAX_API_KEY").expect("没有 MINIMAX_API_KEY（H3 提示词要用）");
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let state = open_state(&rt, &run_dir, qishu_key.unwrap_or_default(), text_key);
    (rt, state, run_dir, demo)
}

/// 挂图 + 调当前 H3 编写器组装提示词，校验请求与无对白契约。返回（提交稿，参考图标签）。
fn build_prompt(
    rt: &tokio::runtime::Runtime,
    state: &AppState,
    demo: &Demo199,
    run_dir: &std::path::Path,
    with_keyframe: bool,
) -> (String, Vec<String>) {
    let labels = prepare_shot(rt, state, demo, run_dir, with_keyframe);
    let (request, sent) = rt.block_on(worker::build_request(state, "s199")).unwrap();
    assert_eq!(request.duration_secs, 6, "请求时长应为 6 秒");
    assert_eq!(request.aspect_ratio, "16:9");
    assert!(request.generate_audio, "无对白也要环境声：成片自带音轨");
    assert_eq!(request.references.len(), labels.len(), "references 与 <Picture N> 一一对应");
    assert!(sent.contains("detailed_description:\n") && sent.contains("[Shot 1]"), "{sent}");
    assert!(!sent.contains("<d>"), "无对白镜不得出现台词标签：{sent}");
    assert!(sent.contains("No dialogue, human voice"), "无对白要在音轨段写明：{sent}");
    let evidence = rt.block_on(write_binding_evidence(state, demo, run_dir, &request, &sent, &labels, with_keyframe));
    println!("\n==== s199（{} 秒，{} 张参考图）====\n参考图：{labels:?}\n{sent}", request.duration_secs, labels.len());
    assert_eq!(evidence["pictures"].as_array().unwrap().len(), labels.len());
    (sent, labels)
}

/// 建项目 / 角色 / 唯一分镜，导入旧素材并挂图。返回参考图标签顺序（即 `<Picture N>` 顺序）。
fn prepare_shot(
    rt: &tokio::runtime::Runtime,
    state: &AppState,
    demo: &Demo199,
    run_dir: &std::path::Path,
    with_keyframe: bool,
) -> Vec<String> {
    let scene = demo.scene();
    let now = manju_service::now_iso();
    rt.block_on(async {
        state.db.create_project("p1", "李小虎", "16:9", &now).await.unwrap();
        for name in &scene.visible {
            let c = demo.characters.iter().find(|c| &c.name == name);
            let ch = Character {
                id: name.clone(),
                project_id: "p1".into(),
                name: name.clone(),
                gender: c.map(|c| c.gender.clone()).unwrap_or_default(),
                appearance: c.map(|c| c.appearance.clone()).unwrap_or_default(),
                wardrobe_detail: c.map(|c| c.wardrobe.clone()).unwrap_or_default(),
                profile_status: "approved".into(),
                ..Default::default()
            };
            state.db.create_character(&ch, &now).await.unwrap();
        }
        let ep = state.db.upsert_episode("e1", "p1", 1, "第1集", "", "", 30, 3, &now).await.unwrap();
        let draft = SceneDraft {
            id: "s199".into(),
            title: scene.title.clone(),
            prompt_zh: scene.content.clone(),
            image_prompt: scene.image_prompt.clone(),
            duration_secs: scene.duration,
            location: scene.location.clone(),
            props_json: serde_json::to_string(&scene.props).unwrap(),
            dialogues_json: "[]".into(),
            cast: scene.visible.iter().map(|n| (n.clone(), "visible".to_string())).collect(),
        };
        state.db.replace_episode_scenes(&ep, "", &demo.style, &[draft], &now).await.unwrap();
    });

    rt.block_on(async {
        let dir = run_dir.join("projects").join("p1").join("characters");
        std::fs::create_dir_all(&dir).unwrap();
        for name in &scene.visible {
            let src = demo.image_path(demo.images.characters.get(name).expect("角色缺图片映射"));
            let dest = dir.join(format!("old_199_{name}.jpg"));
            stage_proxy(&src, &dest);
            let id = format!("old_199_{name}");
            let (prompt, label) = if name == "三马路群众" {
                // 用户选定：旧库角色四视图（char_sheet_26）。标签写「四视图」，H3 编写器会照实描述。
                ("旧仓库角色四视图（三马路群众）", format!("{name} 四视图"))
            } else if manju_core::script::is_group_name(name) {
                ("人工挑选的群像", format!("{name} 群像"))
            } else {
                ("旧仓库四视图", format!("{name} 四视图"))
            };
            state.db.create_character_image(&id, name, "import", prompt, "", "high", &now).await.unwrap();
            state.db.complete_character_image(&id, &dest.to_string_lossy(), 0, 0, &now).await.unwrap();
            // 不走 select_portrait：那条路把图一律标成「标准像」，四视图 / 群像要如实标
            state.db.select_character_image(&id, &now).await.unwrap();
            let affected = state
                .db
                .sync_character_references(name, Some(&dest.to_string_lossy()), &label, &now)
                .await
                .unwrap();
            println!("{label}：{} → 挂到 {affected:?}", dest.display());
        }

        let loc = state.db.upsert_location("p1", &scene.location, &demo.locations_desc(&scene.location), &now).await.unwrap();
        let src = demo.image_path(&demo.images.location);
        let dest = run_dir.join("projects").join("p1").join("locations").join("old_199_location.jpg");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        stage_proxy(&src, &dest);
        state
            .db
            .create_location_image("old_199_location", &loc.id, "import", "旧仓库场景图", "1344x768", "high", &now)
            .await
            .unwrap();
        state.db.complete_location_image("old_199_location", &dest.to_string_lossy(), 0, 0, &now).await.unwrap();
        let affected = manju_service::drama::select_location_image(&state, "old_199_location").await.unwrap();
        println!("场景空镜「{}」：{} → 挂到 {affected:?}", scene.location, dest.display());

        if with_keyframe {
            let kf = demo.image_path(&demo.images.keyframe);
            let dest = run_dir.join("projects").join("p1").join("images").join("old_199_keyframe.jpg");
            std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
            stage_proxy(&kf, &dest);
            state
                .db
                .add_reference("old_199_keyframe", "s199", "scene", &dest.to_string_lossy(), "分镜画面关键帧", &now)
                .await
                .unwrap();
            println!("旧关键帧：{}（编号压尾）", dest.display());
        }
    });

    rt.block_on(async {
        state.db.list_references("s199").await.unwrap().into_iter().map(|r| r.label).collect()
    })
}

/// 记录每张参考图的源文件、落盘文件、实际提交 data URI 的 SHA-256，以及 `<Picture>/<Subject>` 绑定。
/// 任何一张图在复制或编码时被改动/串位，这里直接失败。
async fn write_binding_evidence(
    state: &AppState,
    demo: &Demo199,
    run_dir: &std::path::Path,
    request: &qishu_client::VideoRequest,
    sent: &str,
    labels: &[String],
    with_keyframe: bool,
) -> serde_json::Value {
    assert!(!with_keyframe, "用户本次明确不挂关键帧；不要设 SHOT199_KEYFRAME=1");
    let refs = state.db.list_references("s199").await.unwrap();
    assert_eq!(refs.len(), labels.len(), "数据库参考图与挂图标签数量不一致");
    assert_eq!(request.references.len(), labels.len(), "提交请求与挂图数量不一致");
    assert_eq!(refs.len(), 9, "本镜固定 9 张：7 名角色 + 三马路群众四视图 + 三马路街面");

    let mut subject_count = 0usize;
    let mut pictures = Vec::new();
    for (i, (r, req)) in refs.iter().zip(&request.references).enumerate() {
        let picture = i + 1;
        let staged = PathBuf::from(&r.file_path);
        let source = match &r.character_id {
            Some(cid) => demo.image_path(demo.images.characters.get(cid).expect("角色缺图片映射")),
            None if r.role() == ReferenceRole::Scene && r.label.contains("关键帧") => {
                demo.image_path(&demo.images.keyframe)
            }
            None if r.role() == ReferenceRole::Scene => demo.image_path(&demo.images.location),
            None => panic!("无法判断第 {picture} 张参考图的来源：{}", r.label),
        };
        let src = std::fs::read(&source).unwrap();
        let dst = std::fs::read(&staged).unwrap();
        let sent_bytes = decode_data_uri(&req.asset.data_uri);
        let source_sha = sha256_hex(&src);
        let staged_sha = sha256_hex(&dst);
        let sent_sha = sha256_hex(&sent_bytes);
        assert_eq!(staged_sha, sent_sha, "第 {picture} 张实际发送的图与落盘代理不一致：{}", staged.display());
        assert_eq!(req.reference_type, "image");
        let want_role = match r.role() {
            ReferenceRole::Subject => "subject",
            ReferenceRole::Scene => "scene",
            ReferenceRole::Style => "style",
            ReferenceRole::StartFrame => "start_frame",
        };
        assert_eq!(req.role, want_role, "第 {picture} 张的 role 串了");
        let subject_index = if r.role() == ReferenceRole::Subject {
            subject_count += 1;
            let n = subject_count;
            let needle = format!("<Subject {n}>");
            let line = sent
                .lines()
                .find(|l| l.starts_with(&needle))
                .unwrap_or_else(|| panic!("提示词缺 {needle}"));
            assert!(line.contains(&format!("<Picture {picture}>")), "Subject {n} 没绑到 Picture {picture}：{line}");
            Some(n)
        } else {
            None
        };
        pictures.push(serde_json::json!({
            "picture": picture,
            "subject": subject_index,
            "label": r.label,
            "character_id": r.character_id,
            "location_id": r.location_id,
            "role": req.role,
            "source": source.to_string_lossy(),
            "staged": staged.to_string_lossy(),
            "bytes": dst.len(),
            "source_bytes": src.len(),
            "source_sha256": source_sha,
            "staged_sha256": staged_sha,
            "sent_data_uri_sha256": sent_sha,
            "sent_matches_staged": staged_sha == sent_sha,
            "proxy_reencoded": source_sha != staged_sha,
        }));
    }
    assert_eq!(subject_count, 8, "应恰好 8 个 Subject");
    assert!(sent.contains("<Picture 9>"), "场景空镜应压尾为 Picture 9");
    assert!(!sent.contains("<Subject 9>") && !sent.contains("<Picture 10>"), "出现越界编号");
    assert!(!sent.contains("关键帧"), "提示词不应出现关键帧");
    let sent_refs_bytes: usize = request.references.iter().map(|r| r.asset.data_uri.len()).sum();
    println!("参考图 base64 合计 {:.2} MB（栖枢 413 上限内）", sent_refs_bytes as f64 / 1_000_000.0);
    assert!(sent_refs_bytes < 12_000_000, "参考图总大小 {sent_refs_bytes} 字节，仍可能被栖枢 413");

    let definitions: Vec<&str> = sent
        .lines()
        .skip_while(|l| !l.starts_with("subject_definitions:"))
        .skip(1)
        .take_while(|l| !l.trim().is_empty())
        .collect();
    assert_eq!(definitions.len(), 9, "定义行应为 8 个 Subject + 1 个场景");

    let value = serde_json::json!({
        "scene": "s199",
        "old_scene_id": 199,
        "duration_secs": request.duration_secs,
        "aspect_ratio": request.aspect_ratio,
        "generate_audio": request.generate_audio,
        "keyframe_attached": with_keyframe,
        "labels_in_order": labels,
        "pictures": pictures,
        "subject_definitions": definitions,
    });
    let path = run_dir.join("bindings.json");
    std::fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();
    std::fs::write(run_dir.join("prompt_sent.txt"), sent).unwrap();
    println!("绑定证据：{}", path.display());
    println!(
        "{}",
        pictures
            .iter()
            .map(|p| format!(
                "Picture {} / Subject {}  {}  源 {}… 实发 {}…",
                p["picture"],
                p["subject"],
                p["label"],
                &p["source_sha256"].as_str().unwrap()[..16],
                &p["sent_data_uri_sha256"].as_str().unwrap()[..16]
            ))        .collect::<Vec<_>>()
            .join("\n")
    );
    value
}

fn stage_proxy(src: &std::path::Path, dest: &std::path::Path) {
    let out = std::process::Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-i"])
        .arg(src)
        .args(["-vf", "scale='min(1600,iw)':-2:flags=lanczos", "-q:v", "3"])
        .arg(dest)
        .output()
        .expect("找不到 ffmpeg（参考图代理要用）");
    assert!(
        out.status.success(),
        "压缩参考图失败：{}：{}",
        src.display(),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn decode_data_uri(uri: &str) -> Vec<u8> {
    use base64::Engine;
    let (_, b64) = uri.split_once(',').expect("data URI 缺逗号");
    base64::engine::general_purpose::STANDARD.decode(b64).expect("data URI base64 解码失败")
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

fn open_state(rt: &tokio::runtime::Runtime, run_dir: &std::path::Path, key: String, text_key: String) -> AppState {
    let db = rt.block_on(Db::open(&run_dir.join("manju.db"))).unwrap();
    let mut settings = Settings::default();
    settings.qishu_api_key = key;
    settings.text_api_key = text_key;
    if let Some(b) = read_var("MINIMAX_BASE_URL") {
        settings.text_base_url = b;
    }
    if let Some(m) = read_var("MINIMAX_MODEL") {
        settings.text_model = m;
    }
    settings.poll_interval_secs = 3;
    AppState { db, data_dir: run_dir.to_path_buf(), settings: Arc::new(tokio::sync::RwLock::new(settings)) }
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