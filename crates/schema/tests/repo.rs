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
        .create_image("i1", "s1", "qishu", "一个红卡", "1280x720", "low", &now())
        .await
        .unwrap();
    assert_eq!(img.status, "pending");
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
    db.create_image("i2", "s1", "qishu", "p2", "1280x720", "low", &now()).await.unwrap();
    db.select_image("i1", &now()).await.unwrap();
    db.select_image("i2", &now()).await.unwrap();
    let imgs = db.list_images("s1").await.unwrap();
    assert_eq!(imgs.iter().filter(|i| i.selected == 1).count(), 1);
    assert_eq!(imgs.iter().find(|i| i.selected == 1).unwrap().id, "i2");
}

#[tokio::test]
async fn deleting_scene_cascades_images() {
    let db = Db::open_in_memory().await.unwrap();
    db.create_project("p1", "项目", "16:9", &now()).await.unwrap();
    db.create_scene("s1", "p1", 1, 0, "镜一", "提示词", 5, &now()).await.unwrap();
    db.create_image("i1", "s1", "qishu", "p", "1024x1024", "low", &now()).await.unwrap();

    db.delete_scene("s1").await.unwrap();
    assert!(db.list_images("s1").await.unwrap().is_empty());
}
