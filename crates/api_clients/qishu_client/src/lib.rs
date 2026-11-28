//! 栖枢云算力 provider（视频）。
//!
//! 契约来自 2026-11-23 的实测（见 `docs/2026-11-17-云算力版本方案.md` 9.1 节）：
//!
//! - Base URL：`https://art.qishu.chenganhd.cn/api/gen`
//!   （官网写的 `https://qishu.duoduoyun.work/api/gen` 用同一把 Key 一律 401）
//! - 提交 `POST {BASE}/v1/jobs`，轮询 `GET {BASE}/v1/jobs/{id}`，取消 `DELETE {BASE}/v1/jobs/{id}`
//! - `Idempotency-Key` 传同一个值会复用同一个 job，不会重复建任务
//! - 成片 URL 免鉴权，直接 GET 就能下
//!
//! 实测细节：成片要等 5–10 分钟；提交阶段不拦大部分字段，所以本地校验很重要。

pub mod error;
pub mod image_request;
pub mod request;
pub mod response;

use std::path::Path;

pub use error::QishuError;
pub use image_request::{ImageRequest, IMAGE_MODEL, IMAGE_QUALITIES};
pub use request::{Frames, ImageAsset, Reference, ValidationError, VideoRequest};
pub use response::{ImageSubmission, Job, JobState, JobStatus, Output, Usage};

/// 官方文档里写的 Base URL，实测一律 401，不要用。
pub const BASE_URL_FROM_DOCS: &str = "https://qishu.duoduoyun.work/api/gen";
/// 实测可用的 Base URL。
pub const DEFAULT_BASE_URL: &str = "https://art.qishu.chenganhd.cn/api/gen";

/// 栖枢视频客户端。
#[derive(Clone, Debug)]
pub struct QishuClient {
    base_url: String,
    api_key: String,
    http: reqwest::Client,
    /// 下载成片用。成片地址免鉴权，不带 Bearer 更稳。
    anon: reqwest::Client,
}

impl QishuClient {
    /// 新建客户端。`base_url` 传空字符串时用实测可用的默认值。
    pub fn new(base_url: impl Into<String>, api_key: impl Into<String>) -> Result<Self, QishuError> {
        let base_url = {
            let raw = base_url.into();
            if raw.trim().is_empty() {
                DEFAULT_BASE_URL.to_string()
            } else {
                raw.trim().trim_end_matches('/').to_string()
            }
        };
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(120))
            .build()?;
        let anon = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(600))
            .build()?;
        Ok(Self { base_url, api_key: api_key.into(), http, anon })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// 提交一个视频任务，返回云端 job id。
    ///
    /// `idempotency_key` 传本地 task_id：同一个键重复提交会返回同一个 job，
    /// 所以「提交时网络断了，重发一次」是安全的。
    pub async fn submit(
        &self,
        req: &VideoRequest,
        idempotency_key: Option<&str>,
    ) -> Result<String, QishuError> {
        req.validate().map_err(|e| QishuError::Validation(e.0))?;

        let mut builder = self
            .http
            .post(format!("{}/v1/jobs", self.base_url))
            .bearer_auth(&self.api_key)
            .json(&req.to_body());
        if let Some(key) = idempotency_key {
            builder = builder.header("Idempotency-Key", key);
        }

        let resp = builder.send().await?;
        let status = resp.status();
        let body = resp.text().await?;
        if !status.is_success() {
            return Err(QishuError::http(status.as_u16(), response::parse_error_body(&body)));
        }
        let job: Job = serde_json::from_str(&body)
            .map_err(|e| QishuError::Decode(format!("解析提交响应失败：{e}；原文前 300 字：{}", &body.chars().take(300).collect::<String>())))?;
        Ok(job.id)
    }

    /// 查询任务状态。
    pub async fn poll(&self, job_id: &str) -> Result<Job, QishuError> {
        let resp = self
            .http
            .get(format!("{}/v1/jobs/{job_id}", self.base_url))
            .bearer_auth(&self.api_key)
            .send()
            .await?;
        let status = resp.status();
        let body = resp.text().await?;
        if !status.is_success() {
            return Err(QishuError::http(status.as_u16(), response::parse_error_body(&body)));
        }
        serde_json::from_str(&body)
            .map_err(|e| QishuError::Decode(format!("解析轮询响应失败：{e}")))
    }

    /// 取消任务。幂等：重复取消也返回成功。
    pub async fn cancel(&self, job_id: &str) -> Result<(), QishuError> {
        let resp = self
            .http
            .delete(format!("{}/v1/jobs/{job_id}", self.base_url))
            .bearer_auth(&self.api_key)
            .send()
            .await?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(QishuError::http(status.as_u16(), response::parse_error_body(&body)));
        }
        Ok(())
    }

    /// 下载成片到本地文件，返回字节数。
    ///
    /// 成片地址（`/v1/videos/<id>/content`）实测免鉴权，所以不带 Bearer。
    pub async fn download(&self, url: &str, dest: &Path) -> Result<u64, QishuError> {
        let resp = self.anon.get(url).send().await?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(QishuError::http(status.as_u16(), response::parse_error_body(&body)));
        }
        let bytes = resp.bytes().await?;
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(dest, &bytes)?;
        Ok(bytes.len() as u64)
    }

    // ---------------- 文生图 ----------------

    /// 提交一个文生图任务。
    ///
    /// 走 OpenAI Images 兼容形状 `POST /v1/images/generations`。返回里同时有
    /// 任务 id（拿去 `GET /v1/jobs/{id}` 轮询）和图片地址（生成期间 GET 返回 409）。
    pub async fn submit_image(
        &self,
        req: &ImageRequest,
        idempotency_key: Option<&str>,
    ) -> Result<ImageSubmission, QishuError> {
        req.validate().map_err(|e| QishuError::Validation(e.0))?;

        let mut builder = self
            .http
            .post(format!("{}/v1/images/generations", self.base_url))
            .bearer_auth(&self.api_key)
            .json(&req.to_body());
        if let Some(key) = idempotency_key {
            builder = builder.header("Idempotency-Key", key);
        }

        let resp = builder.send().await?;
        let status = resp.status();
        let body = resp.text().await?;
        if !status.is_success() {
            return Err(QishuError::http(status.as_u16(), response::parse_error_body(&body)));
        }
        serde_json::from_str(&body).map_err(|e| {
            QishuError::Decode(format!(
                "解析生图提交响应失败：{e}；原文前 300 字：{}",
                body.chars().take(300).collect::<String>()
            ))
        })
    }

    /// 下载图片。
    ///
    /// 实测：生成期间 GET 图片地址返回 **409**（表示还在生成，不是错误），
    /// 生成完成后返回 200 PNG。图片地址免鉴权，所以不带 Bearer。
    pub async fn download_image(&self, url: &str, dest: &Path) -> Result<u64, QishuError> {
        let resp = self.anon.get(url).send().await?;
        let status = resp.status();
        if status.as_u16() == 409 {
            return Err(QishuError::ImageNotReady);
        }
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(QishuError::http(status.as_u16(), response::parse_error_body(&body)));
        }
        let bytes = resp.bytes().await?;
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(dest, &bytes)?;
        Ok(bytes.len() as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    /// 起一个一次性 HTTP 服务，按请求顺序回放预设响应。
    fn spawn_mock(responses: Vec<(&'static str, &'static str, u16, &'static str)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (_method, _path, status, body) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                // 读到空行（请求头结束）
                let mut content_length = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 {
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
                let mut body_buf = vec![0u8; content_length];
                if content_length > 0 {
                    std::io::Read::read_exact(&mut reader, &mut body_buf).unwrap();
                }
                seen.push(String::from_utf8_lossy(&body_buf).to_string());

                let resp = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(resp.as_bytes()).unwrap();
                stream.flush().unwrap();
            }
            seen
        });
        (format!("http://127.0.0.1:{port}"), handle)
    }

    #[tokio::test]
    async fn submit_returns_job_id() {
        let (base, handle) = spawn_mock(vec![(
            "POST",
            "/v1/jobs",
            200,
            r#"{"id":"job_123","status":{"state":"queued"}}"#,
        )]);
        let client = QishuClient::new(base, "sk-test").unwrap();
        let req = VideoRequest { prompt: "hi".into(), ..Default::default() };
        let job_id = client.submit(&req, Some("task-1")).await.unwrap();
        assert_eq!(job_id, "job_123");
        let seen = handle.join().unwrap();
        // 请求体里要有 kind.prompt
        assert!(seen[0].contains("\"prompt\":\"hi\""), "body={}", seen[0]);
        assert!(seen[0].contains("\"model\":\"rsclaw-video-v3\""), "body={}", seen[0]);
        assert!(seen[0].contains("\"prompt_optimizer\":false"), "body={}", seen[0]);
    }

    #[tokio::test]
    async fn submit_400_yields_readable_error() {
        let (base, _handle) = spawn_mock(vec![(
            "POST",
            "/v1/jobs",
            400,
            r#"{"error":{"type":"invalid_request","code":"invalid_request","message":"invalid `duration_secs`: must be at least 4"}}"#,
        )]);
        let client = QishuClient::new(base, "sk-test").unwrap();
        let req = VideoRequest { prompt: "hi".into(), ..Default::default() };
        match client.submit(&req, None).await {
            Err(QishuError::Http { status, code, message }) => {
                assert_eq!(status, 400);
                assert_eq!(code.as_deref(), Some("invalid_request"));
                assert!(message.contains("must be at least 4"), "message={message}");
            }
            other => panic!("期望 HTTP 错误，实际 {other:?}"),
        }
    }

    #[tokio::test]
    async fn local_validation_blocks_request() {
        let (base, handle) = spawn_mock(vec![]);
        let client = QishuClient::new(base, "sk-test").unwrap();
        let req = VideoRequest { prompt: "hi".into(), duration_secs: 3, ..Default::default() };
        match client.submit(&req, None).await {
            Err(QishuError::Validation(msg)) => assert!(msg.contains("时长")),
            other => panic!("期望本地校验失败，实际 {other:?}"),
        }
        // 服务端没有收到任何请求
        drop(handle);
    }

    #[tokio::test]
    async fn poll_parses_completed() {
        let (base, _handle) = spawn_mock(vec![(
            "GET",
            "/v1/jobs/job_9",
            200,
            r#"{"id":"job_9","status":{"state":"completed","outputs":[{"url":"https://x/content"}]}}"#,
        )]);
        let client = QishuClient::new(base, "sk-test").unwrap();
        let job = client.poll("job_9").await.unwrap();
        assert_eq!(job.state(), JobState::Completed);
        assert_eq!(job.output_url(), Some("https://x/content"));
    }

    #[tokio::test]
    async fn download_writes_file() {
        let (base, _handle) = spawn_mock(vec![(
            "GET",
            "/content",
            200,
            "not-json-but-bytes",
        )]);
        let client = QishuClient::new(&base, "sk-test").unwrap();
        let dir = std::env::temp_dir().join("qishu_client_test_download");
        let dest = dir.join("out.mp4");
        let _ = std::fs::remove_file(&dest);
        let n = client
            .download(&format!("{}/content", base), &dest)
            .await
            .unwrap();
        assert_eq!(n, 18);
        assert!(dest.exists());
        let _ = std::fs::remove_file(&dest);
    }

    #[test]
    fn base_url_trims_trailing_slash() {
        let c = QishuClient::new("https://x/api/gen/", "k").unwrap();
        assert_eq!(c.base_url(), "https://x/api/gen");
        let c = QishuClient::new("", "k").unwrap();
        assert_eq!(c.base_url(), DEFAULT_BASE_URL);
    }

    #[tokio::test]
    async fn submit_image_returns_job_id_and_url() {
        let (base, handle) = spawn_mock(vec![(
            "POST",
            "/v1/images/generations",
            200,
            r#"{"created":1795844755,"data":[{"url":"https://api.x/v1/images/job_abc/content"}],"id":"job_abc","status":"processing"}"#,
        )]);
        let client = QishuClient::new(base, "sk-test").unwrap();
        let req = ImageRequest {
            prompt: "a red card".into(),
            size: "1024x1024".into(),
            quality: "low".into(),
            ..Default::default()
        };
        let sub = client.submit_image(&req, Some("img-1")).await.unwrap();
        assert_eq!(sub.job_id(), Some("job_abc"));
        assert_eq!(sub.image_url(), Some("https://api.x/v1/images/job_abc/content"));
        let seen = handle.join().unwrap();
        assert!(seen[0].contains("\"model\":\"rsclaw-image-v3\""), "body={}", seen[0]);
        assert!(seen[0].contains("\"size\":\"1024x1024\""), "body={}", seen[0]);
        assert!(seen[0].contains("\"quality\":\"low\""), "body={}", seen[0]);
    }

    #[tokio::test]
    async fn download_image_409_means_not_ready() {
        let (base, _handle) = spawn_mock(vec![(
            "GET",
            "/content",
            409,
            r#"{"error":"image is still generating"}"#,
        )]);
        let client = QishuClient::new(&base, "sk-test").unwrap();
        let dest = std::env::temp_dir().join("qishu_client_test_img.png");
        match client.download_image(&format!("{}/content", base), &dest).await {
            Err(QishuError::ImageNotReady) => {}
            other => panic!("期望 ImageNotReady，实际 {other:?}"),
        }
    }

    #[tokio::test]
    async fn download_image_writes_png() {
        let (base, _handle) = spawn_mock(vec![("GET", "/content", 200, "png-bytes")]);
        let client = QishuClient::new(&base, "sk-test").unwrap();
        let dest = std::env::temp_dir().join("qishu_client_test_img_ok.png");
        let _ = std::fs::remove_file(&dest);
        let n = client
            .download_image(&format!("{}/content", base), &dest)
            .await
            .unwrap();
        assert_eq!(n, 9);
        assert!(dest.exists());
        let _ = std::fs::remove_file(&dest);
    }
}
