//! 应用状态与设置。

use std::path::PathBuf;
use std::sync::Arc;

use schema::Db;

/// 应用标识（数据目录用）。
pub const APP_ID: &str = "com.mickeylan.manju";

/// 栖枢相关设置 + 视频默认参数。
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Settings {
    /// 栖枢 Base URL。空表示用实测可用的默认值。
    #[serde(default)]
    pub qishu_base_url: String,
    #[serde(default)]
    pub qishu_api_key: String,
    /// 默认分辨率档位。
    #[serde(default = "default_resolution")]
    pub video_resolution: String,
    /// 视频是否自带音轨。不另做配音，台词靠它说出来，所以默认开。
    #[serde(default = "default_generate_audio")]
    pub video_generate_audio: bool,
    /// 同时跑几个视频任务。
    #[serde(default = "default_concurrency")]
    pub video_concurrency: i64,
    /// 轮询间隔（秒）。
    #[serde(default = "default_poll_interval")]
    pub poll_interval_secs: i64,
    /// 生图画质档位（栖枢收 auto/low/medium/high/standard/hd）。
    #[serde(default = "default_image_quality")]
    pub image_quality: String,
    /// 文本模型（OpenAI 兼容 `/chat/completions`）Base URL。空表示 MiniMax 默认值。
    #[serde(default)]
    pub text_base_url: String,
    #[serde(default)]
    pub text_api_key: String,
    #[serde(default = "default_text_model")]
    pub text_model: String,
}

fn default_resolution() -> String {
    "720p".to_string()
}
fn default_generate_audio() -> bool {
    true
}
fn default_concurrency() -> i64 {
    2
}
fn default_poll_interval() -> i64 {
    3
}
fn default_image_quality() -> String {
    "medium".to_string()
}
fn default_text_model() -> String {
    chat_client::DEFAULT_MODEL.to_string()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            qishu_base_url: qishu_client::DEFAULT_BASE_URL.to_string(),
            qishu_api_key: String::new(),
            video_resolution: default_resolution(),
            video_generate_audio: default_generate_audio(),
            video_concurrency: default_concurrency(),
            poll_interval_secs: default_poll_interval(),
            image_quality: default_image_quality(),
            text_base_url: chat_client::DEFAULT_BASE_URL.to_string(),
            text_api_key: String::new(),
            text_model: default_text_model(),
        }
    }
}

impl Settings {
    /// Key 的遮蔽形式，给前端显示用。
    pub fn masked_key(&self) -> String {
        mask(&self.qishu_api_key)
    }

    /// 文本模型 Key 的遮蔽形式。
    pub fn masked_text_key(&self) -> String {
        mask(&self.text_api_key)
    }
}

fn mask(key: &str) -> String {
    let key = key.trim();
    if key.len() < 12 || !key.is_ascii() {
        return if key.is_empty() { String::new() } else { "****".to_string() };
    }
    format!("{}****{}", &key[..4], &key[key.len() - 4..])
}

/// 应用共享状态。
#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    pub data_dir: PathBuf,
    pub settings: Arc<tokio::sync::RwLock<Settings>>,
}

impl AppState {
    /// 数据目录：`AIGC_CLOUD_CONFIG` 环境变量优先，否则 `%APPDATA%\com.mickeylan.manju`。
    pub fn resolve_data_dir() -> PathBuf {
        if let Ok(custom) = std::env::var("AIGC_CLOUD_CONFIG") {
            if !custom.trim().is_empty() {
                return PathBuf::from(custom);
            }
        }
        let base = std::env::var("APPDATA")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_else(|_| ".".to_string());
        PathBuf::from(base).join(APP_ID)
    }

    pub async fn settings_snapshot(&self) -> Settings {
        self.settings.read().await.clone()
    }

    /// 从数据库把设置读出来。
    pub async fn load_settings(db: &Db) -> Settings {
        let mut s = Settings::default();
        if let Ok(Some(v)) = db.get_setting("qishu_base_url").await {
            if !v.trim().is_empty() {
                s.qishu_base_url = v;
            }
        }
        if let Ok(Some(v)) = db.get_setting("qishu_api_key").await {
            s.qishu_api_key = v;
        }
        if let Ok(Some(v)) = db.get_setting("video_resolution").await {
            if !v.trim().is_empty() {
                s.video_resolution = v;
            }
        }
        if let Ok(Some(v)) = db.get_setting("video_generate_audio").await {
            s.video_generate_audio = v == "true";
        }
        if let Ok(Some(v)) = db.get_setting("video_concurrency").await {
            if let Ok(n) = v.parse() {
                s.video_concurrency = n;
            }
        }
        if let Ok(Some(v)) = db.get_setting("poll_interval_secs").await {
            if let Ok(n) = v.parse() {
                s.poll_interval_secs = n;
            }
        }
        if let Ok(Some(v)) = db.get_setting("image_quality").await {
            if !v.trim().is_empty() {
                s.image_quality = v;
            }
        }
        if let Ok(Some(v)) = db.get_setting("text_base_url").await {
            if !v.trim().is_empty() {
                s.text_base_url = v;
            }
        }
        if let Ok(Some(v)) = db.get_setting("text_api_key").await {
            s.text_api_key = v;
        }
        if let Ok(Some(v)) = db.get_setting("text_model").await {
            if !v.trim().is_empty() {
                s.text_model = v;
            }
        }
        s
    }
}
