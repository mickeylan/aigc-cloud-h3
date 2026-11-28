//! 栖枢错误类型。

use crate::response::ErrorDetail;

/// 栖枢调用的所有失败。
#[derive(Debug, thiserror::Error)]
pub enum QishuError {
    /// 本地校验没过（提交前就拦下，服务端还没建任务）。
    #[error("参数不合法：{0}")]
    Validation(String),

    /// 服务端返回了错误。
    #[error("栖枢返回 {status}{}", match .code { Some(c) => format!("（{c}）"), None => String::new() })]
    Http {
        status: u16,
        code: Option<String>,
        message: String,
    },

    /// 传输层失败（连接断开、超时等）。
    #[error("网络错误：{0}")]
    Transport(#[from] reqwest::Error),

    /// 响应体解析不了。
    #[error("响应解析失败：{0}")]
    Decode(String),

    /// 落盘失败。
    #[error("文件写入失败：{0}")]
    Io(#[from] std::io::Error),

    /// 图片还没生成好。栖枢在生成期间 GET 图片地址会返回 409。
    /// 这不是错误，是「再等等」。
    #[error("图片还在生成中")]
    ImageNotReady,
}

impl QishuError {
    pub fn http(status: u16, detail: ErrorDetail) -> Self {
        QishuError::Http { status, code: detail.code, message: detail.message }
    }

    /// 是不是「请求已经发出但对方没明确回应」这类不确定错误。
    /// 视频提交带幂等键，重发安全；图片/配音这类不幂等的接口要区别对待。
    pub fn is_transport(&self) -> bool {
        matches!(self, QishuError::Transport(_))
    }
}
