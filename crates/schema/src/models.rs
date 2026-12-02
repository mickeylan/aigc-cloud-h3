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

/// 分镜图的目标瞬间。**生成、选图、用于视频都按它对齐**，不允许各层自己解释。
///
/// - `start`：这一镜的第 0 秒（旧仓库静止首帧链），默认值；
/// - `keyframe`：用户指定的剧情瞬间，必须由用户写清是哪一刻；
/// - `end`：这一镜的最后一刻（结束状态）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StoryboardTarget {
    #[default]
    Start,
    Keyframe,
    End,
}

impl StoryboardTarget {
    pub fn as_str(&self) -> &'static str {
        match self {
            StoryboardTarget::Start => "start",
            StoryboardTarget::Keyframe => "keyframe",
            StoryboardTarget::End => "end",
        }
    }

    /// 给人看的中文名。
    pub fn label(&self) -> &'static str {
        match self {
            StoryboardTarget::Start => "首帧",
            StoryboardTarget::Keyframe => "关键帧",
            StoryboardTarget::End => "结束状态",
        }
    }

    /// 宽松解析（库里读出来的值）。认不出按旧语义当首帧——旧数据全是静止首帧链。
    pub fn from_str(s: &str) -> Self {
        Self::parse(s).unwrap_or_default()
    }

    /// 严格解析：认不出返回 `None`。外部输入（命令参数）一律走这个，不静默兜底。
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "start" => Some(StoryboardTarget::Start),
            "keyframe" => Some(StoryboardTarget::Keyframe),
            "end" => Some(StoryboardTarget::End),
            _ => None,
        }
    }

    /// 关键帧必须由用户说明瞬间；首帧/结束状态由镜头本身定位，不接受手填瞬间。
    pub fn normalize_moment(self, moment: &str) -> Result<String, String> {
        let moment = moment.trim();
        match self {
            StoryboardTarget::Keyframe if moment.is_empty() => {
                Err("关键帧必须说明是哪一刻（例：刀落下的瞬间、她转身之前）".into())
            }
            StoryboardTarget::Keyframe => Ok(moment.to_string()),
            _ => Ok(String::new()),
        }
    }
}

impl std::fmt::Display for StoryboardTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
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
    /// 静态画面提示词（剧本产出 / AI 重新设计）。非空时生图优先用它。
    pub image_prompt: String,
    /// 地点名（剧本产出）。
    pub location: String,
    /// 关键道具名，JSON 字符串数组。
    pub props_json: String,
    /// 对白，JSON 数组 `[{character, speech_type, text}]`。本阶段只存不用。
    pub dialogues_json: String,
    // 下面四个是 v5 追加列：sqlx 的 FromRow 按列顺序取值，字段顺序必须和 ALTER 顺序一致。
    /// 当前分镜图目标瞬间：`start`（默认）/ `keyframe` / `end`。
    pub storyboard_target: String,
    /// 关键帧的用户指定瞬间（仅 `keyframe` 非空）。
    pub storyboard_moment: String,
    /// 画面提示词是按哪个目标瞬间写的；和 `storyboard_target` 不一致就是过期稿，禁止生图。
    pub image_prompt_target: String,
    /// 画面提示词写的是哪个关键帧瞬间（仅 keyframe 非空）。
    pub image_prompt_moment: String,
}

impl Scene {
    pub fn status(&self) -> SceneStatus {
        SceneStatus::from_str(&self.status)
    }

    /// 当前目标瞬间。库里认不出按旧语义当首帧。
    pub fn storyboard_target(&self) -> StoryboardTarget {
        StoryboardTarget::from_str(&self.storyboard_target)
    }

    /// 当前画面提示词写的是哪个目标瞬间。
    pub fn image_prompt_target(&self) -> StoryboardTarget {
        StoryboardTarget::from_str(&self.image_prompt_target)
    }

    /// 画面提示词是否就是按当前目标瞬间写的。空提示词不算过期（可以走手写稿）。
    pub fn image_prompt_matches_target(&self) -> bool {
        self.image_prompt.trim().is_empty()
            || (self.image_prompt_target() == self.storyboard_target()
                && self.image_prompt_moment.trim() == self.storyboard_moment.trim())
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
    /// 自动挂上的角色标准像指向角色；手动参考图为 `None`。
    pub character_id: Option<String>,
    /// 自动挂上的场景空镜指向地点；手动参考图为 `None`。
    #[sqlx(default)]
    pub location_id: Option<String>,
    /// 分镜图派生出来的参考图用途：`start` / `keyframe` / `end`。
    /// 空 = 不是分镜图（角色标准像、场景空镜、画风、手动图）。
    #[sqlx(default)]
    pub storyboard_target: String,
    /// 分镜图的关键帧瞬间（仅 keyframe 非空）。
    #[sqlx(default)]
    pub moment: String,
}

/// 场景（地点）资产。名称来自创作方案 `locations`，与 `scenes.location` 严格相等即绑定。
#[derive(Clone, Debug, Default, Serialize, Deserialize, sqlx::FromRow)]
pub struct Location {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub description: String,
    pub selected_image_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// 场景空镜候选，与 [`CharacterImage`] 同构。
#[derive(Clone, Debug, Serialize, Deserialize, sqlx::FromRow)]
pub struct LocationImage {
    pub id: String,
    pub location_id: String,
    pub provider: String,
    pub provider_job_id: Option<String>,
    pub image_url: Option<String>,
    pub file_path: Option<String>,
    pub status: String,
    pub error: Option<String>,
    pub prompt_sent: Option<String>,
    pub size: Option<String>,
    pub quality: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub selected: i64,
    pub created_at: String,
    pub updated_at: String,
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
    // v5 追加列：字段顺序必须和 ALTER 顺序一致（sqlx FromRow 按列位置取值）。
    /// 这张图声明的用途：`start` / `keyframe` / `end`；空 = 未声明（禁止选图/用于视频）。
    pub target: String,
    /// 关键帧的用户指定瞬间（仅 keyframe 非空）。
    pub moment: String,
}

impl SceneImage {
    pub fn status(&self) -> CandidateStatus {
        CandidateStatus::from_str(&self.status)
    }

    /// 这张图声明的用途。空或认不出返回 `None`，调用方必须拒绝它，不能猜。
    pub fn storyboard_target(&self) -> Option<StoryboardTarget> {
        StoryboardTarget::parse(&self.target)
    }
}

/// 创作方案（每个项目一份）。
#[derive(Clone, Debug, Serialize, Deserialize, sqlx::FromRow)]
pub struct ProjectPlan {
    pub project_id: String,
    /// 选题输入：创意 / 题材 / 集数 / 每集秒数。
    pub input_json: String,
    /// 模型产出并经用户修改的方案 JSON。
    pub plan_json: String,
    /// `empty` / `generating` / `ready` / `failed`。
    pub status: String,
    pub error: Option<String>,
    pub updated_at: String,
}

/// 一集。
#[derive(Clone, Debug, Serialize, Deserialize, sqlx::FromRow)]
pub struct Episode {
    pub id: String,
    pub project_id: String,
    /// 第几集，从 1 开始；对应 `scenes.episode`。
    pub n: i64,
    pub title: String,
    pub brief: String,
    pub hook: String,
    pub target_duration: i64,
    pub target_scenes: i64,
    /// 本集剧本正文。
    pub script_text: String,
    pub visual_bible: String,
    /// `empty` / `generating` / `ready` / `failed`。
    pub status: String,
    pub error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// 角色。档案字段与旧仓库 `character_profile.go` 一致。
#[derive(Clone, Debug, Default, Serialize, Deserialize, sqlx::FromRow)]
pub struct Character {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub role: String,
    pub gender: String,
    pub appearance: String,
    pub personality: String,
    pub background: String,
    pub relationships: String,
    pub emotions: String,
    pub habits: String,
    pub wardrobe_detail: String,
    pub lighting_mood: String,
    pub color_palette: String,
    /// 标准像提示词（确定性拼装，可改）。
    pub reference_prompt: String,
    /// `draft` / `approved`。只有 approved 才能生标准像。
    pub profile_status: String,
    pub selected_image_id: Option<String>,
    /// 档案生成状态：`idle` / `generating` / `failed`。
    pub status: String,
    pub error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// 角色标准像候选，与 [`SceneImage`] 同构。
#[derive(Clone, Debug, Serialize, Deserialize, sqlx::FromRow)]
pub struct CharacterImage {
    pub id: String,
    pub character_id: String,
    pub provider: String,
    pub provider_job_id: Option<String>,
    pub image_url: Option<String>,
    pub file_path: Option<String>,
    pub status: String,
    pub error: Option<String>,
    pub prompt_sent: Option<String>,
    pub size: Option<String>,
    pub quality: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub selected: i64,
    pub created_at: String,
    pub updated_at: String,
}

impl CharacterImage {
    pub fn status(&self) -> CandidateStatus {
        CandidateStatus::from_str(&self.status)
    }
}

/// 分镜里的角色。`kind` 是 `visible` / `voice` / `mentioned`；
/// **只有 `visible` 会自动挂标准像**。
#[derive(Clone, Debug, Serialize, Deserialize, sqlx::FromRow)]
pub struct SceneCharacter {
    pub scene_id: String,
    pub character_id: String,
    pub kind: String,
    pub ord: i64,
}

/// 剧本产出的一镜，写库前的形态（见 `Db::replace_episode_scenes`）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SceneDraft {
    pub id: String,
    pub title: String,
    pub prompt_zh: String,
    pub image_prompt: String,
    pub duration_secs: i64,
    pub location: String,
    pub props_json: String,
    pub dialogues_json: String,
    /// `(character_id, kind)`，顺序即出场顺序。
    pub cast: Vec<(String, String)>,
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
