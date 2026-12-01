//! 旧动作编写/修复链本地 mock：不出网，不调用付费 API。
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use manju_core::h3::H3Scene;
use manju_service::{drama, state::{AppState, Settings}};
use schema::Db;

async fn run(always_invalid: bool) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let requests = Arc::new(Mutex::new(Vec::<serde_json::Value>::new()));
    let captured = requests.clone();
    std::thread::spawn(move || {
        let mut writer_calls = 0;
        for mut stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.starts_with("POST /chat/completions ") || line.starts_with("POST /v1/chat/completions "), "{line}");
            let mut length = 0;
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line.trim().is_empty() { break; }
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse::<usize>().unwrap();
                }
            }
            let mut bytes = vec![0; length];
            reader.read_exact(&mut bytes).unwrap();
            let request: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let system = request["messages"][0]["content"].as_str().unwrap();
            let answer = if system.starts_with("你是 MiniMax H3 Ref2VA") {
                writer_calls += 1;
                assert!(system.contains("动作与反馈必须属于正确主体"));
                assert!(system.contains("跨Shot只换机位，不重启动作"));
                if always_invalid || writer_calls == 1 {
                    "[Shot 1] Sanmao swings down.〔P01〕"
                } else {
                    "[Shot 1] Sanmao swings down.〔P01〕 Waizui goes limp.〔P02〕"
                }
            } else { "{}" };
            captured.lock().unwrap().push(request);
            let chunk = serde_json::json!({"choices":[{"delta":{"content":answer}}]});
            let stop = serde_json::json!({"choices":[{"delta":{},"finish_reason":"stop"}]});
            let body = format!("data: {chunk}\n\ndata: {stop}\n\ndata: [DONE]\n\n");
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    let tmp = tempfile::tempdir().unwrap();
    let settings = Settings {
        text_base_url: format!("http://127.0.0.1:{port}"),
        text_api_key: "mock-key".into(),
        ..Settings::default()
    };
    let state = AppState {
        db: Db::open(&tmp.path().join("manju.db")).await.unwrap(),
        data_dir: tmp.path().to_path_buf(),
        settings: Arc::new(tokio::sync::RwLock::new(settings)),
    };
    let scene = H3Scene {
        title: "动作回归", content: "三毛挥刀。歪嘴瘫软。", location: "",
        duration_secs: 8, style: "真人写实", dialogues: &[], references: &[],
        unreferenced: &[], visible: &[], blocking: "",
    };
    let result = drama::write_video_prompt(&state, &scene).await;
    let requests = requests.lock().unwrap();
    let writers: Vec<_> = requests.iter().filter(|r| r["messages"][0]["content"].as_str().unwrap().starts_with("你是 MiniMax H3 Ref2VA")).collect();
    assert_eq!(writers.len(), if always_invalid { 3 } else { 2 });
    assert!(writers[0]["messages"][1]["content"].as_str().unwrap().contains("P02 歪嘴瘫软。"));
    let repair = writers[1]["messages"][1]["content"].as_str().unwrap();
    assert!(repair.starts_with("Rewrite this combat or spell-clash draft"));
    assert!(repair.contains("缺少剧情锚点P02"));
    if always_invalid {
        assert!(result.unwrap_err().contains("修了 2 次仍不合格"));
        assert_eq!(requests.len(), 3, "失败后不再调用导演简报或任何其他 API");
    } else {
        let prompt = result.unwrap();
        assert!(prompt.contains("Sanmao swings down."));
        assert!(prompt.contains("Waizui goes limp."));
        assert!(!prompt.contains("P01") && !prompt.contains("P02"));
        for r in requests.iter().skip(2) {
            assert!(!r.to_string().contains("P01"), "锚点不能进入下游简报");
        }
    }
}

#[tokio::test]
async fn action_repair_uses_old_skill_and_strips_anchors() { run(false).await; }

#[tokio::test]
async fn action_repair_stops_after_two_failures() { run(true).await; }
