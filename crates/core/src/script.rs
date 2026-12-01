//! 剧本链路的业务规则：创作方案 → 分集剧本 → 分镜，以及角色档案和标准像提示词。
//!
//! 提示词照旧仓库 `shortdrama_plan.go` / `project_service.go` / `character_profile.go` 移植，
//! 本阶段删掉了依赖配音和资产链路的部分（语速拆镜、四视图、道具/场景参考图、巨构）。
//!
//! 这里只做纯函数：拼提示词、解析模型输出、把剧本映射成分镜。调模型在服务层。

use serde::{Deserialize, Serialize};

/// 单镜时长范围（栖枢视频 4–15 秒）。
pub const SCENE_MIN_SECS: i64 = 4;
pub const SCENE_MAX_SECS: i64 = 15;
/// 每集目标时长 / 镜头数缺省值（旧仓库 `defaultEpisodeTargetSeconds/Scenes`）。
pub const DEFAULT_EPISODE_SECONDS: i64 = 180;
pub const DEFAULT_EPISODE_SCENES: i64 = 25;
/// 一次方案最多几集（旧仓库 `DefaultBatchSizeMax`，再多要滚动规划，本阶段不做）。
pub const MAX_EPISODES: i64 = 20;
/// 标准像尺寸（旧仓库默认 768×1344，9:16 竖版）。
pub const PORTRAIT_SIZE: &str = "768x1344";

const GENRE: &str = include_str!("../prompts/shortdrama/genre-guide.md");
const RHYTHM: &str = include_str!("../prompts/shortdrama/rhythm-curve.md");
const HOOKS: &str = include_str!("../prompts/shortdrama/hook-design.md");
const PAYWALL: &str = include_str!("../prompts/shortdrama/paywall-design.md");
const SATISFACTION: &str = include_str!("../prompts/shortdrama/satisfaction-matrix.md");
const VILLAIN: &str = include_str!("../prompts/shortdrama/villain-design.md");

// ---------------- 数据结构 ----------------

/// 选题输入。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanInput {
    /// 故事创意。
    #[serde(default)]
    pub idea: String,
    /// 题材（可空）。
    #[serde(default)]
    pub genre: String,
    /// 集数，1–20。
    #[serde(default)]
    pub episodes: i64,
    /// 每集目标秒数。
    #[serde(default)]
    pub episode_seconds: i64,
}

impl PlanInput {
    pub fn validate(&self) -> Result<(), ScriptError> {
        if self.idea.trim().is_empty() {
            return Err(ScriptError::Invalid("故事创意不能为空".into()));
        }
        if !(1..=MAX_EPISODES).contains(&self.episodes) {
            return Err(ScriptError::Invalid(format!(
                "集数要在 1–{MAX_EPISODES} 之间，收到 {}（更多集需要滚动规划，本阶段不支持）",
                self.episodes
            )));
        }
        if self.episode_seconds != 0 && !(SCENE_MIN_SECS..=1800).contains(&self.episode_seconds) {
            return Err(ScriptError::Invalid(format!("每集秒数不合理：{}", self.episode_seconds)));
        }
        Ok(())
    }

    fn episode_seconds_or_default(&self) -> i64 {
        if self.episode_seconds > 0 {
            self.episode_seconds
        } else {
            DEFAULT_EPISODE_SECONDS
        }
    }
}

/// 方案里的角色（字段与旧仓库 `planCharacter` 一致）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanCharacter {
    pub name: String,
    pub role: String,
    pub arc: String,
    /// 外貌摘要。
    pub trait_: String,
    /// 服装摘要。
    pub style: String,
    pub appearance: String,
    pub personality: String,
    pub background: String,
    pub relationships: String,
    pub emotions: String,
    pub habits: String,
    pub wardrobe_detail: String,
    pub lighting_mood: String,
    pub color_palette: String,
}

/// 方案里的一集。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanEpisode {
    pub n: i64,
    pub title: String,
    pub brief: String,
    pub hook: String,
    pub tag: String,
    pub target_duration: f64,
    pub target_scenes: i64,
}

/// 创作方案。只解析本阶段用得到的字段；其余字段（acts/rhythm/villains…）原样留在 JSON 里给人看。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plan {
    pub title: String,
    pub logline: String,
    pub characters: Vec<PlanCharacter>,
    pub episodes: Vec<PlanEpisode>,
    pub locations: Vec<PlanAsset>,
    pub props: Vec<PlanAsset>,
}

/// 方案里的主要场景（地点）或关键道具。分镜 `location` / `props` 与名称严格相等即绑定。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanAsset {
    pub name: String,
    pub description: String,
}

/// 剧本里的一句对白。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dialogue {
    pub character: String,
    pub speech_type: String,
    pub text: String,
}

/// 剧本里的一镜。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScriptScene {
    pub title: String,
    /// 视频提示词（中文）。
    pub content: String,
    /// 静态画面提示词（中文，文生图用）。
    pub image_prompt: String,
    pub duration: f64,
    /// 兼容字段，与 `visible_characters` 相同。
    pub characters: Vec<String>,
    pub visible_characters: Vec<String>,
    pub voice_characters: Vec<String>,
    pub mentioned_characters: Vec<String>,
    pub location: String,
    pub props: Vec<String>,
    pub dialogues: Vec<Dialogue>,
}

impl ScriptScene {
    /// 可见角色：优先 `visible_characters`，空时退回兼容字段 `characters`。去重、去空。
    pub fn visible(&self) -> Vec<String> {
        let src = if self.visible_characters.is_empty() {
            &self.characters
        } else {
            &self.visible_characters
        };
        dedup_names(src)
    }

    /// 单镜时长，四舍五入并夹到 4–15 秒。
    pub fn duration_secs(&self) -> i64 {
        clamp_duration(self.duration)
    }
}

/// 一集剧本。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScriptResult {
    pub script: String,
    pub visual_bible: String,
    pub scenes: Vec<ScriptScene>,
}

/// 角色档案（模型产出）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileResult {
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
}

/// 剧本链路的错误。
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ScriptError {
    #[error("输入不合法：{0}")]
    Invalid(String),
    /// 模型输出不是合法 JSON。`String` 是解析器报错，可以喂给修复提示词。
    #[error("模型输出不是合法 JSON：{0}")]
    BadJson(String),
    /// JSON 合法但缺必需内容。重试可能有用，修语法没用。
    #[error("模型输出缺内容：{0}")]
    Incomplete(String),
}

// ---------------- 提示词 ----------------

/// 阶段 1 创作方案的系统提示词（嵌入 6 份方法论，约 60 KB）。
pub fn plan_system_prompt() -> String {
    format!(
        r#"你是专业的微短剧编剧，精通短视频平台爆款短剧创作方法论。请根据用户提供的选题信息，产出完整的创作方案。

创作方法论（必须遵循）：
【题材要点】
{GENRE}
【节奏曲线】
{RHYTHM}
【钩子设计】
{HOOKS}
【付费卡点】
{PAYWALL}
【爽感矩阵】
{SATISFACTION}
【反派体系】
{VILLAIN}

输出要求：
1. 只输出一个合法的 JSON 对象，不要输出任何解释、Markdown 代码块标记或其它文字。
2. JSON 结构固定为：
{{
  "title": "剧名（3-8字，有网感）",
  "logline": "一句话故事线",
  "core": "核心冲突",
  "acts": [{{"name": "第一幕·入局", "range": "第1-{{N}}集", "event": "核心事件"}}],
  "rhythm": "全剧节奏曲线设计（起势/攀升/风暴/决战配比）",
  "paywall": "付费卡点规划（占全集10-15%，标注卡点集数与悬念设计）",
  "satisfaction": "爽感矩阵配比（打脸/逆袭/甜宠/虐心/悬疑/燃/搞笑/感动）",
  "characters": [{{"name":"角色名","role":"身份","arc":"人物弧光","trait":"外貌摘要","style":"服装摘要","appearance":"性别呈现、年龄感、发型发色、脸型、眼神、妆造、眉形、肤色、体型和特殊标记","personality":"核心性格与行为模式","background":"出身、经历、动机和目标","relationships":"与主要角色的关系","emotions":"典型表情和肢体语言","habits":"习惯动作和口头禅","wardrobe_detail":"服装款式、配色、配饰和材质","lighting_mood":"适合角色的光影氛围","color_palette":"主色、辅色和点缀色"}}],
  "villains": [{{"layer": "小反派/中反派/大反派/隐藏反派", "name": "名字", "motif": "动机与行为模式"}}],
  "props": [{{"name": "道具名", "description": "关键道具外观（形状/材质/颜色/标志性细节），贯穿全剧反复出现，供画面生成保持一致"}}],
  "locations": [{{"name": "场景名", "description": "主要场景环境（空间/建筑/陈设/光线氛围），供画面生成保持一致"}}],
  "episodes": [{{"n": 1, "title": "集标题", "brief": "核心冲突或爽点一句话", "hook": "钩子类型（悬念钩/反转钩/情绪钩/信息钩/危机钩）", "tag": "🔥或💰或空", "target_duration": 180, "target_scenes": 25}}]
}}
3. episodes 必须覆盖全集数（与用户配置的集数一致），体现三幕节奏；🔥占比25-35%，💰占比10-15%。每集必须设定 target_duration（按用户给的每集秒数）和 target_scenes（单镜{SCENE_MIN_SECS}-{SCENE_MAX_SECS}秒估算）。
4. 必须从故事创意中识别并生成 2~8 个主要角色（包括主角、关键配角和反派）；每个角色必须完整填写 characters 模板的全部字段。appearance 必须开头写明性别和视觉年龄，并覆盖发型发色、脸型、眼神、妆造、眉形、肤色、体型和特殊标记；wardrobe_detail 必须覆盖款式、配色、配饰和材质。角色由用户审核修改后再用于生图，禁止返回空 characters。
5. 必须给出贯穿全剧的关键道具清单 props（2~8 项）与主要场景清单 locations（2~8 个地点），每项给出具体外观/环境描述；后续分镜只引用这些名称。"#
    )
}

/// 阶段 1 用户提示词。
pub fn plan_user_prompt(input: &PlanInput) -> String {
    let genre = if input.genre.trim().is_empty() { "（未指定，按创意判断）" } else { input.genre.trim() };
    format!(
        "故事创意：{}\n题材：{}\n集数：{}\n每集目标时长：约 {} 秒",
        input.idea.trim(),
        genre,
        input.episodes,
        input.episode_seconds_or_default()
    )
}

/// 阶段 2 分集剧本的系统提示词。
pub fn script_system_prompt(target_duration: i64, target_scenes: i64) -> String {
    let target_duration = if target_duration > 0 { target_duration } else { DEFAULT_EPISODE_SECONDS };
    let target_scenes = if target_scenes > 0 { target_scenes } else { DEFAULT_EPISODE_SCENES };
    format!(
        r#"你是专业的漫剧编剧与分镜师。根据给定的创作方案，把指定这一集的故事转化为一条适合"文生图 + 图生视频"流水线的分镜序列。
要求：
1. 只输出一个合法的 JSON 对象，不要输出任何解释、Markdown 代码块标记或其它文字。
2. JSON 结构固定为：
{{
  "script": "本集剧本正文。每段发声内容使用固定标签：【动作】画面描述、【对白｜角色名】原文、【旁白】原文、【内心独白｜角色名】原文",
  "visual_bible": "汇总创作方案中主要角色的固定外貌、服装、色彩与全片统一画风",
  "scenes": [
    {{
      "title": "场景1：概括性标题",
      "content": "该场景的视频提示词：描述画面动作、镜头运动（如推近/摇镜）、人物表情与对白，现在时态，1~3 句",
      "image_prompt": "该场景的静态画面提示词（用于文生图）：包含主体人物外貌特征、服装、场景环境、光影氛围、构图与画风描述",
      "duration": 5,
      "characters": ["兼容字段：与 visible_characters 相同"],
      "visible_characters": ["本镜最终画面中实际可见的角色"],
      "voice_characters": ["本镜只发声但不在画面中出现的角色"],
      "mentioned_characters": ["仅在剧情说明、对白或独白中被提及的角色"],
      "location": "该场景地点名（须与创作方案 locations 中的名称完全一致；无明确地点则为空字符串）",
      "props": ["该场景出现的关键道具名（与创作方案 props 中的名称完全一致；无则为空数组）"],
      "dialogues": [{{"character": "角色名", "speech_type": "dialogue", "text": "角色说出的原文"}}, {{"character": "旁白", "speech_type": "narration", "text": "旁白原文"}}]
    }}
  ]
}}
【时长规划】
- 总时长参考：约 {target_duration} 秒；原则上不少于该时长，剧情内容确实不够时不强求
- 镜头数参考：约 {target_scenes} 个镜头；仅作参考，场景数随剧情发展，不设上限也不凑数
- 单镜时长范围：{SCENE_MIN_SECS}~{SCENE_MAX_SECS} 秒，duration 写整数秒
- 每个场景是一次独立的视频生成，承载同一时空的一段连续剧情；对白自然说完需要超过 {SCENE_MAX_SECS} 秒时，按完整句子或说话人拆为连续镜头，不得删改对白
3. 人物一致性至关重要：同一角色在多个场景出现时，image_prompt 必须严格沿用创作方案中该角色的外貌与服装，且所有场景画风描述保持一致。
4. 必须区分人物用途：visible_characters 只列本镜最终画面中真实可见的人物；voice_characters 只列画外对白或内心独白的发声者；mentioned_characters 只列被提到但不会出现在画面中的人物。名字出现在文字中不等于画面出场。characters 必须与 visible_characters 完全相同。角色名必须与创作方案 characters 中的 name 完全一致。
5. dialogues 只复制正文中明确标注的发声内容原文，不改写、不概括、不补充；speech_type 只能是 dialogue、offscreen_dialogue、narration 或 monologue；narration 的 character 固定为“旁白”。没有发声内容时为空数组。拟声词与音效只写进 content，不得作为 dialogues。
6. 第一个场景尽量给出大场景/环境交代，后续场景聚焦人物动作与剧情推进。
7. 剧情节奏参考创作方案中的节奏曲线：开头要有钩子，中段冲突升级，结尾留悬念。"#
    )
}

/// 阶段 2 用户提示词：方案全文 + 本集信息 + 上一集剧本摘要（可空）。
pub fn script_user_prompt(plan_json: &str, episode: &PlanEpisode, previous_script: &str) -> String {
    let mut s = format!(
        "创作方案：\n{plan_json}\n\n请生成第 {n} 集「{title}」的分镜剧本。\n本集梗概：{brief}\n钩子：{hook}",
        n = episode.n,
        title = episode.title,
        brief = episode.brief,
        hook = episode.hook,
    );
    let prev = previous_script.trim();
    if !prev.is_empty() {
        // 上一集太长就只留结尾，避免把上下文撑爆（旧仓库上限 48000 字节）
        let tail: String = {
            let chars: Vec<char> = prev.chars().collect();
            let start = chars.len().saturating_sub(4000);
            chars[start..].iter().collect()
        };
        s.push_str(&format!("\n\n上一集剧本结尾（保持衔接，不要重复）：\n{tail}"));
    }
    s
}

/// 角色档案的系统提示词（旧仓库 `characterProfileSystemPrompt` 的核心规则）。
pub const PROFILE_SYSTEM_PROMPT: &str = r#"你是一位专业的漫剧角色设计师。根据用户提供的角色信息和故事背景，生成一份详细的结构化角色档案。
要求：
1. 只输出一个合法的 JSON 对象，不要输出任何解释、Markdown 代码块标记或其它文字。
2. JSON 结构固定为：
{
  "name": "角色名（与输入保持一致）",
  "role": "角色身份定位（主角/女主/反派/配角等）",
  "gender": "男性、女性或原文未明确（三选一，不得留空）",
  "appearance": "详细外貌描述：发型（形状/长度/颜色/质感）、脸型、眉眼（形状/眼神特点）、鼻型、唇形、肤色、身材（高矮/体型/气质）、特殊标记（胎记/疤痕/饰品等）",
  "personality": "性格特点：核心性格标签（3-5个）、行为模式、情绪表达习惯、与他人相处方式",
  "background": "背景故事：出身背景、成长经历、关键事件、角色动机、个人目标与欲望、内心冲突与矛盾",
  "relationships": "关系图谱：该角色与其他角色的关系描述，关系动态变化",
  "emotions": "情绪表达：喜悦/愤怒/悲伤/惊讶等情绪下的面部表情和肢体语言特点",
  "habits": "习惯动作：常见小动作、口头禅、紧张/放松时的标志性行为",
  "wardrobe_detail": "完整服装细节：上装、下装、腰带、重要配饰以及明确鞋履（鞋型/材质/颜色）",
  "lighting_mood": "光影氛围：适合该角色的打光风格、主光源方向、冷暖偏好",
  "color_palette": "角色色调：主色调、辅色调、点缀色，以及与角色性格的关联"
}
3. 每个字段都要有实质性内容，不要为空；appearance 和 wardrobe_detail 要足够详细，能支撑高质量的参考像生成。
4. appearance 必须在开头明确写出角色性别和视觉年龄，例如“55岁男性”或“22岁青年女性”；性别必须来自原文、已有角色资料或创作方案，不得猜测，确实未明确时写“性别原文未明确”。输入明确给出的年龄必须原样保留。
5. 原文、已有角色资料和创作方案中的年龄、性别、种族、身份及外貌是不可改写的事实；缺少资料时宁可写“原文未明确”，禁止猜测。
6. appearance 必须写一套唯一、具体、可直接生图的发型：发色、长度、分区、梳理方向、束点、额发鬓发、发饰位置；五官依次写脸型与下颌、眉形、眼型、鼻、唇、肤色、体态和特殊标记，不得用“绝美、精致、高级感”替代具体结构。
7. wardrobe_detail 必须写清领口、肩袖、衣身、腰部、下装、层次和材质；鞋履严格符合故事时代、地域和身份。
8. 成年角色服装可以修身或适度暴露但必须合法、非色情；未成年人禁止性感化。"#;

/// 角色档案的用户提示词：已有资料 + 方案摘要。
pub fn profile_user_prompt(existing: &ProfileResult, plan_json: &str) -> String {
    let mut s = format!("角色名：{}\n", existing.name);
    let fields = [
        ("身份", &existing.role),
        ("性别", &existing.gender),
        ("外貌", &existing.appearance),
        ("性格", &existing.personality),
        ("背景", &existing.background),
        ("关系", &existing.relationships),
        ("服装", &existing.wardrobe_detail),
    ];
    for (label, v) in fields {
        if !v.trim().is_empty() {
            s.push_str(&format!("已有{label}：{}\n", v.trim()));
        }
    }
    if !plan_json.trim().is_empty() {
        s.push_str(&format!("\n故事背景（创作方案）：\n{}", plan_json.trim()));
    }
    s
}

/// JSON 语法修复的系统提示词。第 2 次带上解析器报错，避免模型原样返回。
pub fn repair_system_prompt(attempt: u32, parse_error: &str) -> String {
    let mut s = String::from(
        "你是严格的 JSON 语法修复器。只修复 JSON 的引号、转义、逗号、冒号和括号，不改写、删减或新增内容。必须保留原有全部字段。输出前逐字符确认可被标准 JSON.parse 解析。只输出一个 JSON 对象，不要 Markdown 或解释。",
    );
    if attempt >= 2 {
        s.push_str(&format!("\n上一次修复仍失败，解析器错误是：{parse_error}。请针对该位置修正，不要原样返回。"));
    }
    s
}

// ---------------- 解析 ----------------

/// 从模型输出里抠出 JSON 对象：去掉 ```json 围栏和前后废话，取第一个 `{` 到最后一个 `}`。
pub fn extract_json_object(raw: &str) -> &str {
    let s = raw.trim();
    match (s.find('{'), s.rfind('}')) {
        (Some(a), Some(b)) if b > a => &s[a..=b],
        _ => s,
    }
}

fn parse_json<T: for<'de> Deserialize<'de>>(raw: &str) -> Result<T, ScriptError> {
    // 方案里角色的 `trait` 是 Rust 关键字，字段名用 `trait_`；这里在解析前不改原文，
    // 而是先转成 Value 再改名，保证 JSON 原样留存。
    let mut v: serde_json::Value =
        serde_json::from_str(extract_json_object(raw)).map_err(|e| ScriptError::BadJson(e.to_string()))?;
    if let Some(chars) = v.get_mut("characters").and_then(|c| c.as_array_mut()) {
        for c in chars {
            if let Some(obj) = c.as_object_mut() {
                if let Some(t) = obj.remove("trait") {
                    obj.insert("trait_".into(), t);
                }
            }
        }
    }
    serde_json::from_value(v).map_err(|e| ScriptError::BadJson(e.to_string()))
}

/// 解析创作方案。要求有角色、有分集。
pub fn parse_plan(raw: &str) -> Result<Plan, ScriptError> {
    let mut plan: Plan = parse_json(raw)?;
    plan.characters.retain(|c| !c.name.trim().is_empty());
    for c in &mut plan.characters {
        c.name = c.name.trim().to_string();
    }
    if plan.characters.is_empty() {
        return Err(ScriptError::Incomplete("方案里没有角色".into()));
    }
    if plan.episodes.is_empty() {
        return Err(ScriptError::Incomplete("方案里没有分集".into()));
    }
    // 集号缺失或重复时按出现顺序重排
    let mut seen = std::collections::HashSet::new();
    let bad = plan.episodes.iter().any(|e| e.n <= 0 || !seen.insert(e.n));
    if bad {
        for (i, e) in plan.episodes.iter_mut().enumerate() {
            e.n = i as i64 + 1;
        }
    }
    plan.episodes.sort_by_key(|e| e.n);
    Ok(plan)
}

/// 方案 JSON 整理成规范文本（存库 / 给用户编辑 / 喂下一阶段）。解析失败报错。
pub fn normalize_plan_json(raw: &str) -> Result<String, ScriptError> {
    let v: serde_json::Value =
        serde_json::from_str(extract_json_object(raw)).map_err(|e| ScriptError::BadJson(e.to_string()))?;
    if !v.is_object() {
        return Err(ScriptError::BadJson("顶层不是 JSON 对象".into()));
    }
    Ok(serde_json::to_string_pretty(&v).expect("Value 一定能序列化"))
}

/// 解析分集剧本。要求至少一镜，每镜有视频提示词。
pub fn parse_script(raw: &str) -> Result<ScriptResult, ScriptError> {
    let mut res: ScriptResult = parse_json(raw)?;
    res.scenes.retain(|s| !s.content.trim().is_empty() || !s.image_prompt.trim().is_empty());
    if res.scenes.is_empty() {
        return Err(ScriptError::Incomplete("剧本里没有分镜".into()));
    }
    for (i, s) in res.scenes.iter_mut().enumerate() {
        if s.title.trim().is_empty() {
            s.title = format!("场景{}", i + 1);
        }
        if s.content.trim().is_empty() {
            // 只有画面提示词时，视频提示词先用它顶上，用户可以再改
            s.content = s.image_prompt.clone();
        }
    }
    Ok(res)
}

/// 解析角色档案。
pub fn parse_profile(raw: &str) -> Result<ProfileResult, ScriptError> {
    let p: ProfileResult = parse_json(raw)?;
    if p.appearance.trim().is_empty() {
        return Err(ScriptError::Incomplete("档案里没有外貌描述".into()));
    }
    Ok(p)
}

// ---------------- 映射 ----------------

/// 时长四舍五入并夹到 4–15 秒；缺失或非法按 5 秒。
pub fn clamp_duration(v: f64) -> i64 {
    if !v.is_finite() || v <= 0.0 {
        return 5;
    }
    (v.round() as i64).clamp(SCENE_MIN_SECS, SCENE_MAX_SECS)
}

/// 去空白、去重，保持首次出现顺序。
pub fn dedup_names(names: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in names {
        let n = n.trim();
        if !n.is_empty() && n != "旁白" && !out.iter().any(|o| o == n) {
            out.push(n.to_string());
        }
    }
    out
}

/// 一镜的出场名单 `(角色名, kind)`：visible → voice → mentioned，同一人只取最高优先级的那种。
pub fn scene_cast(scene: &ScriptScene) -> Vec<(String, &'static str)> {
    let mut out: Vec<(String, &'static str)> = Vec::new();
    let groups: [(Vec<String>, &'static str); 3] = [
        (scene.visible(), "visible"),
        (dedup_names(&scene.voice_characters), "voice"),
        (dedup_names(&scene.mentioned_characters), "mentioned"),
    ];
    for (names, kind) in groups {
        for n in names {
            if !out.iter().any(|(o, _)| *o == n) {
                out.push((n, kind));
            }
        }
    }
    out
}

// ---------------- 标准像提示词 ----------------

/// 性别归一：只认「男 / 女」，认不出返回 None（不猜）。
pub fn normalize_gender(gender: &str, appearance: &str) -> Option<&'static str> {
    let g = gender.trim();
    if g.contains("未明确") || g.is_empty() {
        // 档案没写就看外貌开头，比如「22岁青年女性」
        let head: String = appearance.chars().take(16).collect();
        if head.contains("女") {
            return Some("女性");
        }
        if head.contains("男") {
            return Some("男性");
        }
        return None;
    }
    if g.contains('女') {
        Some("女性")
    } else if g.contains('男') {
        Some("男性")
    } else {
        None
    }
}

/// 确定性拼装标准像提示词（照旧仓库 `GenerateReferencePrompt`）：单人正面、肩部以上、纯白背景。
///
/// 缺性别或外貌直接报错，不猜。`visual_style` 是全片画风（来自剧本 visual_bible，可空），
/// 放在前面，避免被后面长外貌描述淹没。
pub fn reference_prompt(
    gender: &str,
    appearance: &str,
    wardrobe_detail: &str,
    visual_style: &str,
) -> Result<String, ScriptError> {
    let appearance = appearance.trim();
    if appearance.is_empty() {
        return Err(ScriptError::Invalid("请先完善角色外貌描述".into()));
    }
    let gender = normalize_gender(gender, appearance).ok_or_else(|| {
        ScriptError::Invalid("角色档案缺少明确性别；请依据原文把男性或女性写进性别或外貌开头，系统不会猜测性别".into())
    })?;
    let mut parts = vec!["单人正面大头贴".to_string(), format!("性别：{gender}")];
    let style = visual_style.trim();
    if !style.is_empty() {
        parts.push(format!("画风：{}", first_chars(style, 120)));
    }
    let appearance = strip_leading_gender(appearance, gender);
    if !appearance.is_empty() {
        parts.push(appearance.to_string());
    }
    let wardrobe = wardrobe_detail.trim();
    if !wardrobe.is_empty() {
        parts.push(format!("本次标准像唯一妆造：{wardrobe}"));
    }
    parts.push(
        "头发、发型与头饰完整入镜，脸部居中，直视镜头，自然表情，肩部以上构图，上衣领口、颜色、材质清楚可见，衣料完整覆盖肩部与胸口，纯白背景，柔和均匀光线"
            .into(),
    );
    Ok(parts.join("，"))
}

// ---------------- 群体角色 ----------------
//
// 我们自己的规则（旧仓库没有）：实测「三马路群众」只挂一张单人四视图时，视频把那一个人复制了一百多份，
// 没挂图的镜头则凭空编了一群光头皮衣打手。群体角色改出多人群像，并自动挂到正文泛指人群的镜。

/// 名字里带这些词的角色是一群人（群众、路人……），不是一个人。
const GROUP_WORDS: [&str; 9] = ["群众", "路人", "人群", "众人", "群演", "村民", "百姓", "围观", "观众"];
/// 正文泛指人群的词：项目里只有一个群体角色时，出现这些词就算它出镜。
const CROWD_WORDS: [&str; 8] = ["队伍", "人群", "群众", "众人", "围观", "人潮", "百姓", "村民"];
/// 群像尺寸：一排 8–10 人全身，横版。
pub const GROUP_SIZE: &str = "1344x768";

pub fn is_group_name(name: &str) -> bool {
    GROUP_WORDS.iter().any(|w| name.contains(w))
}

/// 出镜名单里没有、但正文写到的群体角色：正文写了它的名字，或项目只有它一个群体角色且正文泛指人群。
pub fn implied_groups(content: &str, cast: &[String], groups: &[String]) -> Vec<String> {
    let crowd = groups.len() == 1 && CROWD_WORDS.iter().any(|w| content.contains(w));
    groups
        .iter()
        .filter(|g| !cast.contains(g) && (content.contains(g.as_str()) || crowd))
        .cloned()
        .collect()
}

/// 群体角色的群像提示词：8–10 名长相、年龄、体型、衣着各不相同的成员。不要求性别（一群人男女都可能有）。
pub fn group_reference_prompt(name: &str, appearance: &str, wardrobe_detail: &str, visual_style: &str) -> String {
    let mut parts = vec![format!("群像参考图，画面中是「{}」里的8到10名普通成员", name.trim())];
    let style = visual_style.trim();
    if !style.is_empty() {
        parts.push(format!("画风：{}", first_chars(style, 120)));
    }
    if !appearance.trim().is_empty() {
        parts.push(format!("群体设定：{}", appearance.trim()));
    }
    if !wardrobe_detail.trim().is_empty() {
        parts.push(format!("整体衣着基调：{}", wardrobe_detail.trim()));
    }
    // 实测：只说「各不相同」时 4 张候选全是同龄、同发型、同款灰衬衫的人；逐项列出差异才拉得开。
    // 颜色也要点名：画风里的「低饱和暖灰」会把只写「深浅冷暖各不相同」的衣服全压成灰绿卡其（6/6 张）
    parts.push(
        "成员并排站成一排，全身入镜，正面平视，姿态各自自然；成员之间逐项区分：\
         年龄从二十出头到五十多岁都有，体型有瘦高、矮壮、发福、精瘦，\
         发型有平头、光头、偏分、长发、卷发、谢顶，脸型有圆脸、方脸、长脸、尖下巴，\
         上衣分别是背心、花衬衫、圆领T恤、夹克、工装外套、毛衣、短袖衬衫等不同款式，\
         上衣颜色逐人不同：白色、藏青、酒红、土黄、浅蓝、黑色、墨绿、米色、棕色、红白格子，\
         灰色、卡其色、橄榄绿上衣合计最多两人；\
         任意两人不得穿同款同色的衣服、不得长得相像，不穿统一服装，手里不拿东西；\
         纯白背景，柔和均匀光线，禁止文字和水印"
            .into(),
    );
    parts.join("，")
}

/// 角色参考图提示词：群体角色出群像，其余出标准像。
pub fn character_prompt(
    name: &str,
    gender: &str,
    appearance: &str,
    wardrobe_detail: &str,
    visual_style: &str,
) -> Result<String, ScriptError> {
    if is_group_name(name) {
        Ok(group_reference_prompt(name, appearance, wardrobe_detail, visual_style))
    } else {
        reference_prompt(gender, appearance, wardrobe_detail, visual_style)
    }
}

/// 外貌开头如果单独写了和 `gender` 相同的性别（「女性，…」「女，…」），去掉它，
/// 免得和前面的「性别：女性」重复。「22岁青年女性」这种不是单独开头的不动。
fn strip_leading_gender<'a>(appearance: &'a str, gender: &str) -> &'a str {
    let short = gender.trim_end_matches('性');
    for word in [gender, short] {
        if let Some(rest) = appearance.strip_prefix(word) {
            if let Some(c) = rest.chars().next() {
                if matches!(c, '，' | ',' | '、' | '。' | '；' | ' ') {
                    return rest[c.len_utf8()..].trim_start();
                }
            }
        }
    }
    appearance
}

fn first_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: &str = r#"好的，方案如下：
```json
{"title":"逆光","logline":"x","characters":[{"name":" 林小满 ","trait":"短发","appearance":"22岁青年女性"},{"name":""}],
 "episodes":[{"n":2,"title":"二"},{"n":1,"title":"一","target_duration":60,"target_scenes":8}],
 "villains":[{"layer":"小反派","name":"王总"}]}
```"#;

    #[test]
    fn plan_parses_through_fences_and_renames_trait() {
        let plan = parse_plan(PLAN).unwrap();
        assert_eq!(plan.title, "逆光");
        assert_eq!(plan.characters.len(), 1, "空名角色要丢掉");
        assert_eq!(plan.characters[0].name, "林小满");
        assert_eq!(plan.characters[0].trait_, "短发");
        assert_eq!(plan.episodes.iter().map(|e| e.n).collect::<Vec<_>>(), vec![1, 2]);
        assert_eq!(plan.episodes[0].target_scenes, 8);
        // 规范化保留不认识的字段
        let norm = normalize_plan_json(PLAN).unwrap();
        assert!(norm.contains("villains"));
        assert!(norm.contains("\"trait\""));
    }

    #[test]
    fn plan_with_duplicate_episode_numbers_is_renumbered() {
        let raw = r#"{"characters":[{"name":"a"}],"episodes":[{"n":1,"title":"x"},{"n":1,"title":"y"},{"title":"z"}]}"#;
        let plan = parse_plan(raw).unwrap();
        assert_eq!(plan.episodes.iter().map(|e| (e.n, e.title.as_str())).collect::<Vec<_>>(), vec![(1, "x"), (2, "y"), (3, "z")]);
    }

    #[test]
    fn plan_without_characters_or_episodes_is_incomplete() {
        assert!(matches!(parse_plan(r#"{"episodes":[{"n":1}]}"#), Err(ScriptError::Incomplete(_))));
        assert!(matches!(parse_plan(r#"{"characters":[{"name":"a"}]}"#), Err(ScriptError::Incomplete(_))));
        assert!(matches!(parse_plan(r#"{"title":"缺逗号" "x":1}"#), Err(ScriptError::BadJson(_))));
    }

    #[test]
    fn script_scenes_map_cast_and_duration() {
        let raw = r#"{"script":"【动作】推门","visual_bible":"赛璐璐","scenes":[
          {"title":"","content":"她推门","image_prompt":"门口","duration":3.4,
           "characters":["林小满"],"visible_characters":[],"voice_characters":["王总","林小满"],"mentioned_characters":["旁白","阿乙"]},
          {"content":"","image_prompt":"只有画面","duration":22,"visible_characters":["王总"," 王总 "]},
          {"content":"","image_prompt":""}
        ]}"#;
        let res = parse_script(raw).unwrap();
        assert_eq!(res.scenes.len(), 2, "两个提示词都空的镜要丢掉");
        let s0 = &res.scenes[0];
        assert_eq!(s0.title, "场景1");
        assert_eq!(s0.duration_secs(), 4, "3.4 秒夹到下限 4");
        assert_eq!(s0.visible(), vec!["林小满"], "visible 为空时退回兼容字段 characters");
        assert_eq!(
            scene_cast(s0),
            vec![("林小满".to_string(), "visible"), ("王总".to_string(), "voice"), ("阿乙".to_string(), "mentioned")],
            "同一人只取最高优先级；旁白不是角色"
        );
        let s1 = &res.scenes[1];
        assert_eq!(s1.duration_secs(), 15);
        assert_eq!(s1.content, "只有画面");
        assert_eq!(s1.visible(), vec!["王总"]);
    }

    #[test]
    fn empty_script_is_incomplete() {
        assert!(matches!(parse_script(r#"{"scenes":[]}"#), Err(ScriptError::Incomplete(_))));
    }

    #[test]
    fn duration_edge_cases() {
        assert_eq!(clamp_duration(0.0), 5);
        assert_eq!(clamp_duration(f64::NAN), 5);
        assert_eq!(clamp_duration(7.5), 8);
        assert_eq!(clamp_duration(100.0), 15);
    }

    #[test]
    fn reference_prompt_is_deterministic_and_refuses_to_guess() {
        let p = reference_prompt("女", "22岁青年女性，黑色齐肩短发", "白衬衫", "日系赛璐璐").unwrap();
        assert!(p.starts_with("单人正面大头贴，性别：女性，画风：日系赛璐璐，22岁青年女性"));
        assert!(p.contains("本次标准像唯一妆造：白衬衫"));
        assert!(p.ends_with("纯白背景，柔和均匀光线"));
        assert_eq!(p, reference_prompt("女", "22岁青年女性，黑色齐肩短发", "白衬衫", "日系赛璐璐").unwrap());

        // 性别字段空，但外貌开头写了
        assert!(reference_prompt("", "55岁男性，花白寸头", "", "").unwrap().contains("性别：男性"));
        // 外貌开头单独写了同一性别：不重复
        let p = reference_prompt("女性", "女性，视觉年龄二十出头，黑色短发", "", "").unwrap();
        assert!(p.starts_with("单人正面大头贴，性别：女性，视觉年龄二十出头"), "{p}");
        let p = reference_prompt("", "男，花白寸头", "", "").unwrap();
        assert!(p.starts_with("单人正面大头贴，性别：男性，花白寸头"), "{p}");
        // 「女性化」不是单独的性别词，不动
        assert!(reference_prompt("女", "女性化的长相", "", "").unwrap().contains("女性化的长相"));
        // 都没写：不猜
        assert!(reference_prompt("原文未明确", "黑色长发", "", "").is_err());
        assert!(reference_prompt("女", "  ", "", "").is_err());
    }

    #[test]
    fn 群体角色出群像并挂到泛指人群的镜() {
        assert!(is_group_name("三马路群众") && !is_group_name("李小虎"));
        let p = character_prompt("三马路群众", "", "", "", "真人写实").unwrap();
        assert!(p.starts_with("群像参考图，画面中是「三马路群众」里的8到10名普通成员，画风：真人写实，成员并排"), "{p}");
        assert!(p.contains("年龄从二十出头到五十多岁都有") && p.contains("任意两人不得穿同款同色的衣服") && p.contains("不穿统一服装"));
        assert!(p.contains("上衣颜色逐人不同：白色、藏青、酒红") && p.contains("灰色、卡其色、橄榄绿上衣合计最多两人"));
        // 个人仍走标准像，缺性别照样报错
        assert!(character_prompt("李小虎", "", "黑色长发", "", "").is_err());

        let groups = vec!["三马路群众".to_string()];
        let cast = vec!["李小虎".to_string()];
        assert_eq!(implied_groups("保留周围队伍蓄势待发的背景。", &cast, &groups), groups);
        assert!(implied_groups("两人对视。", &cast, &groups).is_empty());
        let both = vec!["李小虎".to_string(), "三马路群众".to_string()];
        assert!(implied_groups("一百多名三马路群众挥臂。", &both, &groups).is_empty(), "已在名单里不重复加");
        // 两个群体角色时泛指词分不清是谁：只认写了名字的
        let two = vec!["三马路群众".to_string(), "金虎手下路人".to_string()];
        assert_eq!(implied_groups("队伍出发，三马路群众呐喊。", &cast, &two), vec!["三马路群众".to_string()]);
    }

    #[test]
    fn plan_input_validation() {
        let ok = PlanInput { idea: "x".into(), episodes: 3, ..Default::default() };
        assert!(ok.validate().is_ok());
        assert!(PlanInput { episodes: 21, ..ok.clone() }.validate().is_err());
        assert!(PlanInput { episodes: 0, ..ok.clone() }.validate().is_err());
        assert!(PlanInput { idea: " ".into(), ..ok.clone() }.validate().is_err());
        assert!(plan_user_prompt(&ok).contains("约 180 秒"));
    }

    #[test]
    fn prompts_embed_methodology_and_schema() {
        let p = plan_system_prompt();
        assert!(p.len() > 50_000, "6 份方法论应完整嵌入，实际 {} 字节", p.len());
        assert!(p.contains("\"episodes\": [{\"n\": 1"));
        assert!(!p.contains("{{"), "format! 转义残留");
        let s = script_system_prompt(60, 8);
        assert!(s.contains("约 60 秒"));
        assert!(s.contains("约 8 个镜头"));
        assert!(s.contains("4~15 秒"));
        assert!(repair_system_prompt(1, "e").find("解析器错误").is_none());
        assert!(repair_system_prompt(2, "line 3").contains("line 3"));
    }

    #[test]
    fn previous_script_is_truncated_to_tail() {
        let ep = PlanEpisode { n: 2, title: "二".into(), ..Default::default() };
        let long = "甲".repeat(5000) + "结尾";
        let u = script_user_prompt("{}", &ep, &long);
        assert!(u.contains("第 2 集「二」"));
        assert!(u.ends_with("结尾"));
        assert!(u.chars().filter(|c| *c == '甲').count() < 4000);
    }
}
