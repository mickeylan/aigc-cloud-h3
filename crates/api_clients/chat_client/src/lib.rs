//! OpenAI 兼容文本模型 provider。剧本、创作方案、角色档案都走它。
//!
//! 默认对接 MiniMax（`https://api.minimax.cn/v1`，型号 `MiniMax-M3.1-Flash`）。
//! 规则照旧仓库 `text_provider.go`：
//!
//! - `POST {base}/chat/completions`，`stream: true`，`Authorization: Bearer <key>`；
//! - 服务端可能忽略 `stream` 返回普通 JSON，按实际 `Content-Type` 解析；
//! - 流在结束信号前断开报错，不返回半截（见 [`sse`]）；
//! - 正文里混进的 `<think>…</think>` 剥掉。
//!
//! MiniMax 专有参数：`reasoning_split: true` 把思考拆到 `reasoning_content`（我们丢弃）；
//! `MiniMax-M3` 可发 `thinking: {"type":"disabled"}` 关思考，`M3.1-Flash` 关不掉，不发。

pub mod error;
pub mod sse;

pub use error::ChatError;
pub use sse::{strip_think_blocks, SseAccumulator};

use serde::Deserialize;

/// MiniMax 国内站。
pub const DEFAULT_BASE_URL: &str = "https://api.minimax.cn/v1";
/// 用户选定的默认型号。
pub const DEFAULT_MODEL: &str = "MiniMax-M3.1-Flash";
/// 一次调用最长等多久。创作方案带 60 KB 方法论、输出长 JSON，要给足。
pub const DEFAULT_TIMEOUT_SECS: u64 = 600;

/// 一次对话请求。
#[derive(Clone, Debug, PartialEq)]
pub struct ChatRequest {
    pub model: String,
    pub system: String,
    pub user: String,
    /// `max_completion_tokens`。MiniMax 的这个上限**包含思考 token**。
    pub max_completion_tokens: Option<u32>,
}

impl ChatRequest {
    pub fn new(model: impl Into<String>, system: impl Into<String>, user: impl Into<String>) -> Self {
        Self {
            model: model.into(),
            system: system.into(),
            user: user.into(),
            max_completion_tokens: None,
        }
    }

    /// 这个型号能不能关思考。只有明确支持的才发 `thinking`，别的型号发了可能被拒。
    pub fn can_disable_thinking(&self) -> bool {
        self.model == "MiniMax-M3"
    }

    pub fn to_body(&self) -> serde_json::Value {
        let mut messages = Vec::new();
        if !self.system.is_empty() {
            messages.push(serde_json::json!({"role": "system", "content": self.system}));
        }
        messages.push(serde_json::json!({"role": "user", "content": self.user}));
        let mut body = serde_json::json!({
            "model": self.model,
            "messages": messages,
            "stream": true,
            "reasoning_split": true,
        });
        if let Some(n) = self.max_completion_tokens {
            body["max_completion_tokens"] = serde_json::json!(n);
        }
        if self.can_disable_thinking() {
            body["thinking"] = serde_json::json!({"type": "disabled"});
        }
        body
    }
}

#[derive(Deserialize)]
struct NonStreamResponse {
    #[serde(default)]
    choices: Vec<NonStreamChoice>,
    #[serde(default)]
    error: Option<serde_json::Value>,
    #[serde(default)]
    base_resp: Option<sse::BaseResp>,
}

#[derive(Deserialize)]
struct NonStreamChoice {
    message: NonStreamMessage,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct NonStreamMessage {
    #[serde(default)]
    content: Option<String>,
}

/// 文本模型客户端。
#[derive(Clone)]
pub struct ChatClient {
    base_url: String,
    api_key: String,
    http: reqwest::Client,
}

// 手写 Debug：Key 不进日志
impl std::fmt::Debug for ChatClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatClient")
            .field("base_url", &self.base_url)
            .field("api_key", &"***")
            .finish()
    }
}

impl ChatClient {
    /// `base_url` 传空字符串时用 MiniMax 默认值。Key 为空直接报未配置。
    pub fn new(base_url: &str, api_key: &str, timeout_secs: u64) -> Result<Self, ChatError> {
        if api_key.trim().is_empty() {
            return Err(ChatError::NotConfigured("请先在设置里填写文本模型 Key".into()));
        }
        let base_url = if base_url.trim().is_empty() {
            DEFAULT_BASE_URL.to_string()
        } else {
            base_url.trim().trim_end_matches('/').to_string()
        };
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(timeout_secs.max(1)))
            .build()?;
        Ok(Self { base_url, api_key: api_key.trim().to_string(), http })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// 发一次对话，返回剥掉思考后的最终答案。
    pub async fn chat(&self, req: &ChatRequest) -> Result<String, ChatError> {
        if req.model.trim().is_empty() {
            return Err(ChatError::NotConfigured("请先在设置里填写文本模型型号".into()));
        }
        let mut resp = self
            .http
            .post(format!("{}/chat/completions", self.base_url))
            .bearer_auth(&self.api_key)
            .header("Accept", "text/event-stream")
            .json(&req.to_body())
            .send()
            .await?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(ChatError::Http { status: status.as_u16(), message: truncate(&body, 300) });
        }

        let is_sse = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.to_ascii_lowercase().starts_with("text/event-stream"));

        let (raw, finish_reason) = if is_sse {
            let mut acc = SseAccumulator::new();
            while let Some(bytes) = resp.chunk().await? {
                if acc.feed(&bytes)? {
                    break; // 收到结束信号就不等 EOF：有的网关不关连接
                }
            }
            let reason = acc.finish_reason().map(|s| s.to_string());
            (acc.finish()?, reason)
        } else {
            let body = resp.text().await?;
            parse_non_stream(&body)?
        };
        if finish_reason.as_deref() == Some("length") {
            return Err(ChatError::Truncated { received: raw.chars().count() });
        }

        let answer = strip_think_blocks(&raw);
        if answer.is_empty() {
            return Err(ChatError::EmptyAnswer);
        }
        Ok(answer)
    }
}

fn parse_non_stream(body: &str) -> Result<(String, Option<String>), ChatError> {
    let out: NonStreamResponse = serde_json::from_str(body)
        .map_err(|e| ChatError::Decode(format!("{e}；原文前 200 字：{}", truncate(body, 200))))?;
    if let Some(err) = out.error.as_ref().filter(|v| !v.is_null()) {
        return Err(ChatError::Api(sse::error_message(err)));
    }
    if let Some(b) = out.base_resp.as_ref().filter(|b| b.status_code != 0) {
        return Err(ChatError::Api(format!("{}（{}）", b.status_msg, b.status_code)));
    }
    let choice = out
        .choices
        .into_iter()
        .next()
        .ok_or_else(|| ChatError::Decode(format!("没有 choices；原文前 200 字：{}", truncate(body, 200))))?;
    let content = choice
        .message
        .content
        .ok_or_else(|| ChatError::Decode("choices[0].message 没有 content".into()))?;
    Ok((content, choice.finish_reason))
}

fn truncate(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_for_flash_does_not_send_thinking() {
        let mut r = ChatRequest::new(DEFAULT_MODEL, "系统", "用户");
        r.max_completion_tokens = Some(32000);
        let b = r.to_body();
        assert_eq!(b["model"], "MiniMax-M3.1-Flash");
        assert_eq!(b["stream"], true);
        assert_eq!(b["reasoning_split"], true);
        assert_eq!(b["max_completion_tokens"], 32000);
        assert!(b.get("thinking").is_none(), "M3.1-Flash 关不掉思考，不能发 thinking");
        assert_eq!(b["messages"][0]["role"], "system");
        assert_eq!(b["messages"][1]["content"], "用户");
    }

    #[test]
    fn body_for_m3_disables_thinking() {
        let b = ChatRequest::new("MiniMax-M3", "", "u").to_body();
        assert_eq!(b["thinking"]["type"], "disabled");
        // 没有 system 就不发空 system 消息
        assert_eq!(b["messages"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn empty_key_is_not_configured() {
        assert!(matches!(ChatClient::new("", "  ", 10), Err(ChatError::NotConfigured(_))));
        let c = ChatClient::new("", "k", 10).unwrap();
        assert_eq!(c.base_url(), DEFAULT_BASE_URL);
        assert!(!format!("{c:?}").contains("\"k\""), "Debug 里不能有 Key");
    }

    #[test]
    fn non_stream_body_parses() {
        let ok = r#"{"choices":[{"message":{"role":"assistant","content":"<think>x</think>答"}}]}"#;
        assert_eq!(strip_think_blocks(&parse_non_stream(ok).unwrap().0), "答");
        let err = r#"{"choices":[],"base_resp":{"status_code":2049,"status_msg":"invalid api key"}}"#;
        assert!(parse_non_stream(err).unwrap_err().to_string().contains("invalid api key"));
        assert!(parse_non_stream("not json").is_err());
    }
}
