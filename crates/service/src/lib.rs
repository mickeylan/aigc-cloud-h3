//! 服务层：云端生成的提交、轮询、落盘。
//!
//! 这一层**不依赖 Tauri**，所以能脱离桌面壳单独测试（见 `crates/service/tests/`）。
//! 需要通知前端时，通过 [`EventSink`] 回调，不直接碰 Tauri 的 API。

pub mod drama;
pub mod state;
pub mod utils;
pub mod worker;

pub use state::{AppState, Settings};
pub use utils::{file_to_data_uri, new_id, now_iso};
pub use worker::{cancel_candidate, create_pending_candidate, run_forever, status_label, tick};

use serde_json::Value;

/// 通知前端的事件。
pub trait EventSink: Send + Sync + 'static {
    fn emit(&self, event: &str, payload: Value);
}

/// 不通知任何人的实现（测试用）。
pub struct NoopSink;

impl EventSink for NoopSink {
    fn emit(&self, _event: &str, _payload: Value) {}
}
