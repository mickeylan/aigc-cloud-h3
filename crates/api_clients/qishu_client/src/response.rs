//! 栖枢响应解析：Job 对象与两种形态的错误体。

use serde::Deserialize;

/// 任务状态。
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    InProgress,
    Completed,
    Failed,
    Cancelled,
    /// 服务端以后加新状态时不要崩。
    #[serde(other)]
    Unknown,
}

impl JobState {
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            JobState::Completed | JobState::Failed | JobState::Cancelled | JobState::Unknown
        )
    }
}

/// 成片输出。
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Output {
    pub url: String,
    #[serde(default)]
    pub mime: Option<String>,
    #[serde(default)]
    pub size_bytes: Option<u64>,
}

/// Job 状态体。
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct JobStatus {
    pub state: JobState,
    #[serde(default)]
    pub outputs: Option<Vec<Output>>,
}

/// 计费/用量信息。任务失败时可能整块缺失。
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Usage {
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub width: Option<u64>,
    #[serde(default)]
    pub height: Option<u64>,
    #[serde(default)]
    pub fps: Option<u64>,
    #[serde(default)]
    pub generated_audio: Option<bool>,
}

/// 一个 Job。提交接口返回它，轮询接口也返回它。
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Job {
    pub id: String,
    #[serde(default)]
    pub status: Option<JobStatus>,
    #[serde(default)]
    pub usage: Option<Usage>,
    #[serde(default)]
    pub created_at: Option<i64>,
    #[serde(default)]
    pub updated_at: Option<i64>,
}

impl Job {
    /// 成片地址。`completed` 时通常有。
    pub fn output_url(&self) -> Option<&str> {
        self.status
            .as_ref()?
            .outputs
            .as_ref()?
            .first()
            .map(|o| o.url.as_str())
    }

    pub fn state(&self) -> JobState {
        self.status
            .as_ref()
            .map(|s| s.state.clone())
            .unwrap_or(JobState::Unknown)
    }
}

/// 文生图提交响应（OpenAI Images 形状）。
///
/// 实测返回：
/// `{"created":1795844755,"data":[{"url":"https://api.qishu.chenganhd.cn/v1/images/job_xxx/content"}],
///   "id":"job_db82c617bfc14e35a62e0e5fe4580a07","status":"processing"}`
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ImageSubmission {
    /// 任务 id，形态是 `job_...`，用来轮询 `GET /v1/jobs/{id}`。
    #[serde(default)]
    pub id: Option<String>,
    /// 兼容个别部署返回 `job_id`。
    #[serde(default)]
    pub job_id: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub created: Option<i64>,
    #[serde(default)]
    pub data: Option<Vec<ImageData>>,
}

/// `data[]` 里的一项。目前只有 `url`。
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ImageData {
    pub url: String,
}

impl ImageSubmission {
    /// 任务 id。两种字段名都兼容。
    pub fn job_id(&self) -> Option<&str> {
        self.id.as_deref().or(self.job_id.as_deref())
    }

    /// 图片地址。生成期间 GET 它会返回 409。
    pub fn image_url(&self) -> Option<&str> {
        self.data.as_ref()?.first().map(|d| d.url.as_str())
    }
}

/// 从错误体里抽出来的错误信息。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrorDetail {
    /// 机器可读的码，例如 `invalid_request`、`unsupported_resolution`。
    pub code: Option<String>,
    /// 人可读的消息。
    pub message: String,
}

/// 解析栖枢的错误体。实测有两种形态，都要兼容：
///
/// 1. `{"error":{"type":"invalid_request","code":"invalid_request","message":"..."}}`
/// 2. `{"error":"unsupported_aspect_ratio","supported":["16:9", ...]}`
///
/// 另外兼容 `{"detail":"..."}`（部分网关风格）。
pub fn parse_error_body(body: &str) -> ErrorDetail {
    let fallback = || ErrorDetail {
        code: None,
        message: body.chars().take(400).collect::<String>(),
    };
    let value: serde_json::Value = match serde_json::from_str(body) {
        Ok(v) => v,
        Err(_) => return fallback(),
    };

    match value.get("error") {
        // 形态 1：error 是对象
        Some(serde_json::Value::Object(map)) => {
            let code = map
                .get("code")
                .and_then(|v| v.as_str())
                .or_else(|| map.get("type").and_then(|v| v.as_str()))
                .map(|s| s.to_string());
            let message = map
                .get("message")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| code.clone().unwrap_or_else(|| "未知错误".into()));
            ErrorDetail { code, message }
        }
        // 形态 2：error 是字符串
        Some(serde_json::Value::String(code)) => {
            let mut message = code.clone();
            if let Some(supported) = value.get("supported").and_then(|v| v.as_array()) {
                let list: Vec<&str> = supported.iter().filter_map(|v| v.as_str()).collect();
                if !list.is_empty() {
                    message = format!("{code}（支持：{}）", list.join(", "));
                }
            }
            ErrorDetail { code: Some(code.clone()), message }
        }
        _ => {
            if let Some(detail) = value.get("detail").and_then(|v| v.as_str()) {
                ErrorDetail { code: None, message: detail.to_string() }
            } else if let Some(msg) = value.get("message").and_then(|v| v.as_str()) {
                ErrorDetail { code: None, message: msg.to_string() }
            } else {
                fallback()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_object_shaped_error_body() {
        let body = r#"{"error":{"type":"authentication_error","code":"invalid_api_key","message":"invalid api key"}}"#;
        let e = parse_error_body(body);
        assert_eq!(e.code.as_deref(), Some("invalid_api_key"));
        assert_eq!(e.message, "invalid api key");
    }

    #[test]
    fn parse_string_shaped_error_body() {
        let body = r#"{"error":"unsupported_aspect_ratio","supported":["16:9","9:16"]}"#;
        let e = parse_error_body(body);
        assert_eq!(e.code.as_deref(), Some("unsupported_aspect_ratio"));
        assert!(e.message.contains("16:9"));
    }

    #[test]
    fn parse_non_json_body_fallback() {
        let e = parse_error_body("<html>502</html>");
        assert!(e.message.contains("502"));
    }

    #[test]
    fn parse_completed_job() {
        let body = r#"{
          "id":"job_abc",
          "status":{"state":"completed","outputs":[{"url":"https://x/content","mime":"video/mp4","size_bytes":123}]},
          "usage":{"kind":"video","duration_ms":5166,"width":864,"height":480,"fps":24,"generated_audio":true}
        }"#;
        let job: Job = serde_json::from_str(body).unwrap();
        assert_eq!(job.id, "job_abc");
        assert_eq!(job.state(), JobState::Completed);
        assert_eq!(job.output_url(), Some("https://x/content"));
        assert_eq!(job.usage.unwrap().generated_audio, Some(true));
    }

    #[test]
    fn parse_failed_job_without_usage() {
        let body = r#"{"id":"job_x","status":{"state":"failed"}}"#;
        let job: Job = serde_json::from_str(body).unwrap();
        assert_eq!(job.state(), JobState::Failed);
        assert!(job.usage.is_none());
        assert!(job.output_url().is_none());
    }

    #[test]
    fn unknown_state_does_not_panic() {
        let body = r#"{"id":"job_x","status":{"state":"weird_new_state"}}"#;
        let job: Job = serde_json::from_str(body).unwrap();
        assert_eq!(job.state(), JobState::Unknown);
    }

    #[test]
    fn parse_image_submission() {
        let body = r#"{
          "created":1795844755,
          "data":[{"url":"https://api.qishu.chenganhd.cn/v1/images/job_abc/content"}],
          "id":"job_abc",
          "status":"processing"
        }"#;
        let s: ImageSubmission = serde_json::from_str(body).unwrap();
        assert_eq!(s.job_id(), Some("job_abc"));
        assert_eq!(s.status.as_deref(), Some("processing"));
        assert_eq!(
            s.image_url(),
            Some("https://api.qishu.chenganhd.cn/v1/images/job_abc/content")
        );
    }

    #[test]
    fn image_submission_tolerates_missing_fields() {
        let s: ImageSubmission = serde_json::from_str(r#"{"status":"processing"}"#).unwrap();
        assert!(s.job_id().is_none());
        assert!(s.image_url().is_none());
    }
}
