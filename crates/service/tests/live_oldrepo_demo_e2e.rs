//! 用旧仓库真实数据跑一遍完整链路（**默认不跑**，要显式加 `--ignored`，会真的花钱）。
//!
//! 数据来自旧仓库「李小虎」第 1 集前 3 镜（`.local/oldrepo/demo/demo.json`，由旧库只读导出）：
//! 角色档案 → 角色图（李小虎用旧仓库标准像，魏景龙 / 大憨 / 三马路群众用旧仓库四视图，
//! 都从 `.local/oldrepo/demo/` 读；旧仓库 200–202 镜挂的就是这几张）→ 挂到可见的镜
//! → 场景空镜：按旧仓库 asset 62 的描述现生成，选定后自动挂到同名地点的镜
//! → 关键帧（`DEMO_KEYFRAME=1` 才做）：MiniMax 按旧仓库无参考图静止首帧链设计画面提示词，栖枢纯文生图，作关键帧参考。
//!   默认不做：纯文生图关键帧锁不住群众服装和街景，视频又照抄关键帧，挂上反而把四视图和空镜盖掉
//! → 提交前由 MiniMax 按旧仓库「H3 视觉编写器」写英文提示词 → 3 镜并发出片 → 合成一条。
//! `DEMO_OLD_IMAGES=1` 则不现生成，直接导入旧仓库的场景图和关键帧（`.local/oldrepo/demo/`）。
//! 群体角色（三马路群众）：旧仓库四视图只画了一个人，视频会把他复制一百多份。先跑 `live_group_candidates`
//! 出几张群像人工挑，再用 `DEMO_GROUP_IMAGE=<挑中的文件>` 跑全片；不给就仍用旧四视图。
//! 分镜出镜名单和应用里一样补群体角色：正文泛指「队伍」的镜也挂群像。
//! `DEMO_JSON=demo_fixed.json` 读人工改过的副本（大憨夹克按四视图、地点描述去掉招牌字样），原导出不动。
//! 成片存到 `.local/live_oldrepo_demo.mp4` 人工看；运行目录留在 `.local/demo_run/` 方便排查。
//!
//! ```text
//! cargo test -p manju_service --test live_oldrepo_demo_e2e -- --ignored --nocapture
//! DEMO_SCENES=1 cargo test ...   # 只跑第 1 镜（逗号分隔，从 1 开始）
//! ```

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use manju_core::script::Dialogue;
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
    /// 旧仓库地点资产（asset 62）
    #[serde(default)]
    locations: Vec<DemoLocation>,
}

#[derive(serde::Deserialize)]
struct DemoLocation {
    name: String,
    description: String,
}

#[derive(serde::Deserialize)]
struct DemoScene {
    old_id: i64,
    title: String,
    duration: i64,
    #[serde(default)]
    location: String,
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

/// 读演示数据；`DEMO_JSON` 可换成人工改过的副本（如 `demo_fixed.json`），原导出的 `demo.json` 不动。
fn load_demo() -> Demo {
    let dir = repo_root().join(".local").join("oldrepo").join("demo");
    let file = std::env::var("DEMO_JSON").ok().filter(|v| !v.trim().is_empty()).unwrap_or_else(|| "demo.json".into());
    let path = dir.join(file.trim());
    println!("演示数据：{}", path.display());
    serde_json::from_str(&std::fs::read_to_string(&path).expect("先导出 demo.json")).unwrap()
}

#[test]
#[ignore = "会真的花钱并等 10–20 分钟，要显式加 --ignored 才跑"]
fn live_oldrepo_demo_three_shots() {
    let key = read_var("QISHU_API_KEY").expect("没有 QISHU_API_KEY");
    let text_key = read_var("MINIMAX_API_KEY").expect("没有 MINIMAX_API_KEY（H3 提示词要用）");
    let local = repo_root().join(".local");
    let mut demo = load_demo();
    if let Some(pick) = std::env::var("DEMO_SCENES").ok().filter(|v| !v.trim().is_empty()) {
        let pick: Vec<usize> = pick.split(',').map(|n| n.trim().parse().expect("DEMO_SCENES 写序号")).collect();
        demo.scenes = demo.scenes.into_iter().enumerate().filter(|(i, _)| pick.contains(&(i + 1))).map(|(_, s)| s).collect();
        // 只给这几镜里出镜的人生标准像
        let visible: Vec<String> = demo.scenes.iter().flat_map(|s| s.visible.clone()).collect();
        demo.characters.retain(|c| visible.contains(&c.name));
    }
    assert!(!demo.scenes.is_empty(), "DEMO_SCENES 没选中任何镜");
    let demo_dir = local.join("oldrepo").join("demo");
    let old_portrait = demo_dir.join("李小虎.jpg");
    // 旧仓库 characters.sheet（char 18 / 25 / 26），只读拷到 .local
    let old_sheets = [("魏景龙", "魏景龙.png"), ("大憨", "大憨.png"), ("三马路群众", "三马路群众.jpg")];
    // 出镜但 demo.json 没档案的人（三马路群众）也要建角色，才挂得上图
    let mut cast_names: Vec<String> = demo.characters.iter().map(|c| c.name.clone()).collect();
    for n in demo.scenes.iter().flat_map(|s| s.visible.iter()) {
        if !cast_names.contains(n) {
            cast_names.push(n.clone());
        }
    }
    // 同 `drama::generate_episode`：正文泛指人群的镜也算群体角色出镜
    let groups: Vec<String> = cast_names.iter().filter(|n| manju_core::script::is_group_name(n)).cloned().collect();
    for s in &mut demo.scenes {
        let implied = manju_core::script::implied_groups(&s.content, &s.visible, &groups);
        s.visible.extend(implied);
    }
    let group_image = std::env::var("DEMO_GROUP_IMAGE").ok().filter(|v| !v.trim().is_empty()).map(|v| {
        let p = PathBuf::from(v.trim());
        let p = if p.is_absolute() { p } else { repo_root().join(p) };
        assert!(p.exists(), "DEMO_GROUP_IMAGE 不存在：{}", p.display());
        p
    });

    let run_dir = local.join("demo_run").join(chrono::Local::now().format("%Y%m%d-%H%M%S").to_string());
    std::fs::create_dir_all(&run_dir).unwrap();
    println!("运行目录：{}", run_dir.display());

    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let state = open_state(&rt, &run_dir, key, text_key);
    let now = manju_service::now_iso();
    let t0 = std::time::Instant::now();

    // ---- 项目 / 角色 / 分镜 ----
    let scene_ids: Vec<String> = rt.block_on(async {
        state.db.create_project("p1", "李小虎", "16:9", &now).await.unwrap();
        for name in &cast_names {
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
        let ep = state.db.upsert_episode("e1", "p1", 1, "夺桥", "", "", 30, 3, &now).await.unwrap();
        let drafts: Vec<SceneDraft> = demo
            .scenes
            .iter()
            .enumerate()
            .map(|(i, s)| SceneDraft {
                id: format!("s{}", i + 1),
                title: s.title.clone(),
                prompt_zh: s.content.clone(),
                duration_secs: s.duration.clamp(4, 15),
                location: s.location.clone(),
                dialogues_json: serde_json::to_string(&s.dialogues).unwrap(),
                props_json: "[]".into(),
                cast: s.visible.iter().map(|n| (n.clone(), "visible".to_string())).collect(),
                ..Default::default()
            })
            .collect();
        state.db.replace_episode_scenes(&ep, "", &demo.style, &drafts, &now).await.unwrap();
        drafts.into_iter().map(|d| d.id).collect()
    });

    // ---- 角色图：旧仓库有的直接导入，没有的才现生成标准像 ----
    let mut portraits: Vec<(String, String)> = Vec::new();
    rt.block_on(async {
        let dir = run_dir.join("projects").join("p1").join("characters");
        std::fs::create_dir_all(&dir).unwrap();
        for name in &cast_names {
            let sheet = old_sheets.iter().find(|(n, _)| n == name).map(|(_, f)| *f);
            if let Some(src) = group_image.as_ref().filter(|_| manju_core::script::is_group_name(name)) {
                let dest = dir.join(format!("group_{name}.png"));
                std::fs::copy(src, &dest).unwrap();
                let id = format!("group_{name}");
                state.db.create_character_image(&id, name, "import", "人工挑选的群像", "", "high", &now).await.unwrap();
                state.db.complete_character_image(&id, &dest.to_string_lossy(), 0, 0, &now).await.unwrap();
                let affected = drama::select_portrait(&state, &id).await.unwrap();
                println!("{name} 群像：{} → 挂到 {affected:?}", dest.display());
            } else if name == "李小虎" {
                let dest = dir.join("old_lixiaohu.jpg");
                std::fs::copy(&old_portrait, &dest).unwrap();
                let id = "old_lixiaohu".to_string();
                state.db.create_character_image(&id, name, "import", "旧仓库标准像", "768x1364", "high", &now).await.unwrap();
                state.db.complete_character_image(&id, &dest.to_string_lossy(), 768, 1364, &now).await.unwrap();
                portraits.push((name.clone(), id));
            } else if let Some(file) = sheet {
                let src = demo_dir.join(file);
                assert!(src.exists(), "缺旧仓库四视图 {}", src.display());
                let dest = dir.join(format!("old_sheet_{file}"));
                std::fs::copy(&src, &dest).unwrap();
                let id = format!("old_sheet_{name}");
                state.db.create_character_image(&id, name, "import", "旧仓库四视图", "", "high", &now).await.unwrap();
                state.db.complete_character_image(&id, &dest.to_string_lossy(), 0, 0, &now).await.unwrap();
                // 不走 select_portrait：那条路把图一律标成「标准像」，四视图得如实标成四视图
                state.db.select_character_image(&id, &now).await.unwrap();
                let affected = state
                    .db
                    .sync_character_references(name, Some(&dest.to_string_lossy()), &format!("{name} 四视图"), &now)
                    .await
                    .unwrap();
                println!("{name} 四视图：{} → 挂到 {affected:?}", dest.display());
            } else {
                let prompt = drama::build_reference_prompt(&state, name).await.unwrap();
                println!("{name} 标准像提示词：{prompt}");
                let id = drama::generate_portrait(&state, name).await.unwrap();
                portraits.push((name.clone(), id));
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
    if std::env::var("DEMO_OLD_IMAGES").is_ok_and(|v| v.trim() == "1") {
        import_old_images(&rt, &state, &demo, &scene_ids, &demo_dir);
    } else {
        generate_images(&rt, &state, &demo, &scene_ids, t0);
    }

    // ---- 3 镜并发出片 ----
    let mut candidates = Vec::new();
    rt.block_on(async {
        for sid in &scene_ids {
            let (request, sent) = worker::build_request(&state, sid).await.unwrap();
            assert!(request.generate_audio);
            assert!(sent.contains("<d>[Chinese] ") && sent.contains("\n\ndetailed_description:\n"), "{sent}");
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
    AppState {
        db,
        data_dir: run_dir.to_path_buf(),
        settings: Arc::new(tokio::sync::RwLock::new(settings)),
    }
}

/// 在已有运行目录里重做一镜（关键帧出得不对时用），分两步，中间人工看图：
///
/// ```text
/// DEMO_RUN_DIR=.local/demo_run/<时间> DEMO_REDO=s3 DEMO_STEP=keyframe cargo test ... redo -- --ignored --nocapture
/// DEMO_RUN_DIR=... DEMO_REDO=s3 DEMO_STEP=video DEMO_IMAGE=<画面 id> cargo test ... redo -- --ignored --nocapture
/// ```
///
/// keyframe：按已存的画面提示词再出一张关键帧（`DEMO_REDESIGN=1` 先重新设计提示词），落盘就停。
/// video：把这镜旧关键帧参考换成 `DEMO_IMAGE`（`none` 则只去掉，`DEMO_REDO` 可写 `s1,s2,s3`），
/// 重出视频并选定，再按各镜选定候选重新合成。
#[test]
#[ignore = "会真的花钱，要显式加 --ignored 才跑"]
fn live_oldrepo_demo_redo() {
    let run_dir = PathBuf::from(std::env::var("DEMO_RUN_DIR").expect("DEMO_RUN_DIR 写运行目录"));
    let run_dir = if run_dir.is_absolute() { run_dir } else { repo_root().join(run_dir) };
    let sid = std::env::var("DEMO_REDO").expect("DEMO_REDO 写分镜 id，如 s3");
    let step = std::env::var("DEMO_STEP").expect("DEMO_STEP 写 keyframe 或 video");
    let key = read_var("QISHU_API_KEY").expect("没有 QISHU_API_KEY");
    let text_key = read_var("MINIMAX_API_KEY").expect("没有 MINIMAX_API_KEY");
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let state = open_state(&rt, &run_dir, key, text_key);
    let t0 = std::time::Instant::now();
    match step.as_str() {
        "keyframe" => {
            let id = rt.block_on(async {
                if std::env::var("DEMO_REDESIGN").is_ok_and(|v| v.trim() == "1") {
                    println!("重新设计：{}", drama::redesign_scene_image_prompt(&state, &sid).await.unwrap());
                }
                let (request, sent) = worker::build_image_request(&state, &sid).await.unwrap();
                request.validate().unwrap();
                println!("{sid} 关键帧 {}：{sent}", request.size);
                worker::create_pending_image(&state, &sid, &sent, &request.size, &request.quality).await.unwrap()
            });
            wait(&rt, &state, t0, "关键帧", || {
                rt.block_on(async {
                    let img = state.db.get_image(&id).await.unwrap();
                    assert!(!matches!(img.status.as_str(), "failed" | "cancelled"), "关键帧失败：{:?}", img.error);
                    img.status == "completed"
                })
            });
            let img = rt.block_on(state.db.get_image(&id)).unwrap();
            println!("新关键帧 DEMO_IMAGE={id} → {}", img.file_path.unwrap_or_default());
        }
        "video" => {
            // DEMO_REDO 可写多镜（逗号分隔）一起重出；DEMO_IMAGE=none 表示只去掉关键帧参考、不换新的
            let sids: Vec<&str> = sid.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
            let image_id = std::env::var("DEMO_IMAGE").expect("DEMO_IMAGE 写新关键帧的画面 id，或 none");
            assert!(image_id == "none" || sids.len() == 1, "换新关键帧一次只能重出一镜");
            let candidates: Vec<String> = rt.block_on(async {
                let mut ids = Vec::new();
                for sid in &sids {
                    // 关键帧编号在最后，记下它的 <Picture N>，DEMO_REUSE_PROMPT=1 时从旧提示词里删掉那一行
                    let mut keyframe_tag = None;
                    for (i, r) in state.db.list_references(sid).await.unwrap().iter().enumerate() {
                        if r.label.contains("关键帧") {
                            keyframe_tag = Some(format!("<Picture {}>", i + 1));
                            state.db.remove_reference(&r.id).await.unwrap();
                        }
                    }
                    if image_id != "none" {
                        worker::use_image_as_reference(&state, &image_id).await.unwrap();
                    }
                    let refs = state.db.list_references(sid).await.unwrap();
                    println!("{sid} 参考图 {:?}", refs.iter().map(|r| r.label.as_str()).collect::<Vec<_>>());
                    let reuse = std::env::var("DEMO_REUSE_PROMPT").is_ok_and(|v| v.trim() == "1");
                    let sent = if reuse {
                        // 文本模型额度用完时用：沿用这镜选定候选的提示词，不再调编写器
                        assert!(image_id == "none", "沿用旧提示词只能配 DEMO_IMAGE=none");
                        let scene = state.db.get_scene(sid).await.unwrap();
                        let old = state.db.get_candidate(scene.selected_candidate_id.as_deref().expect("要有选定候选")).await.unwrap();
                        let old = old.prompt_sent.expect("选定候选没存提示词");
                        let tag = keyframe_tag.expect("这镜没有关键帧参考可去");
                        let kept: Vec<&str> = old.lines().filter(|l| !l.contains(&tag)).collect();
                        assert_eq!(old.lines().count() - kept.len(), 1, "{sid} 提示词里 {tag} 不止一行，不能直接删");
                        kept.join("\n")
                    } else {
                        worker::build_request(&state, sid).await.unwrap().1
                    };
                    println!("\n==== {sid} ====\n{sent}");
                    ids.push(worker::create_pending_candidate(&state, sid, &sent).await.unwrap());
                }
                ids
            });
            wait(&rt, &state, t0, "视频", || {
                rt.block_on(async {
                    let mut done = true;
                    for id in &candidates {
                        let c = state.db.get_candidate(id).await.unwrap();
                        assert!(
                            !matches!(c.status(), CandidateStatus::Failed | CandidateStatus::Cancelled),
                            "视频失败：{:?}",
                            c.error
                        );
                        done &= c.status() == CandidateStatus::Completed;
                    }
                    done
                })
            });
            let clips: Vec<_> = rt.block_on(async {
                for id in &candidates {
                    state.db.select_candidate(id, &manju_service::now_iso()).await.unwrap();
                }
                let mut clips = Vec::new();
                for s in state.db.list_scenes("p1").await.unwrap() {
                    let c = state.db.get_candidate(s.selected_candidate_id.as_deref().expect("每镜都要有选定候选")).await.unwrap();
                    let info = manju_core::probe(&PathBuf::from(c.file_path.unwrap())).unwrap();
                    println!("{} {:.2} 秒 音轨 {}", s.id, info.duration, info.has_audio);
                    clips.push(info);
                }
                clips
            });
            let out = run_dir.join("final.mp4");
            let merged = manju_core::merge(&clips, &out).unwrap();
            std::fs::copy(&out, repo_root().join(".local").join("live_oldrepo_demo.mp4")).unwrap();
            println!("合成：{:.2} 秒 {}x{} → .local/live_oldrepo_demo.mp4", merged.duration, merged.width, merged.height);
        }
        other => panic!("DEMO_STEP 只收 keyframe / video，收到 {other}"),
    }
}

/// 群体角色出群像候选（`DEMO_GROUP_COUNT` 张，默认 3），拷到 `.local/group_candidates/` 给人挑：
///
/// ```text
/// cargo test -p manju_service --test live_oldrepo_demo_e2e live_group_candidates -- --ignored --nocapture
/// ```
#[test]
#[ignore = "会真的花钱，要显式加 --ignored 才跑"]
fn live_group_candidates() {
    let key = read_var("QISHU_API_KEY").expect("没有 QISHU_API_KEY");
    let local = repo_root().join(".local");
    let demo = load_demo();
    let count: usize = std::env::var("DEMO_GROUP_COUNT").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(3);
    let run_dir = local.join("demo_run").join(format!("group-{}", chrono::Local::now().format("%Y%m%d-%H%M%S")));
    std::fs::create_dir_all(&run_dir).unwrap();
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let state = open_state(&rt, &run_dir, key, String::new());
    let now = manju_service::now_iso();
    let t0 = std::time::Instant::now();
    let name = "三马路群众";
    let ids: Vec<String> = rt.block_on(async {
        state.db.create_project("p1", "李小虎", "16:9", &now).await.unwrap();
        // 画风取自分集 visual_bible
        let ep = state.db.upsert_episode("e1", "p1", 1, "夺桥", "", "", 30, 3, &now).await.unwrap();
        state.db.replace_episode_scenes(&ep, "", &demo.style, &[], &now).await.unwrap();
        let c = Character { id: name.into(), project_id: "p1".into(), name: name.into(), profile_status: "approved".into(), ..Default::default() };
        state.db.create_character(&c, &now).await.unwrap();
        println!("群像提示词：{}", drama::build_reference_prompt(&state, name).await.unwrap());
        let mut ids = Vec::new();
        for _ in 0..count {
            ids.push(drama::generate_portrait(&state, name).await.unwrap());
        }
        ids
    });
    wait(&rt, &state, t0, "群像", || {
        rt.block_on(async {
            let mut done = true;
            for id in &ids {
                let img = state.db.get_character_image(id).await.unwrap();
                assert_ne!(img.status, "failed", "群像失败：{:?}", img.error);
                done &= img.status == "completed";
            }
            done
        })
    });
    let out = local.join("group_candidates");
    std::fs::create_dir_all(&out).unwrap();
    rt.block_on(async {
        for (i, id) in ids.iter().enumerate() {
            let img = state.db.get_character_image(id).await.unwrap();
            let dest = out.join(format!("{}.png", i + 1));
            std::fs::copy(img.file_path.unwrap(), &dest).unwrap();
            println!("候选 {} {}x{} → {}", i + 1, img.width.unwrap_or(0), img.height.unwrap_or(0), dest.display());
        }
    });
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

/// 新链路：地点空镜现生成并选定（自动挂到同名地点）；`DEMO_KEYFRAME=1` 时每镜再 AI 设计画面提示词 → 纯文生图关键帧 → 作关键帧参考。
fn generate_images(rt: &tokio::runtime::Runtime, state: &AppState, demo: &Demo, scene_ids: &[String], t0: std::time::Instant) {
    let with_keyframes = std::env::var("DEMO_KEYFRAME").is_ok_and(|v| v.trim() == "1");
    let location_images: Vec<String> = rt.block_on(async {
        let now = manju_service::now_iso();
        for l in &demo.locations {
            state.db.upsert_location("p1", &l.name, &l.description, &now).await.unwrap();
        }
        let mut ids = Vec::new();
        for l in drama::sync_locations(state, "p1").await.unwrap() {
            let id = drama::generate_location_image(state, &l.id).await.unwrap();
            let img = state.db.get_location_image(&id).await.unwrap();
            println!("场景空镜「{}」{}：{}", l.name, img.size.unwrap_or_default(), img.prompt_sent.unwrap_or_default());
            ids.push(id);
        }
        ids
    });
    // 关键帧提示词设计只用文本模型，和空镜生图并行不冲突，先设计完再一起等图
    let keyframes: Vec<String> = rt.block_on(async {
        let mut ids = Vec::new();
        for sid in scene_ids.iter().filter(|_| with_keyframes) {
            let prompt = drama::redesign_scene_image_prompt(state, sid).await.unwrap();
            println!("{sid} 画面提示词：{prompt}");
            let (request, sent) = worker::build_image_request(state, sid).await.unwrap();
            request.validate().unwrap();
            println!("{sid} 关键帧 {}：{sent}", request.size);
            ids.push(worker::create_pending_image(state, sid, &sent, &request.size, &request.quality).await.unwrap());
        }
        ids
    });
    wait(rt, state, t0, "空镜与关键帧", || {
        rt.block_on(async {
            let mut done = true;
            for id in &location_images {
                let img = state.db.get_location_image(id).await.unwrap();
                assert!(!matches!(img.status.as_str(), "failed" | "cancelled"), "空镜失败：{:?}", img.error);
                done &= img.status == "completed";
            }
            for id in &keyframes {
                let img = state.db.get_image(id).await.unwrap();
                assert!(!matches!(img.status.as_str(), "failed" | "cancelled"), "关键帧失败：{:?}", img.error);
                done &= img.status == "completed";
            }
            done
        })
    });
    rt.block_on(async {
        for id in &location_images {
            let affected = drama::select_location_image(state, id).await.unwrap();
            let img = state.db.get_location_image(id).await.unwrap();
            println!("场景空镜：{} → 挂到 {affected:?}", img.file_path.unwrap_or_default());
        }
        for id in &keyframes {
            let r = worker::use_image_as_reference(state, id).await.unwrap();
            println!("{} 关键帧：{}", r.scene_id, r.file_path);
        }
    });
}

/// 旧链路：导入旧仓库的地点素材和关键帧。
fn import_old_images(rt: &tokio::runtime::Runtime, state: &AppState, demo: &Demo, scene_ids: &[String], demo_dir: &std::path::Path) {
    let now = manju_service::now_iso();
    rt.block_on(async {
        // 旧仓库地点素材（asset 62）与分镜关键帧（scenes.image_file），按旧仓库顺序：角色 → 场景 → 关键帧
        for (sid, s) in scene_ids.iter().zip(&demo.scenes) {
            let location = demo_dir.join(format!("{}.png", s.location));
            if location.exists() {
                let id = format!("{sid}_loc");
                state.db.add_reference(&id, sid, "scene", &location.to_string_lossy(), &s.location, &now).await.unwrap();
            }
            let keyframe = demo_dir.join(format!("keyframe_{}.png", s.old_id));
            assert!(keyframe.exists(), "缺旧仓库关键帧 {}", keyframe.display());
            let id = format!("{sid}_keyframe");
            state.db.add_reference(&id, sid, "scene", &keyframe.to_string_lossy(), "分镜画面关键帧", &now).await.unwrap();
        }
    });
}
