//! 仓储层行为测试（内存库）。

use schema::Db;

fn now() -> String {
    "2026-11-23T00:00:00Z".to_string()
}

#[tokio::test]
async fn scenes_are_stored_in_order() {
    let db = Db::open_in_memory().await.unwrap();
    db.create_project("p1", "测试项目", "9:16", &now()).await.unwrap();
    db.create_scene("s1", "p1", 1, 0, "第一镜", "一个女孩推开门", 5, &now())
        .await
        .unwrap();
    db.create_scene("s2", "p1", 1, 1, "第二镜", "她走进来", 4, &now())
        .await
        .unwrap();

    let scenes = db.list_scenes("p1").await.unwrap();
    assert_eq!(scenes.len(), 2);
    assert_eq!(scenes[0].id, "s1");
    assert_eq!(scenes[1].id, "s2");
    assert_eq!(scenes[0].status(), schema::models::SceneStatus::Draft);
}

#[tokio::test]
async fn reference_order_defines_picture_numbering() {
    let db = Db::open_in_memory().await.unwrap();
    db.create_project("p1", "项目", "16:9", &now()).await.unwrap();
    db.create_scene("s1", "p1", 1, 0, "镜一", "提示词", 5, &now()).await.unwrap();

    db.add_reference("r1", "s1", "subject", "C:/a.png", "角色", &now()).await.unwrap();
    db.add_reference("r2", "s1", "scene", "C:/b.png", "场景", &now()).await.unwrap();
    db.add_reference("r3", "s1", "style", "C:/c.png", "画风", &now()).await.unwrap();

    let refs = db.list_references("s1").await.unwrap();
    assert_eq!(refs.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), vec!["r1", "r2", "r3"]);
    assert_eq!(refs[0].ord, 0);
    assert_eq!(refs[2].ord, 2);

    // 调换顺序：画风提到最前
    db.reorder_references("s1", &["r3".into(), "r1".into(), "r2".into()]).await.unwrap();
    let refs = db.list_references("s1").await.unwrap();
    assert_eq!(refs.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), vec!["r3", "r1", "r2"]);
    assert_eq!(refs[0].ord, 0);
    assert_eq!(refs[1].ord, 1);
}

#[tokio::test]
async fn start_frame_is_not_a_normal_reference_role() {
    assert_eq!(schema::models::ReferenceRole::Subject.qishu_reference_role(), Some("subject"));
    assert_eq!(schema::models::ReferenceRole::StartFrame.qishu_reference_role(), None);
}

#[tokio::test]
async fn only_one_candidate_can_be_selected() {
    let db = Db::open_in_memory().await.unwrap();
    db.create_project("p1", "项目", "16:9", &now()).await.unwrap();
    db.create_scene("s1", "p1", 1, 0, "镜一", "提示词", 5, &now()).await.unwrap();

    db.create_candidate("c1", "s1", "qishu", Some("job_1"), "提示词", &now()).await.unwrap();
    db.create_candidate("c2", "s1", "qishu", Some("job_2"), "提示词", &now()).await.unwrap();

    db.select_candidate("c1", &now()).await.unwrap();
    db.select_candidate("c2", &now()).await.unwrap();

    let cands = db.list_candidates("s1").await.unwrap();
    assert_eq!(cands.iter().filter(|c| c.selected == 1).count(), 1);
    let selected = cands.iter().find(|c| c.selected == 1).unwrap();
    assert_eq!(selected.id, "c2");

    let scene = db.get_scene("s1").await.unwrap();
    assert_eq!(scene.selected_candidate_id.as_deref(), Some("c2"));
}

#[tokio::test]
async fn completed_candidate_records_output() {
    let db = Db::open_in_memory().await.unwrap();
    db.create_project("p1", "项目", "16:9", &now()).await.unwrap();
    db.create_scene("s1", "p1", 1, 0, "镜一", "提示词", 5, &now()).await.unwrap();
    db.create_candidate("c1", "s1", "qishu", None, "提示词", &now()).await.unwrap();

    db.complete_candidate("c1", "C:/out.mp4", 5.17, true, 864, 480, &now()).await.unwrap();
    let c = db.get_candidate("c1").await.unwrap();
    assert_eq!(c.status(), schema::models::CandidateStatus::Completed);
    assert_eq!(c.file_path.as_deref(), Some("C:/out.mp4"));
    assert_eq!(c.has_audio, Some(true));
    assert_eq!(c.width, Some(864));
}

#[tokio::test]
async fn settings_upsert() {
    let db = Db::open_in_memory().await.unwrap();
    assert_eq!(db.get_setting("qishu_api_key").await.unwrap(), None);
    db.set_setting("qishu_api_key", "sk-1").await.unwrap();
    db.set_setting("qishu_api_key", "sk-2").await.unwrap();
    assert_eq!(db.get_setting("qishu_api_key").await.unwrap().as_deref(), Some("sk-2"));
    assert_eq!(db.all_settings().await.unwrap().len(), 1);
}

#[tokio::test]
async fn deleting_project_cascades() {
    let db = Db::open_in_memory().await.unwrap();
    db.create_project("p1", "项目", "16:9", &now()).await.unwrap();
    db.create_scene("s1", "p1", 1, 0, "镜一", "提示词", 5, &now()).await.unwrap();
    db.create_candidate("c1", "s1", "qishu", None, "p", &now()).await.unwrap();

    db.delete_project("p1").await.unwrap();
    assert!(db.list_scenes("p1").await.unwrap().is_empty());
    assert!(db.list_candidates("s1").await.unwrap().is_empty());
}

#[tokio::test]
async fn task_status_can_be_updated() {
    let db = Db::open_in_memory().await.unwrap();
    db.create_task("t1", "video", "qishu", Some("s1"), Some("c1"), "{}", &now()).await.unwrap();
    db.update_task_job("t1", "job_1", &now()).await.unwrap();
    db.update_task_status("t1", "success", None, &now()).await.unwrap();
    let t = db.get_task("t1").await.unwrap();
    assert_eq!(t.status, "success");
    assert_eq!(t.provider_job_id.as_deref(), Some("job_1"));
}

#[test]
fn reference_role_parse_is_strict() {
    use schema::models::ReferenceRole;

    assert_eq!(
        ReferenceRole::parse("subject"),
        Some(ReferenceRole::Subject)
    );
    assert_eq!(ReferenceRole::parse("scene"), Some(ReferenceRole::Scene));
    assert_eq!(ReferenceRole::parse("style"), Some(ReferenceRole::Style));
    assert_eq!(
        ReferenceRole::parse("start_frame"),
        Some(ReferenceRole::StartFrame)
    );

    // 认不出来的必须返回 None，不能静默兜底成 subject
    assert_eq!(ReferenceRole::parse(""), None);
    assert_eq!(ReferenceRole::parse("Subject"), None);
    assert_eq!(ReferenceRole::parse("起始帧"), None);
    assert_eq!(ReferenceRole::parse("startframe"), None);
}

#[tokio::test]
async fn scene_images_lifecycle() {
    let db = Db::open_in_memory().await.unwrap();
    db.create_project("p1", "项目", "16:9", &now()).await.unwrap();
    db.create_scene("s1", "p1", 1, 0, "镜一", "提示词", 5, &now()).await.unwrap();

    let img = db
        .create_image("i1", "s1", "qishu", "一个红卡", "start", "", "1280x720", "low", &now())
        .await
        .unwrap();
    assert_eq!(img.status, "pending");
    assert_eq!(img.target, "start");
    assert!(img.file_path.is_none());

    db.update_image_job("i1", "job_1", Some("https://x/img"), &now()).await.unwrap();
    let img = db.get_image("i1").await.unwrap();
    assert_eq!(img.status, "running");
    assert_eq!(img.provider_job_id.as_deref(), Some("job_1"));
    assert_eq!(img.image_url.as_deref(), Some("https://x/img"));

    db.complete_image("i1", "C:/out/i1.png", 1280, 720, &now()).await.unwrap();
    let img = db.get_image("i1").await.unwrap();
    assert_eq!(img.status, "completed");
    assert_eq!(img.file_path.as_deref(), Some("C:/out/i1.png"));
    assert_eq!(img.width, Some(1280));
    assert_eq!(img.height, Some(720));

    // 多候选 + 只允许一个 selected
    db.create_image("i2", "s1", "qishu", "p2", "start", "", "1280x720", "low", &now()).await.unwrap();
    db.select_image("i1", &now()).await.unwrap();
    db.select_image("i2", &now()).await.unwrap();
    let imgs = db.list_images("s1").await.unwrap();
    assert_eq!(imgs.iter().filter(|i| i.selected == 1).count(), 1);
    assert_eq!(imgs.iter().find(|i| i.selected == 1).unwrap().id, "i2");
}

#[tokio::test]
async fn storyboard_target_lifecycle() {
    use schema::models::StoryboardTarget;

    let db = Db::open_in_memory().await.unwrap();
    db.create_project("p1", "项目", "16:9", &now()).await.unwrap();
    db.create_scene("s1", "p1", 1, 0, "镜一", "提示词", 5, &now()).await.unwrap();

    // 默认首帧；没有提示词时不算过期
    let s = db.get_scene("s1").await.unwrap();
    assert_eq!(s.storyboard_target(), StoryboardTarget::Start);
    assert!(s.image_prompt_matches_target());

    // 按关键帧写稿：目标与瞬间一起记下
    db.update_scene_image_prompt("s1", "她转身的瞬间", "keyframe", "她转身", &now())
        .await
        .unwrap();
    let s = db.get_scene("s1").await.unwrap();
    assert_eq!(s.storyboard_target(), StoryboardTarget::Keyframe);
    assert_eq!(s.storyboard_moment, "她转身");
    assert!(s.image_prompt_matches_target());

    // 切到结束状态：旧稿保留但对不上新目标
    db.set_scene_storyboard_target("s1", "end", "", &now()).await.unwrap();
    let s = db.get_scene("s1").await.unwrap();
    assert_eq!(s.storyboard_target(), StoryboardTarget::End);
    assert!(!s.image_prompt_matches_target(), "旧的关键帧稿不能当结束状态稿用");

    // 分镜图参考：同一镜只保留一张，手动参考图不受影响
    db.create_image("i1", "s1", "qishu", "p", "end", "", "1920x1080", "low", &now())
        .await
        .unwrap();
    db.select_image("i1", &now()).await.unwrap();
    db.add_reference("manual", "s1", "style", "C:/style.png", "手动画风", &now())
        .await
        .unwrap();
    db.set_storyboard_reference("r1", "s1", "scene", "C:/out1.png", "分镜画面结束状态", "end", "", &now())
        .await
        .unwrap();
    db.set_storyboard_reference("r2", "s1", "scene", "C:/out2.png", "分镜画面结束状态", "end", "", &now())
        .await
        .unwrap();
    let refs = db.list_references("s1").await.unwrap();
    assert_eq!(refs.len(), 2, "手动图 + 唯一一张分镜图：{refs:?}");
    assert!(refs.iter().any(|r| r.id == "manual"));
    let story = refs.iter().find(|r| r.id == "r2").expect("分镜图参考");
    assert_eq!(story.storyboard_target, "end");
    assert!(!refs.iter().any(|r| r.id == "r1"));

    // 目标再变：选中与分镜图参考一起失效
    assert!(db.reset_storyboard_links("s1", &now()).await.unwrap());
    let imgs = db.list_images("s1").await.unwrap();
    assert_eq!(imgs.iter().filter(|i| i.selected == 1).count(), 0);
    let refs = db.list_references("s1").await.unwrap();
    assert_eq!(refs.len(), 1, "只应留下手动参考图：{refs:?}");
    assert_eq!(refs[0].id, "manual");
}

#[tokio::test]
async fn deleting_scene_cascades_images() {
    let db = Db::open_in_memory().await.unwrap();
    db.create_project("p1", "项目", "16:9", &now()).await.unwrap();
    db.create_scene("s1", "p1", 1, 0, "镜一", "提示词", 5, &now()).await.unwrap();
    db.create_image("i1", "s1", "qishu", "p", "start", "", "1024x1024", "low", &now()).await.unwrap();

    db.delete_scene("s1").await.unwrap();
    assert!(db.list_images("s1").await.unwrap().is_empty());
}

// ---------------- M8：剧本 + 角色 ----------------

use schema::models::{Character, SceneDraft};

fn character(id: &str, name: &str) -> Character {
    Character {
        id: id.into(),
        project_id: "p1".into(),
        name: name.into(),
        gender: "女性".into(),
        appearance: "22岁青年女性，黑色齐肩短发".into(),
        ..Default::default()
    }
}

fn draft(id: &str, title: &str, cast: &[(&str, &str)]) -> SceneDraft {
    SceneDraft {
        id: id.into(),
        title: title.into(),
        prompt_zh: format!("{title} 的视频提示词"),
        image_prompt: format!("{title} 的画面提示词"),
        duration_secs: 6,
        location: "天台".into(),
        props_json: "[\"信物\"]".into(),
        dialogues_json: "[]".into(),
        cast: cast.iter().map(|(c, k)| (c.to_string(), k.to_string())).collect(),
    }
}

#[tokio::test]
async fn old_v2_database_is_upgraded_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("manju.db");

    // 造一个只有 v1/v2 表、user_version = 0 的老库，里面已有一镜
    {
        use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
        let opts = SqliteConnectOptions::new().filename(&path).create_if_missing(true);
        let pool = SqlitePoolOptions::new().max_connections(1).connect_with(opts).await.unwrap();
        for sql in schema::migrations::MIGRATIONS {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        sqlx::query("INSERT INTO projects (id, title, aspect_ratio, created_at, updated_at) VALUES ('p1','老项目','9:16','t','t')")
            .execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO scenes (id, project_id, episode, ord, title, prompt_zh, created_at, updated_at) VALUES ('s1','p1',1,0,'老镜','老提示词','t','t')")
            .execute(&pool).await.unwrap();
        pool.close().await;
    }

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.schema_version().await.unwrap(), 5);
    let scene = db.get_scene("s1").await.unwrap();
    assert_eq!(scene.prompt_zh, "老提示词");
    assert_eq!(scene.image_prompt, "");
    assert_eq!(scene.props_json, "[]");
    // 老库没有目标瞬间：按旧语义当首帧
    assert_eq!(scene.storyboard_target, "start");
    assert_eq!(scene.storyboard_moment, "");
    drop(db);

    // 再开一次：ALTER TABLE 不能重跑，否则会报 duplicate column
    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.schema_version().await.unwrap(), 5);
    assert_eq!(db.list_scenes("p1").await.unwrap().len(), 1);
}

#[tokio::test]
async fn plan_and_episodes_upsert() {
    let db = Db::open_in_memory().await.unwrap();
    db.create_project("p1", "项目", "9:16", &now()).await.unwrap();
    assert!(db.get_plan("p1").await.unwrap().is_none());

    db.set_plan_input("p1", r#"{"idea":"x"}"#, &now()).await.unwrap();
    db.set_plan_status("p1", "generating", None, &now()).await.unwrap();
    let plan = db.get_plan("p1").await.unwrap().unwrap();
    assert_eq!(plan.status, "generating");
    assert_eq!(plan.input_json, r#"{"idea":"x"}"#);

    db.set_plan_json("p1", r#"{"title":"剧"}"#, &now()).await.unwrap();
    let plan = db.get_plan("p1").await.unwrap().unwrap();
    assert_eq!(plan.status, "ready");
    assert_eq!(plan.input_json, r#"{"idea":"x"}"#, "写方案不能冲掉选题输入");

    let e1 = db.upsert_episode("e1", "p1", 1, "第一集", "开场", "悬念钩", 60, 10, &now()).await.unwrap();
    // 同一集再写一次：id 保持不变
    let e1b = db.upsert_episode("e1-new", "p1", 1, "第一集改", "开场", "反转钩", 60, 10, &now()).await.unwrap();
    assert_eq!(e1, e1b);
    db.upsert_episode("e2", "p1", 2, "第二集", "", "", 60, 10, &now()).await.unwrap();
    db.delete_episodes_after("p1", 1).await.unwrap();
    let eps = db.list_episodes("p1").await.unwrap();
    assert_eq!(eps.len(), 1);
    assert_eq!(eps[0].title, "第一集改");
}

#[tokio::test]
async fn interrupted_generations_are_failed_on_restart() {
    let db = Db::open_in_memory().await.unwrap();
    db.create_project("p1", "项目", "9:16", &now()).await.unwrap();
    db.set_plan_status("p1", "generating", None, &now()).await.unwrap();
    db.upsert_episode("e1", "p1", 1, "一", "", "", 60, 10, &now()).await.unwrap();
    db.set_episode_status("e1", "generating", None, &now()).await.unwrap();
    db.create_character(&character("c1", "林小满"), &now()).await.unwrap();
    db.set_character_status("c1", "generating", None, &now()).await.unwrap();

    db.fail_interrupted_generations(&now()).await.unwrap();
    assert_eq!(db.get_plan("p1").await.unwrap().unwrap().status, "failed");
    assert_eq!(db.get_episode("e1").await.unwrap().status, "failed");
    let c = db.get_character("c1").await.unwrap();
    assert_eq!(c.status, "failed");
    assert!(c.error.unwrap().contains("重启"));
}

#[tokio::test]
async fn replace_episode_scenes_only_touches_that_episode() {
    let db = Db::open_in_memory().await.unwrap();
    db.create_project("p1", "项目", "9:16", &now()).await.unwrap();
    db.create_character(&character("c1", "林小满"), &now()).await.unwrap();
    db.create_scene("old1", "p1", 1, 0, "旧镜", "旧", 5, &now()).await.unwrap();
    db.create_candidate("cand", "old1", "qishu", None, "p", &now()).await.unwrap();
    db.create_scene("ep2", "p1", 2, 0, "第二集", "别动我", 5, &now()).await.unwrap();
    let e1 = db.upsert_episode("e1", "p1", 1, "一", "", "", 60, 10, &now()).await.unwrap();

    db.replace_episode_scenes(
        &e1,
        "【动作】她推门",
        "画风：赛璐璐",
        &[draft("n1", "镜一", &[("c1", "visible")]), draft("n2", "镜二", &[("c1", "voice")])],
        &now(),
    )
    .await
    .unwrap();

    let scenes = db.list_scenes("p1").await.unwrap();
    let ids: Vec<_> = scenes.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, vec!["n1", "n2", "ep2"]);
    assert_eq!(scenes[0].image_prompt, "镜一 的画面提示词");
    assert_eq!(scenes[0].location, "天台");
    assert_eq!(scenes[1].ord, 1);
    assert!(db.list_candidates("old1").await.unwrap().is_empty(), "旧镜的候选随级联删除");
    let ep = db.get_episode(&e1).await.unwrap();
    assert_eq!(ep.status, "ready");
    assert_eq!(ep.script_text, "【动作】她推门");
    assert_eq!(db.list_scene_characters("n2").await.unwrap()[0].kind, "voice");
}

#[tokio::test]
async fn character_images_select_writes_back() {
    let db = Db::open_in_memory().await.unwrap();
    db.create_project("p1", "项目", "9:16", &now()).await.unwrap();
    db.create_character(&character("c1", "林小满"), &now()).await.unwrap();
    // 同项目重名不行
    assert!(db.create_character(&character("c2", "林小满"), &now()).await.is_err());
    // 空名不行
    assert!(db.create_character(&character("c3", "  "), &now()).await.is_err());

    db.create_character_image("i1", "c1", "qishu", "单人正面", "768x1344", "low", &now()).await.unwrap();
    db.create_character_image("i2", "c1", "qishu", "单人正面", "768x1344", "low", &now()).await.unwrap();
    assert_eq!(db.list_active_character_images().await.unwrap().len(), 2);
    db.update_character_image_job("i1", "job_1", Some("https://x"), &now()).await.unwrap();
    db.complete_character_image("i1", "C:/c1.png", 768, 1344, &now()).await.unwrap();
    db.fail_character_image("i2", "坏了", &now()).await.unwrap();
    assert!(db.list_active_character_images().await.unwrap().is_empty());

    db.select_character_image("i1", &now()).await.unwrap();
    let c = db.get_character("c1").await.unwrap();
    assert_eq!(c.selected_image_id.as_deref(), Some("i1"));
    let imgs = db.list_character_images("c1").await.unwrap();
    assert_eq!(imgs.iter().filter(|i| i.selected == 1).count(), 1);
}

#[tokio::test]
async fn approved_flag_only_accepts_known_value() {
    let db = Db::open_in_memory().await.unwrap();
    db.create_project("p1", "项目", "9:16", &now()).await.unwrap();
    let mut c = db.create_character(&character("c1", "林小满"), &now()).await.unwrap();
    assert_eq!(c.profile_status, "draft");
    assert_eq!(c.appearance, "22岁青年女性，黑色齐肩短发");
    c.profile_status = "APPROVED!!".into();
    db.update_character_profile(&c, &now()).await.unwrap();
    assert_eq!(db.get_character("c1").await.unwrap().profile_status, "draft");
    c.profile_status = "approved".into();
    db.update_character_profile(&c, &now()).await.unwrap();
    assert_eq!(db.get_character("c1").await.unwrap().profile_status, "approved");
}

#[tokio::test]
async fn portrait_sync_puts_visible_characters_first() {
    let db = Db::open_in_memory().await.unwrap();
    db.create_project("p1", "项目", "9:16", &now()).await.unwrap();
    db.create_character(&character("a", "阿甲"), &now()).await.unwrap();
    db.create_character(&character("b", "阿乙"), &now()).await.unwrap();
    let e1 = db.upsert_episode("e1", "p1", 1, "一", "", "", 60, 10, &now()).await.unwrap();
    db.replace_episode_scenes(
        &e1,
        "",
        "",
        &[
            // 镜一：乙先出场、甲后出场
            draft("s1", "镜一", &[("b", "visible"), ("a", "visible")]),
            // 镜二：甲只发声，不可见
            draft("s2", "镜二", &[("a", "voice")]),
        ],
        &now(),
    )
    .await
    .unwrap();
    // 镜一先有一张手动场景图
    db.add_reference("manual", "s1", "scene", "C:/bg.png", "天台", &now()).await.unwrap();

    let affected = db.sync_character_references("a", Some("C:/a.png"), "阿甲 标准像", &now()).await.unwrap();
    assert_eq!(affected, vec!["s1".to_string()], "只挂可见镜，发声镜不挂");
    let refs = db.list_references("s1").await.unwrap();
    assert_eq!(refs.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), vec!["阿甲 标准像", "天台"]);
    assert_eq!(refs[0].role, "subject");
    assert_eq!(refs[0].character_id.as_deref(), Some("a"));
    assert!(db.list_references("s2").await.unwrap().is_empty());

    // 乙也选了标准像：乙在镜一里先出场，所以排到甲前面
    db.sync_character_references("b", Some("C:/b.png"), "阿乙 标准像", &now()).await.unwrap();
    let refs = db.list_references("s1").await.unwrap();
    assert_eq!(
        refs.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(),
        vec!["阿乙 标准像", "阿甲 标准像", "天台"]
    );
    assert_eq!(refs.iter().map(|r| r.ord).collect::<Vec<_>>(), vec![0, 1, 2]);

    // 甲换了一张：不重复挂，路径更新
    db.sync_character_references("a", Some("C:/a2.png"), "阿甲 标准像", &now()).await.unwrap();
    let refs = db.list_references("s1").await.unwrap();
    assert_eq!(refs.len(), 3);
    assert_eq!(refs[1].file_path, "C:/a2.png");

    // 撤掉甲（file_path = None）：只删甲的自动图，手动图和乙不动
    db.sync_character_references("a", None, "", &now()).await.unwrap();
    let refs = db.list_references("s1").await.unwrap();
    assert_eq!(refs.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), vec!["阿乙 标准像", "天台"]);
    assert_eq!(refs.iter().map(|r| r.ord).collect::<Vec<_>>(), vec![0, 1]);

    // 删角色：它的自动参考图随级联删除
    db.delete_character("b").await.unwrap();
    let refs = db.list_references("s1").await.unwrap();
    assert_eq!(refs.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), vec!["天台"]);
}

#[tokio::test]
async fn location_image_attaches_to_scenes_with_same_location() {
    let db = Db::open_in_memory().await.unwrap();
    db.create_project("p1", "项目", "9:16", &now()).await.unwrap();
    db.create_character(&character("a", "阿甲"), &now()).await.unwrap();
    let e1 = db.upsert_episode("e1", "p1", 1, "一", "", "", 60, 10, &now()).await.unwrap();
    let mut s1 = draft("s1", "镜一", &[("a", "visible")]);
    s1.location = "天台".into();
    let mut s2 = draft("s2", "镜二", &[]);
    s2.location = "楼道".into();
    db.replace_episode_scenes(&e1, "", "", &[s1, s2], &now()).await.unwrap();
    db.add_reference("manual", "s1", "style", "/c/style.png", "手动画风", &now()).await.unwrap();

    let loc = db.upsert_location("p1", "天台", "夜里的天台", &now()).await.unwrap();
    // 同名再写不覆盖已有描述
    assert_eq!(db.upsert_location("p1", "天台", "别的", &now()).await.unwrap().description, "夜里的天台");
    db.create_location_image("li1", &loc.id, "qishu", "p", "1344x768", "low", &now()).await.unwrap();
    db.complete_location_image("li1", "C:/roof.png", 1344, 768, &now()).await.unwrap();
    db.select_location_image("li1", &now()).await.unwrap();
    assert_eq!(db.get_location(&loc.id).await.unwrap().selected_image_id.as_deref(), Some("li1"));

    db.sync_character_references("a", Some("C:/a.png"), "阿甲 标准像", &now()).await.unwrap();
    let affected = db.sync_location_references(&loc.id, Some("C:/roof.png"), &now()).await.unwrap();
    assert_eq!(affected, vec!["s1".to_string()]);
    let refs = db.list_references("s1").await.unwrap();
    assert_eq!(refs.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), vec!["阿甲 标准像", "天台", "手动画风"]);
    assert_eq!(refs[1].role, "scene");
    assert_eq!(refs[1].location_id.as_deref(), Some(loc.id.as_str()));
    assert!(db.list_references("s2").await.unwrap().is_empty());

    // 重新同步不重复挂；撤掉只删自动空镜
    db.sync_location_references(&loc.id, Some("C:/roof2.png"), &now()).await.unwrap();
    assert_eq!(db.list_references("s1").await.unwrap().len(), 3);
    db.sync_location_references(&loc.id, None, &now()).await.unwrap();
    let refs = db.list_references("s1").await.unwrap();
    assert_eq!(refs.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), vec!["阿甲 标准像", "手动画风"]);
}
