//! 文本模型错误类型。

/// 文本模型调用的所有失败。
#[derive(Debug, thiserror::Error)]
pub enum ChatError {
    /// 没配 Key / 型号。
    #[error("文本模型未配置：{0}")]
    NotConfigured(String),

    /// 服务端返回了非 2xx。`message` 已截断，不含请求体。
    #[error("文本模型返回 {status}：{message}")]
    Http { status: u16, message: String },

    /// 服务端在 200 响应里带了错误（SSE 的 error 块或 JSON 的 error 字段）。
    #[error("文本模型报错：{0}")]
    Api(String),

    /// 传输层失败（连接断开、超时等）。
    #[error("网络错误：{0}")]
    Transport(#[from] reqwest::Error),

    /// 响应解析不了。
    #[error("响应解析失败：{0}")]
    Decode(String),

    /// 流在 `finish_reason` / `[DONE]` 之前断了。半截答案不返回。
    #[error("流式响应未正常结束（已收到 {received} 字符）")]
    Incomplete { received: usize },

    /// `finish_reason: length`：输出撑满了 token 上限被截断。修 JSON 语法救不回来。
    #[error("输出超过模型长度上限被截断（已收到 {received} 字符），请减少集数或拆小输入")]
    Truncated { received: usize },

    /// 只返回了思考内容，没有最终答案。
    #[error("模型只返回了思考内容，没有最终答案")]
    EmptyAnswer,
}
