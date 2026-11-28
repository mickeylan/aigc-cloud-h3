//! 数据模型。
//!
//! 与旧仓库的对应关系：
//! - 旧 `Project` → 新 [`Project`]（本轮只留标题与画幅）
//! - 旧 `Scene` → 新 [`Scene`]（旧版一个场景只有一个视频文件）
//! - 旧「视频候选」表 → 新 [`VideoCandidate`]（多候选 + `selected` 标记）
//! - 旧 `Task` → 新 [`Task`]（云端任务，带 `provider_job_id`）

use serde::{Deserialize, Serialize};

/// 分镜状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SceneStatus {
    /// 只有草稿，提示词还没填。
    Draft,
    /// 已排队，等云端任务起来。
    Queued,
    /// 云端生成中。
    Running,
    /// 至少有一个候选成片。
    Ready,
    /// 这次生成失败了。
    Failed,
}

impl SceneStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            SceneStatus::Draft => "draft",
            SceneStatus::Queued => "queued",
            SceneStatus::Running => "running",
            SceneStatus::Ready => "ready",
            SceneStatus::Failed => "failed",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "queued" => SceneStatus::Queued,
            "running" => SceneStatus::Running,
            "ready" => SceneStatus::Ready,
            "failed" => SceneStatus::Failed,
            _ => SceneStatus::Draft,
        }
    }
}

/// 候选状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateStatus {
    /// 已提交云端，还没出结果。
    Pending,
    /// 云端生成中。
    Running,
    /// 成片已落盘。
    Completed,
    /// 失败。
    Failed,
    /// 用户放弃这个候选。
    Cancelled,
}

impl CandidateStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            CandidateStatus::Pending => "pending",
            CandidateStatus::Running => "running",
            CandidateStatus::Completed => "completed",
            CandidateStatus::Failed => "failed",
            CandidateStatus::Cancelled => "cancelled",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "running" => CandidateStatus::Running,
            "completed" => CandidateStatus::Completed,
            "failed" => CandidateStatus::Failed,
            "cancelled" => CandidateStatus::Cancelled,
            _ => CandidateStatus::Pending,
        }
    }
}

/// 参考图角色。决定栖枢 `references[].role`，也决定 `<Picture N>` 的编号顺序。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceRole {
    /// 角色标准像。对应 `<Subject N>`。
    Subject,
    /// 场景 / 环境参考。
    Scene,
    /// 画风参考。
    Style,
    /// 首帧（上一镜尾帧）。栖枢会把它收成 `role: start_frame`。
    StartFrame,
}

impl ReferenceRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            ReferenceRole::Subject => "subject",
            ReferenceRole::Scene => "scene",
            ReferenceRole::Style => "style",
            ReferenceRole::StartFrame => "start_frame",
        }
    }

    /// 栖枢 `references[].role` 只接受前三种；首帧走 `frames.start`。
    pub fn qishu_reference_role(&self) -> Option<&'static str> {
        match self {
            ReferenceRole::Subject => Some("subject"),
            ReferenceRole::Scene => Some("scene"),
            ReferenceRole::Style => Some("style"),
            ReferenceRole::StartFrame => None,
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "scene" => ReferenceRole::Scene,
            "style" => ReferenceRole::Style,
            "start_frame" => ReferenceRole::StartFrame,
            _ => ReferenceRole::Subject,
        }
    }

    /// 严格解析：认不出就返回 None，不静默兜底。
    /// 角色静默变成 `subject` 会让 `<Picture N>` 编号错位，所以外部输入一律走这个。
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "subject" => Some(ReferenceRole::Subject),
            "scene" => Some(ReferenceRole::Scene),
            "style" => Some(ReferenceRole::Style),
            "start_frame" => Some(ReferenceRole::StartFrame),
            _ => None,
        }
    }
}

/// 项目。
#[derive(Clone, Debug, Serialize, Deserialize, sqlx::FromRow)]
pub struct Project {
    pub id: String,
    pub title: String,
    /// 画幅：`16:9` / `9:16` / `4:3` / `3:4` / `21:9` / `1:1`。
    pub aspect_ratio: String,
    pub created_at: String,
    pub updated_at: String,
}

/// 分镜。
#[derive(Clone, Debug, Serialize, Deserialize, sqlx::FromRow)]
pub struct Scene {
    pub id: String,
    pub project_id: String,
    /// 第几集。
    pub episode: i64,
    /// 集内顺序，从 0 开始。
    pub ord: i64,
    pub title: String,
    /// 中文提示词（人写 / 剧本产出）。
    pub prompt_zh: String,
    /// 英文执行稿，逐字提交给栖枢。
    pub prompt_en: String,
    /// 目标时长（秒），4–15。
    pub duration_secs: i64,
    pub status: String,
    pub selected_candidate_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl Scene {
    pub fn status(&self) -> SceneStatus {
        SceneStatus::from_str(&self.status)
    }
}

/// 分镜参考图。**顺序即 `<Picture N>` 的顺序**。
#[derive(Clone, Debug, Serialize, Deserialize, sqlx::FromRow)]
pub struct SceneReference {
    pub id: String,
    pub scene_id: String,
    pub ord: i64,
    pub role: String,
    /// 本地文件绝对路径。
    pub file_path: String,
    /// 给人看的名字，比如「林小满 标准像」。
    pub label: String,
    pub created_at: String,
}

impl SceneReference {
    pub fn role(&self) -> ReferenceRole {
        ReferenceRole::from_str(&self.role)
    }
}

/// 视频候选（多候选 + 选定）。
#[derive(Clone, Debug, Serialize, Deserialize, sqlx::FromRow)]
pub struct VideoCandidate {
    pub id: String,
    pub scene_id: String,
    pub provider: String,
    /// 云端 job id。
    pub provider_job_id: Option<String>,
    /// 成片落盘路径。
    pub file_path: Option<String>,
    pub status: String,
    pub error: Option<String>,
    /// 实际提交给云端的提示词，留档对账。
    pub prompt_sent: Option<String>,
    pub duration_secs: Option<f64>,
    pub has_audio: Option<bool>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub selected: i64,
    pub created_at: String,
    pub updated_at: String,
}

impl VideoCandidate {
    pub fn status(&self) -> CandidateStatus {
        CandidateStatus::from_str(&self.status)
    }
}

/// 分镜画面（生图候选）。多候选 + 选定，选定后可作为该镜的参考图。
#[derive(Clone, Debug, Serialize, Deserialize, sqlx::FromRow)]
pub struct SceneImage {
    pub id: String,
    pub scene_id: String,
    pub provider: String,
    /// 云端 job id。
    pub provider_job_id: Option<String>,
    /// 云端图片地址（免鉴权，生成期间返回 409）。
    pub image_url: Option<String>,
    /// 本地落盘路径。
    pub file_path: Option<String>,
    pub status: String,
    pub error: Option<String>,
    /// 实际提交给云端的提示词，留档对账。
    pub prompt_sent: Option<String>,
    /// 提交用的尺寸，如 `1280x720`。
    pub size: Option<String>,
    pub quality: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub selected: i64,
    pub created_at: String,
    pub updated_at: String,
}

impl SceneImage {
    pub fn status(&self) -> CandidateStatus {
        CandidateStatus::from_str(&self.status)
    }
}

/// 云端任务。
#[derive(Clone, Debug, Serialize, Deserialize, sqlx::FromRow)]
pub struct Task {
    pub id: String,
    /// `video`。
    pub kind: String,
    /// `qishu`。
    pub provider: String,
    pub provider_job_id: Option<String>,
    /// `queued` / `running` / `success` / `failed` / `cancelled`。
    pub status: String,
    pub scene_id: Option<String>,
    pub candidate_id: Option<String>,
    /// 请求摘要（不含 base64、不含 Key）。
    pub request_summary: Option<String>,
    pub error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}
