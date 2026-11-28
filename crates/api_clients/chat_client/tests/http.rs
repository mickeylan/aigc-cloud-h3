//! 真实 HTTP 往返（本地 TcpListener 假服务器），覆盖 SSE / 非流式 / 断流 / 非 2xx。

use chat_client::{ChatClient, ChatError, ChatRequest};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// 起一个只回一次的假服务器，返回 base_url 和「收到的请求原文」。
async fn serve_once(
    content_type: &'static str,
    status: &'static str,
    body: String,
) -> (String, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let mut req = Vec::new();
        let mut buf = [0u8; 8192];
        // 读到请求体结束（按 Content-Length）
        loop {
            let n = sock.read(&mut buf).await.unwrap();
            req.extend_from_slice(&buf[..n]);
            let text = String::from_utf8_lossy(&req).to_string();
            if let Some(head_end) = text.find("\r\n\r\n") {
                let len = text[..head_end]
                    .lines()
                    .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap()))
                    .unwrap_or(0);
                if req.len() >= head_end + 4 + len {
                    break;
                }
            }
            if n == 0 {
                break;
            }
        }
        // 不发 Content-Length，靠关连接结束：这样能模拟「流提前断开」
        let head = format!("HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nConnection: close\r\n\r\n");
        sock.write_all(head.as_bytes()).await.unwrap();
        // 分两块写，验证跨块拼接
        let bytes = body.into_bytes();
        let mid = bytes.len() / 2;
        sock.write_all(&bytes[..mid]).await.unwrap();
        sock.flush().await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        sock.write_all(&bytes[mid..]).await.unwrap();
        sock.shutdown().await.ok();
        String::from_utf8_lossy(&req).to_string()
    });
    (format!("http://{addr}"), handle)
}

fn sse(parts: &[&str], done: bool) -> String {
    let mut s = String::new();
    for p in parts {
        s.push_str(&format!("data: {}\n\n", serde_json::json!({"choices":[{"delta":{"content":p}}]})));
    }
    if done {
        s.push_str("data: [DONE]\n\n");
    }
    s
}

#[tokio::test]
async fn sse_round_trip_sends_expected_request() {
    let (base, server) = serve_once("text/event-stream; charset=utf-8", "200 OK", sse(&["<think>嗯</think>", "{\"title\":", "\"重生\"}"], true)).await;
    let client = ChatClient::new(&base, "test-key", 10).unwrap();
    let answer = client.chat(&ChatRequest::new("MiniMax-M3.1-Flash", "只输出 JSON", "选题")).await.unwrap();
    assert_eq!(answer, "{\"title\":\"重生\"}");

    let req = server.await.unwrap();
    assert!(req.starts_with("POST /chat/completions "));
    assert!(req.to_ascii_lowercase().contains("authorization: bearer test-key"));
    assert!(req.contains("\"stream\":true"));
    assert!(req.contains("\"reasoning_split\":true"));
    assert!(!req.contains("\"thinking\""));
}

#[tokio::test]
async fn stream_cut_before_done_is_an_error() {
    let (base, _server) = serve_once("text/event-stream", "200 OK", sse(&["{\"title\":\"半"], false)).await;
    let client = ChatClient::new(&base, "k", 10).unwrap();
    let err = client.chat(&ChatRequest::new("m", "", "u")).await.unwrap_err();
    assert!(matches!(err, ChatError::Incomplete { .. }), "得到 {err:?}");
}

#[tokio::test]
async fn server_ignoring_stream_returns_plain_json() {
    let body = r#"{"choices":[{"message":{"role":"assistant","content":"普通 JSON 答案"}}]}"#.to_string();
    let (base, _server) = serve_once("application/json", "200 OK", body).await;
    let client = ChatClient::new(&base, "k", 10).unwrap();
    assert_eq!(client.chat(&ChatRequest::new("m", "", "u")).await.unwrap(), "普通 JSON 答案");
}

#[tokio::test]
async fn non_2xx_is_http_error_with_status() {
    let (base, _server) = serve_once("application/json", "401 Unauthorized", r#"{"error":{"message":"bad key"}}"#.into()).await;
    let client = ChatClient::new(&base, "k", 10).unwrap();
    match client.chat(&ChatRequest::new("m", "", "u")).await {
        Err(ChatError::Http { status, message }) => {
            assert_eq!(status, 401);
            assert!(message.contains("bad key"));
        }
        other => panic!("应为 Http 401，得到 {other:?}"),
    }
}

#[tokio::test]
async fn length_finish_is_truncated_error() {
    let mut body = sse(&["{\"episodes\":[{\"n\":1"], false);
    body.push_str(&format!("data: {}\n\n", serde_json::json!({"choices":[{"delta":{},"finish_reason":"length"}]})));
    let (base, _server) = serve_once("text/event-stream", "200 OK", body).await;
    let client = ChatClient::new(&base, "k", 10).unwrap();
    let err = client.chat(&ChatRequest::new("m", "", "u")).await.unwrap_err();
    assert!(matches!(err, ChatError::Truncated { received } if received > 0), "得到 {err:?}");

    let plain = r#"{"choices":[{"message":{"content":"{\"a\":"},"finish_reason":"length"}]}"#.to_string();
    let (base, _server) = serve_once("application/json", "200 OK", plain).await;
    let client = ChatClient::new(&base, "k", 10).unwrap();
    assert!(matches!(client.chat(&ChatRequest::new("m", "", "u")).await, Err(ChatError::Truncated { .. })));
}

#[tokio::test]
async fn think_only_answer_is_empty_error() {
    let (base, _server) = serve_once("text/event-stream", "200 OK", sse(&["<think>只想不答</think>"], true)).await;
    let client = ChatClient::new(&base, "k", 10).unwrap();
    assert!(matches!(client.chat(&ChatRequest::new("m", "", "u")).await, Err(ChatError::EmptyAnswer)));
}
