//! 端到端测试：项目 → 分镜 → 参考图 → 提交 → 轮询 → 下载落盘 → 合并成片。
//!
//! 用本地 mock 的栖枢 API，不花钱、不出网。
//! 覆盖的是真实代码路径：worker 的提交/轮询/下载 + core 的合成。

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use manju_service::state::{AppState, Settings};
use manju_service::worker;
use schema::Db;

/// 1×1 红色 PNG（base64）。当参考图够用。
const TINY_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

/// mock 栖枢：提交 → 轮询 → 下载。
struct Mock {
    port: u16,
    poll_count: Arc<AtomicUsize>,
    /// 收到的请求体（用来断言提交内容）。
    bodies: Arc<Mutex<Vec<String>>>,
}

fn start_mock(video_bytes: Arc<Vec<u8>>) -> Mock {
    start_mock_with_image(video_bytes, Arc::new(Vec::new()))
}

fn start_mock_with_image(video_bytes: Arc<Vec<u8>>, image_bytes: Arc<Vec<u8>>) -> Mock {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let poll_count = Arc::new(AtomicUsize::new(0));
    let bodies = Arc::new(Mutex::new(Vec::new()));

    let poll_count_c = poll_count.clone();
    let bodies_c = bodies.clone();
    let image_bytes_outer = image_bytes.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = match stream {
                Ok(s) => s,
                Err(_) => continue,
            };
            let poll_count = poll_count_c.clone();
            let bodies = bodies_c.clone();
            let video_bytes = video_bytes.clone();
            let image_bytes = image_bytes_outer.clone();
            let port = port;

            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                if reader.read_line(&mut request_line).is_err() || request_line.is_empty() {
                    return;
                }
                let mut content_length = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    if line == "\r\n" || line == "\n" {
                        break;
                    }
                    let lower = line.to_lowercase();
                    if lower.starts_with("content-length:") {
                        content_length = lower
                            .split(':')
                            .nth(1)
                            .and_then(|v| v.trim().parse().ok())
                            .unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; content_length];
                if content_length > 0 {
                    let _ = reader.read_exact(&mut body);
                }
                    let body = String::from_utf8_lossy(&body).to_string();

                let method = request_line.split_whitespace().next().unwrap_or("").to_string();
                let path = request_line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/")
                    .to_string();

                let (status, payload, raw) = if path == "/v1/images/generations" && method == "POST" {
                    bodies.lock().unwrap().push(body.clone());
                    (
                        200,
                        format!(
                            r#"{{"created":1795844755,"data":[{{"url":"http://127.0.0.1:{port}/mock/out.png"}}],"id":"job_mock_img","status":"processing"}}"#
                        ),
                        None,
                    )
                } else if path == "/v1/jobs/job_mock_img" {
                    let n = poll_count.fetch_add(1, Ordering::SeqCst);
                    if n == 0 {
                        (
                            200,
                            format!(r#"{{"id":"job_mock_img","status":{{"state":"in_progress"}}}}"#),
                            None,
                        )
                    } else {
                        (
                            200,
                            format!(r#"{{"id":"job_mock_img","status":{{"state":"completed"}}}}"#),
                            None,
                        )
                    }
                } else if path == "/mock/out.png" {
                    (200, String::new(), Some(image_bytes.as_ref().clone()))
                } else if path.starts_with("/v1/jobs") && method == "POST" {
                    bodies.lock().unwrap().push(body.clone());
                    (
                        200,
                        format!(r#"{{"id":"job_mock_1","status":{{"state":"queued"}}}}"#),
                        None,
                    )
                } else if path == "/v1/jobs/job_mock_1" {
                    let n = poll_count.fetch_add(1, Ordering::SeqCst);
                    if n == 0 {
                        (
                            200,
                            format!(r#"{{"id":"job_mock_1","status":{{"state":"in_progress"}}}}"#),
                            None,
                        )
                    } else {
                        (
                            200,
                            format!(
                                r#"{{"id":"job_mock_1","status":{{"state":"completed","outputs":[{{"url":"http://127.0.0.1:{port}/mock/out.mp4","mime":"video/mp4","size_bytes":{n}}}]}},"usage":{{"kind":"video","duration_ms":5000,"width":320,"height":240,"fps":24,"generated_audio":true}}}}"#,
                                n = video_bytes.len()
                            ),
                            None,
                        )
                    }
                } else if path == "/mock/out.mp4" {
                    (200, String::new(), Some(video_bytes.as_ref().clone()))
                } else {
                    (404, format!(r#"{{"error":"not_found"}}"#), None)
                };

                let (ctype, body_bytes) = match raw {
                    Some(bytes) => ("video/mp4".to_string(), bytes),
                    None => ("application/json".to_string(), payload.into_bytes()),
                };
                let header = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body_bytes.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body_bytes);
                let _ = stream.flush();
            });
        }
    });

    Mock { port, poll_count, bodies }
}

/// 用 ffmpeg 造一段测试视频。
fn make_test_video(path: &Path) -> Vec<u8> {
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-y", "-v", "error", "-f", "lavfi", "-i", "testsrc=size=320x240:rate=24:duration=2",
            "-f", "lavfi", "-i", "sine=frequency=440:duration=2", "-c:v", "libx264", "-pix_fmt",
            "yuv420p", "-c:a", "aac", "-shortest",
        ])
        .arg(path)
        .status()
        .expect("调用 ffmpeg 失败");
    assert!(status.success(), "ffmpeg 造测试视频失败");
    std::fs::read(path).unwrap()
}

fn now() -> String {
    "2026-11-28T00:00:00Z".to_string()
}

fn state_for(rt: &tokio::runtime::Runtime, data_dir: &Path, base_url: &str) -> AppState {
    let db = rt
        .block_on(Db::open(&data_dir.join("manju.db")))
        .expect("打开数据库");
    let mut settings = Settings::default();
    settings.qishu_base_url = base_url.to_string();
    settings.qishu_api_key = "mock-key".to_string();
    settings.poll_interval_secs = 1;
    AppState {
        db,
        data_dir: data_dir.to_path_buf(),
        settings: Arc::new(tokio::sync::RwLock::new(settings)),
    }
}

/// 单个 runtime 跑完全程。
///
/// 注意：SQLx 连接池是在创建它的 runtime 上跑后台任务的。
/// 如果每个 `block_on` 都新建 runtime，第一个 runtime 一销毁，池就废了
/// （查询会静默失败）。所以整个测试必须共用一个 runtime。
fn make_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

#[test]
fn end_to_end_scene_to_final_video() {
    let tmp = tempfile::tempdir().unwrap();
    let data_dir = tmp.path().to_path_buf();

    // 测试视频
    let video_path = tmp.path().join("src.mp4");
    let bytes = make_test_video(&video_path);
    let mock = start_mock(Arc::new(bytes));
    let base_url = format!("http://127.0.0.1:{}", mock.port);

    // 参考图
    let ref_path = tmp.path().join("ref.png");
    use base64::Engine;
    std::fs::write(
        &ref_path,
        base64::engine::general_purpose::STANDARD.decode(TINY_PNG).unwrap(),
    )
    .unwrap();

    let rt = make_runtime();
    let state = state_for(&rt, &data_dir, &base_url);

    // 项目 + 两个分镜
    rt.block_on(async {
        state.db.create_project("p1", "测试项目", "16:9", &now()).await.unwrap();
        state
            .db
            .create_scene("s1", "p1", 1, 0, "第一镜", "女孩推开门", 5, &now())
            .await
            .unwrap();
        state
            .db
            .create_scene("s2", "p1", 1, 1, "第二镜", "她走进来", 5, &now())
            .await
            .unwrap();

        state
            .db
            .add_reference(
                "r1",
                "s1",
                "subject",
                &ref_path.to_string_lossy(),
                "林小满",
                &now(),
            )
            .await
            .unwrap();

        // 写英文执行稿
        state
            .db
            .update_scene_prompts(
                "s1",
                "女孩推开门",
                "[Shot 1] The girl in <Picture 1> pushes the door open.",
                5,
                &now(),
            )
            .await
            .unwrap();
        state
            .db
            .update_scene_prompts("s2", "她走进来", "[Shot 1] She walks in.", 5, &now())
            .await
            .unwrap();
    });

    // 第一镜：提交 + 轮询 + 下载
    rt.block_on(async {
        let prompt = "[Shot 1] The girl in <Picture 1> pushes the door open.";
        let candidate_id = worker::create_pending_candidate(&state, "s1", prompt)
            .await
            .unwrap();
        assert_eq!(candidate_id.len(), 36);

        // 第一轮：提交
        let actions = worker::tick(&state, None).await;
        assert!(actions.iter().any(|a| a.contains("已提交")), "actions={actions:?}");

        let c = state.db.get_candidate(&candidate_id).await.unwrap();
        assert_eq!(c.provider_job_id.as_deref(), Some("job_mock_1"));
        assert_eq!(c.status(), schema::models::CandidateStatus::Running);

        // 第二轮：还在生成中（mock 第一次轮询返回 in_progress）
        let actions = worker::tick(&state, None).await;
        assert!(
            !actions.iter().any(|a| a.contains("落盘")),
            "还没完成时不应该有落盘动作，actions={actions:?}"
        );
        let c = state.db.get_candidate(&candidate_id).await.unwrap();
        assert_eq!(c.status(), schema::models::CandidateStatus::Running);

        // 第三轮：轮询到完成并下载
        let actions = worker::tick(&state, None).await;
        assert!(actions.iter().any(|a| a.contains("落盘")), "actions={actions:?}");

        let c = state.db.get_candidate(&candidate_id).await.unwrap();
        assert_eq!(c.status(), schema::models::CandidateStatus::Completed);
        let file_path = c.file_path.clone().unwrap();
        assert!(Path::new(&file_path).exists(), "成片文件应该落盘：{file_path}");
        // ffprobe 探测到的时长与音轨
        assert!(c.duration_secs.unwrap() > 1.0);
        assert_eq!(c.has_audio, Some(true));
        assert_eq!(c.width, Some(320));
        assert_eq!(c.height, Some(240));

        // 场景状态变成 ready
        let scene = state.db.get_scene("s1").await.unwrap();
        assert_eq!(scene.status(), schema::models::SceneStatus::Ready);

        // 选定
        state.db.select_candidate(&candidate_id, &now()).await.unwrap();
        let scene = state.db.get_scene("s1").await.unwrap();
        assert_eq!(scene.selected_candidate_id.as_deref(), Some(candidate_id.as_str()));
    });

    // 提交内容断言：请求体里应该有 <Picture 1> 与 reference
    let bodies = mock.bodies.lock().unwrap();
    assert_eq!(bodies.len(), 1, "应该只提交了一次");
    let body = &bodies[0];
    assert!(body.contains("<Picture 1>"), "body={body}");
    assert!(body.contains("\"model\":\"rsclaw-video-v3\""), "body={body}");
    assert!(body.contains("\"prompt_optimizer\":false"), "body={body}");
    assert!(body.contains("\"role\":\"subject\""), "body={body}");
    assert!(body.contains("data:image/png;base64,"), "body={body}");
    drop(bodies);

    // 第二镜：直接造一个已完成的候选（省一次轮询）
    rt.block_on(async {
        let src = tmp.path().join("src.mp4");
        let dest = data_dir
            .join("projects")
            .join("p1")
            .join("videos")
            .join("c2.mp4");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::copy(&src, &dest).unwrap();
        state
            .db
            .create_candidate("c2", "s2", "qishu", Some("job_mock_2"), "p", &now())
            .await
            .unwrap();
        state
            .db
            .complete_candidate("c2", &dest.to_string_lossy(), 2.0, true, 320, 240, &now())
            .await
            .unwrap();
        state.db.select_candidate("c2", &now()).await.unwrap();
    });

    // 合并成片
    let merged = rt.block_on(async {
        let scenes = state.db.list_scenes("p1").await.unwrap();
        let mut clips = Vec::new();
        for s in scenes {
            let cid = s.selected_candidate_id.clone().unwrap();
            let c = state.db.get_candidate(&cid).await.unwrap();
            clips.push(manju_core::probe(Path::new(c.file_path.as_ref().unwrap())).unwrap());
        }
        assert_eq!(clips.len(), 2);
        let out = data_dir.join("final.mp4");
        manju_core::merge(&clips, &out).unwrap()
    });
    assert!(merged.path.exists());
    assert!(merged.has_audio, "合并后应该有音轨");
    assert!(
        (merged.duration - 4.0).abs() < 1.0,
        "两段 2 秒合成应该接近 4 秒，实际 {}",
        merged.duration
    );
    assert!(mock.poll_count.load(Ordering::SeqCst) >= 2, "应该至少轮询过两次");
}

/// 生图端到端：分镜 → 文生图 → 轮询 → 下载落盘 → 选定为参考图。
#[test]
fn end_to_end_scene_image() {
    let tmp = tempfile::tempdir().unwrap();
    let data_dir = tmp.path().to_path_buf();

    // 一张 1×1 PNG 当作「云端出的图」
    use base64::Engine;
    let png = base64::engine::general_purpose::STANDARD.decode(TINY_PNG).unwrap();

    let video_path = tmp.path().join("src.mp4");
    let video_bytes = make_test_video(&video_path);
    let mock = start_mock_with_image(Arc::new(video_bytes), Arc::new(png));
    let base_url = format!("http://127.0.0.1:{}", mock.port);

    let rt = make_runtime();
    let state = state_for(&rt, &data_dir, &base_url);

    rt.block_on(async {
        state.db.create_project("p1", "生图项目", "9:16", &now()).await.unwrap();
        state
            .db
            .create_scene("s1", "p1", 1, 0, "第一镜", "一个红卡", 5, &now())
            .await
            .unwrap();
    });

    // 提交生图
    let (request, prompt) = rt
        .block_on(worker::build_image_request(&state, "s1"))
        .unwrap();
    assert_eq!(request.size, "720x1280", "9:16 应该换算成 720x1280");
    assert_eq!(request.quality, "medium");
    assert_eq!(prompt, "一个红卡");
    assert!(request.validate().is_ok());

    let image_id = rt
        .block_on(worker::create_pending_image(
            &state,
            "s1",
            &prompt,
            &request.size,
            &request.quality,
        ))
        .unwrap();

    // 第一轮：提交
    let actions = rt.block_on(worker::tick(&state, None));
    assert!(
        actions.iter().any(|a| a.contains("画面已提交")),
        "actions={actions:?}"
    );
    let img = rt.block_on(state.db.get_image(&image_id)).unwrap();
    assert_eq!(img.provider_job_id.as_deref(), Some("job_mock_img"));
    assert_eq!(img.status(), schema::models::CandidateStatus::Running);
    assert_eq!(img.image_url.as_deref(), Some(&format!("{base_url}/mock/out.png")[..]));

    // 第二轮：还在生成中，不该有落盘
    let actions = rt.block_on(worker::tick(&state, None));
    assert!(
        !actions.iter().any(|a| a.contains("画面已落盘")),
        "还没完成时不应该落盘，actions={actions:?}"
    );

    // 第三轮：完成并下载
    let actions = rt.block_on(worker::tick(&state, None));
    assert!(
        actions.iter().any(|a| a.contains("画面已落盘")),
        "actions={actions:?}"
    );

    let img = rt.block_on(state.db.get_image(&image_id)).unwrap();
    assert_eq!(img.status(), schema::models::CandidateStatus::Completed);
    let path = PathBuf::from(img.file_path.clone().unwrap());
    assert!(path.exists(), "画面文件应该落盘：{}", path.display());
    assert_eq!(img.width, Some(1), "1×1 的 PNG");
    assert_eq!(img.height, Some(1));

    // 提交内容断言：请求体是扁平的，带中文提示词和尺寸
    let bodies = mock.bodies.lock().unwrap();
    assert_eq!(bodies.len(), 1, "应该只提交了一次");
    let body = &bodies[0];
    assert!(body.contains("\"model\":\"rsclaw-image-v3\""), "body={body}");
    assert!(body.contains("\"prompt\":\"一个红卡\""), "body={body}");
    assert!(body.contains("\"size\":\"720x1280\""), "body={body}");
    assert!(body.contains("\"quality\":\"medium\""), "body={body}");
    assert!(!body.contains("\"kind\""), "生图请求不是 kind 包裹的：{body}");
    drop(bodies);

    // 选定
    rt.block_on(async {
        state.db.select_image(&image_id, &now()).await.unwrap();
        let imgs = state.db.list_images("s1").await.unwrap();
        assert_eq!(imgs.iter().filter(|i| i.selected == 1).count(), 1);
    });

    // 当参考图：角色是 scene，指向同一个文件
    let r = rt
        .block_on(worker::use_image_as_reference(&state, &image_id))
        .unwrap();
    assert_eq!(r.role, "scene");
    assert_eq!(r.file_path, img.file_path.clone().unwrap());
    assert_eq!(r.label, "分镜画面");

    let refs = rt.block_on(state.db.list_references("s1")).unwrap();
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0].id, r.id);

    // 没生成完的画面不能当参考图
    let pending_id = rt
        .block_on(worker::create_pending_image(
            &state,
            "s1",
            "另一个提示词",
            "1024x1024",
            "low",
        ))
        .unwrap();
    let err = rt
        .block_on(worker::use_image_as_reference(&state, &pending_id))
        .unwrap_err();
    assert!(err.contains("还没生成完"), "err={err}");
}
