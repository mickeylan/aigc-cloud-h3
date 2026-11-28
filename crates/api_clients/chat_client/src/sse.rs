//! SSE 流拼接。规则照旧仓库 `readOpenAIChatStream`：
//!
//! - 只看 `data:` 行，拼接 `choices[].delta.content`；
//! - 收到 `[DONE]` 或任一 `finish_reason` 非空就算完（有些网关发完 finish_reason 不关连接）；
//! - 流在这之前断开 → [`ChatError::Incomplete`]，不把半截当完整答案；
//! - `delta.reasoning_content`（MiniMax `reasoning_split` 拆出来的思考）丢弃。
//!
//! 网络分块可能把一行切成两半，所以按字节缓冲、遇到 `\n` 才处理一行。

use serde::Deserialize;

use crate::error::ChatError;

#[derive(Deserialize)]
struct Chunk {
    #[serde(default)]
    choices: Vec<ChunkChoice>,
    #[serde(default)]
    error: Option<serde_json::Value>,
    /// MiniMax 把业务错误放在 `base_resp.status_code` 里（非 0 即错）。
    #[serde(default)]
    base_resp: Option<BaseResp>,
}

#[derive(Deserialize)]
struct ChunkChoice {
    #[serde(default)]
    delta: Delta,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Default, Deserialize)]
struct Delta {
    #[serde(default)]
    content: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct BaseResp {
    #[serde(default)]
    pub status_code: i64,
    #[serde(default)]
    pub status_msg: String,
}

/// 把 `error` 字段（字符串或 `{message}` 对象）变成一句话。
pub(crate) fn error_message(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Object(o) => o
            .get("message")
            .and_then(|m| m.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| v.to_string()),
        other => other.to_string(),
    }
}

/// SSE 累加器。逐块 [`feed`](Self::feed)，最后 [`finish`](Self::finish)。
#[derive(Default)]
pub struct SseAccumulator {
    buf: Vec<u8>,
    content: String,
    finished: bool,
    finish_reason: Option<String>,
}

impl SseAccumulator {
    pub fn new() -> Self {
        Self::default()
    }

    /// 喂一块字节。返回 `Ok(true)` 表示已经收到结束信号，调用方可以停止读取。
    pub fn feed(&mut self, bytes: &[u8]) -> Result<bool, ChatError> {
        if self.finished {
            return Ok(true);
        }
        self.buf.extend_from_slice(bytes);
        while let Some(pos) = self.buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=pos).collect();
            self.handle_line(&line)?;
            if self.finished {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// 收到的 `finish_reason`（`stop` / `length` …）。`[DONE]` 结束且没给过时为 `None`。
    pub fn finish_reason(&self) -> Option<&str> {
        self.finish_reason.as_deref()
    }

    /// 流读完了（EOF）。没收到结束信号就报错。
    pub fn finish(mut self) -> Result<String, ChatError> {
        if !self.finished && !self.buf.is_empty() {
            // 最后一行可能没有换行符
            let line = std::mem::take(&mut self.buf);
            self.handle_line(&line)?;
        }
        if !self.finished {
            return Err(ChatError::Incomplete { received: self.content.chars().count() });
        }
        Ok(self.content)
    }

    fn handle_line(&mut self, raw: &[u8]) -> Result<(), ChatError> {
        let line = String::from_utf8_lossy(raw);
        let line = line.trim();
        let Some(payload) = line.strip_prefix("data:") else {
            return Ok(()); // event: / id: / 注释行 / 空行
        };
        let payload = payload.trim();
        if payload.is_empty() {
            return Ok(());
        }
        if payload == "[DONE]" {
            self.finished = true;
            return Ok(());
        }
        let chunk: Chunk = serde_json::from_str(payload)
            .map_err(|e| ChatError::Decode(format!("流式响应块不是 JSON：{e}")))?;
        if let Some(err) = chunk.error.as_ref().filter(|v| !v.is_null()) {
            return Err(ChatError::Api(error_message(err)));
        }
        if let Some(b) = chunk.base_resp.as_ref().filter(|b| b.status_code != 0) {
            return Err(ChatError::Api(format!("{}（{}）", b.status_msg, b.status_code)));
        }
        for choice in chunk.choices {
            if let Some(c) = choice.delta.content {
                self.content.push_str(&c);
            }
            if let Some(r) = choice.finish_reason.filter(|r| !r.is_empty()) {
                self.finished = true;
                self.finish_reason = Some(r);
            }
        }
        Ok(())
    }
}

/// 去掉混进正文的 `<think>…</think>`。没闭合的 `<think>` 把后面全当思考丢掉。
pub fn strip_think_blocks(content: &str) -> String {
    let mut out = String::new();
    let mut rest = content;
    loop {
        match rest.find("<think>") {
            None => {
                out.push_str(rest);
                break;
            }
            Some(start) => {
                out.push_str(&rest[..start]);
                let after = &rest[start + "<think>".len()..];
                match after.find("</think>") {
                    Some(end) => rest = &after[end + "</think>".len()..],
                    None => break,
                }
            }
        }
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delta(s: &str) -> String {
        format!("data: {}\n\n", serde_json::json!({"choices":[{"delta":{"content":s}}]}))
    }

    #[test]
    fn concatenates_deltas_until_done() {
        let mut acc = SseAccumulator::new();
        assert!(!acc.feed(delta("你好").as_bytes()).unwrap());
        assert!(!acc.feed(delta("，世界").as_bytes()).unwrap());
        assert!(acc.feed(b"data: [DONE]\n\n").unwrap());
        assert_eq!(acc.finish().unwrap(), "你好，世界");
    }

    #[test]
    fn finish_reason_ends_stream_without_done() {
        let mut acc = SseAccumulator::new();
        acc.feed(delta("{\"a\":1}").as_bytes()).unwrap();
        let last = serde_json::json!({"choices":[{"delta":{},"finish_reason":"stop"}]});
        assert!(acc.feed(format!("data: {last}\n\n").as_bytes()).unwrap());
        assert_eq!(acc.finish_reason(), Some("stop"));
        assert_eq!(acc.finish().unwrap(), "{\"a\":1}");
    }

    #[test]
    fn null_finish_reason_is_not_the_end() {
        let mut acc = SseAccumulator::new();
        let c = serde_json::json!({"choices":[{"delta":{"content":"x"},"finish_reason":null}]});
        assert!(!acc.feed(format!("data: {c}\n").as_bytes()).unwrap());
    }

    #[test]
    fn line_split_across_chunks_and_multibyte_utf8() {
        let whole = delta("角色档案");
        let bytes = whole.as_bytes();
        // 从一个汉字中间切开
        let cut = whole.find('档').unwrap() + 1;
        let mut acc = SseAccumulator::new();
        acc.feed(&bytes[..cut]).unwrap();
        acc.feed(&bytes[cut..]).unwrap();
        acc.feed(b"data: [DONE]").unwrap(); // 最后一行没有换行
        assert_eq!(acc.finish().unwrap(), "角色档案");
    }

    #[test]
    fn early_eof_is_an_error_not_a_partial_answer() {
        let mut acc = SseAccumulator::new();
        acc.feed(delta("半截").as_bytes()).unwrap();
        match acc.finish() {
            Err(ChatError::Incomplete { received }) => assert_eq!(received, 2),
            other => panic!("应报 Incomplete，得到 {other:?}"),
        }
    }

    #[test]
    fn reasoning_content_is_dropped() {
        let mut acc = SseAccumulator::new();
        let c = serde_json::json!({"choices":[{"delta":{"reasoning_content":"先想想"}}]});
        acc.feed(format!("data: {c}\n").as_bytes()).unwrap();
        acc.feed(delta("答案").as_bytes()).unwrap();
        acc.feed(b"data: [DONE]\n").unwrap();
        assert_eq!(acc.finish().unwrap(), "答案");
    }

    #[test]
    fn error_chunks_surface() {
        let mut acc = SseAccumulator::new();
        let e = serde_json::json!({"error":{"message":"rate limited"}});
        let err = acc.feed(format!("data: {e}\n").as_bytes()).unwrap_err();
        assert!(err.to_string().contains("rate limited"));

        let mut acc = SseAccumulator::new();
        let e = serde_json::json!({"choices":[],"base_resp":{"status_code":1004,"status_msg":"authorized error"}});
        let err = acc.feed(format!("data: {e}\n").as_bytes()).unwrap_err();
        assert!(err.to_string().contains("1004"));
    }

    #[test]
    fn ignores_non_data_lines() {
        let mut acc = SseAccumulator::new();
        acc.feed(b": keep-alive\nevent: message\nid: 1\n\n").unwrap();
        acc.feed(delta("ok").as_bytes()).unwrap();
        acc.feed(b"data:[DONE]\n").unwrap();
        assert_eq!(acc.finish().unwrap(), "ok");
    }

    #[test]
    fn strips_think_blocks() {
        assert_eq!(strip_think_blocks("<think>嗯</think>\n{\"a\":1}"), "{\"a\":1}");
        assert_eq!(strip_think_blocks("前<think>a</think>中<think>b</think>后"), "前中后");
        assert_eq!(strip_think_blocks("答案<think>没闭合"), "答案");
        assert_eq!(strip_think_blocks("  纯文本  "), "纯文本");
    }
}
