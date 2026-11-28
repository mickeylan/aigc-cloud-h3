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

// ---------------- 视频提示词里的对白 ----------------

/// 视频里不要字幕和任何画面文字。实测压不住：老仓库 3 镜里仍有 2 镜烧了中文字幕，先留着这句。
const NO_ON_SCREEN_TEXT: &str = "No subtitles, captions, speaker labels, or any other on-screen text.";
const SOUNDSCAPE_WITH_SPEECH: &str = "Only natural location ambience and physically motivated diegetic action sounds are present. Structured speech appears only in the <d> lines above; no additional speech, voices, narration, singing, humming, or music.";
const SOUNDSCAPE_SILENT: &str = "Only natural location ambience and physically motivated diegetic action sounds are present. No dialogue, human voice, narration, singing, humming, or music.";

/// 把结构化对白按旧仓库的 H3 语法拼进视频提示词，让视频模型自带的音轨把台词说出来（不另做配音）。
///
/// 照旧仓库 `renderStructuredDialogue` / `stripStructuredDialogueFromAction`：
/// - 台词字节只来自 `dialogues`；`content` 里原样写着的台词先删掉，统一写成
///   `X (S1) says: <d>[Chinese] …</d>.`。实测用中文「老板开口说：“…”」，模型会把「老板开口说」也念出来。
/// - 同一说话人同一个 `(Sn)`，旁白共用一个；内心独白和旁白嘴唇不动。
/// - 末尾写死声音约束和「不要字幕」。
pub fn video_prompt(content: &str, dialogues: &[Dialogue]) -> String {
    let clean = |t: &str| t.trim().trim_matches(|c| matches!(c, '“' | '”' | '"' | '「' | '」')).trim().to_string();
    let spoken: Vec<(&Dialogue, String)> =
        dialogues.iter().map(|d| (d, clean(&d.text))).filter(|(_, t)| !t.is_empty()).collect();

    // 台词连同前面的冒号一起删：实测留下「高声下令：」，模型会把后面的动作描写当台词念出来
    let mut body = content.trim().to_string();
    for (_, text) in &spoken {
        for colon in ["：", ":", ""] {
            for (l, r) in [("“", "”"), ("「", "」"), ("\"", "\""), ("", "")] {
                body = body.replace(&format!("{colon}{l}{text}{r}"), "。");
            }
        }
    }
    // 一对引号里有好几句台词时，逐句删完会剩「：“。”」这种空壳
    let mut body = strip_empty_quotes(&body);
    for (from, to) in [("。。", "。"), ("。，", "。"), ("，。", "。")] {
        while body.contains(from) {
            body = body.replace(from, to);
        }
    }
    let body = body
        .lines()
        .map(str::trim)
        .filter(|l| !is_dialogue_residue(l, &spoken))
        .collect::<Vec<_>>()
        .join("\n");
    let body = visualise_speech(&body, !spoken.is_empty());

    let mut ids: Vec<String> = Vec::new();
    let mut lines = Vec::new();
    for (d, text) in &spoken {
        let narration = d.speech_type == "narration";
        let who = if narration { "__narrator__" } else { d.character.trim() };
        let who = if who.is_empty() { "角色" } else { who };
        let n = match ids.iter().position(|w| w == who) {
            Some(i) => i + 1,
            None => {
                ids.push(who.to_string());
                ids.len()
            }
        };
        lines.push(match d.speech_type.as_str() {
            "narration" => format!(
                "Audio-only narration track (S{n}) says: <d>[Chinese] {text}</d>. Visible action continues independently of the audio narration."
            ),
            "monologue" => format!(
                "{who} (S{n}) delivers an internal monologue: <d>[Chinese] {text}</d> while their lips remain completely closed."
            ),
            "offscreen_dialogue" => {
                format!("{who} (S{n}) says in a clearly identified off-screen voice: <d>[Chinese] {text}</d>.")
            }
            _ => format!("{who} (S{n}) says: <d>[Chinese] {text}</d>."),
        });
    }

    let soundscape = if lines.is_empty() { SOUNDSCAPE_SILENT } else { SOUNDSCAPE_WITH_SPEECH };
    let mut parts = vec![body];
    parts.extend(lines);
    parts.push(format!("{soundscape} {NO_ON_SCREEN_TEXT}"));
    parts.retain(|p| !p.is_empty());
    parts.join("\n")
}

/// 把只剩标点的引号对（连同前面的冒号）换成「。」：`应道：“。”说完` → `应道。说完`。
fn strip_empty_quotes(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<char> = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        let close = match chars[i] {
            '“' => Some('”'),
            '「' => Some('」'),
            '"' => Some('"'),
            _ => None,
        };
        if let Some(close) = close {
            if let Some(len) = chars[i + 1..].iter().position(|&c| c == close) {
                let inner = &chars[i + 1..i + 1 + len];
                if inner.iter().all(|c| c.is_whitespace() || "。，、！？；…!?,.".contains(*c)) {
                    while matches!(out.last(), Some('：' | ':' | ' ')) {
                        out.pop();
                    }
                    out.push('。');
                    i += len + 2;
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out.into_iter().collect()
}

const LIPS_MOVING: &str = "唇部自然开合";
const LIPS_CLOSED: &str = "唇部保持闭合";
const LIPS_STOP: &str = "唇部停止开合并闭合";
/// 按出现位置取最靠前的一个；`开口` 排在 `回应` 前面也无妨，取的是位置不是列表顺序。
const SPEECH_VERBS: &[&str] = &[
    "下令", "命令", "吩咐", "宣布", "应道", "回应", "回答", "开口", "呐喊", "喊", "喝道", "骂道", "交代", "陈述", "说明",
    "强调", "询问", "念叨", "嘟囔", "说", "讲", "问",
];

/// 正文里带「说话」意思的描写换成看得见的嘴部/神情动作，照旧仓库 `visualiseSpeechPerformanceNarration`。
///
/// 实测（老仓库 3 镜 v2）：正文里已经没有台词了，模型仍把「高声下令」「语气认真」「没急着开口，只等他把话交代完」
/// 「说完」所在的整句描写当台词念出来。没有台词的镜头，嘴一律闭着。
fn visualise_speech(text: &str, has_dialogue: bool) -> String {
    // 「画外的说话者」是视线方向，不是说话动作
    const OFFSCREEN: &str = "画外的说话者";
    const TOKEN: &str = "\u{0}";
    let mut text = text.replace(OFFSCREEN, TOKEN);
    for end in ["说完", "讲完", "问完", "回答完", "话音刚落", "话音落下", "对白结束"] {
        for tail in ["后短暂停顿", "后停顿", "短暂停顿", "停顿", "暂停", "后", ""] {
            text = text.replace(&format!("{end}{tail}"), &format!("{LIPS_STOP}，"));
        }
    }

    let mut out = String::with_capacity(text.len());
    let mut clause = String::new();
    for c in text.chars() {
        if "，。；！？\n".contains(c) {
            out.push_str(&visualise_clause(&clause));
            out.push(c);
            clause.clear();
        } else {
            clause.push(c);
        }
    }
    out.push_str(&visualise_clause(&clause));

    if !has_dialogue {
        out = out.replace(LIPS_MOVING, LIPS_CLOSED);
    }
    let collapse = [
        (format!("{LIPS_MOVING}，{LIPS_MOVING}"), LIPS_MOVING.to_string()),
        (format!("{LIPS_CLOSED}，{LIPS_CLOSED}"), LIPS_CLOSED.to_string()),
        (format!("{LIPS_STOP}，{LIPS_MOVING}"), LIPS_STOP.to_string()),
        (format!("{LIPS_STOP}，{LIPS_CLOSED}"), LIPS_STOP.to_string()),
        ("，，".into(), "，".into()),
        ("，。".into(), "。".into()),
        ("。。".into(), "。".into()),
        ("\n，".into(), "\n".into()),
    ];
    for (from, to) in &collapse {
        while out.contains(from.as_str()) {
            out = out.replace(from.as_str(), to);
        }
    }
    out.replace(TOKEN, OFFSCREEN).trim().trim_start_matches('，').trim_end_matches('，').to_string()
}

/// 一个分句：`语气…` 换成神情；含说话动词的从动词起换成嘴部动作，前面的主语/神情保留；带否定（没开口、只等他说完）的嘴闭着。
fn visualise_clause(clause: &str) -> String {
    if let Some(i) = clause.find("语气").or_else(|| clause.find("语速")) {
        let mood = &clause[i..];
        let face = if ["轻松", "温和", "平静", "笑", "柔"].iter().any(|w| mood.contains(w)) {
            "神情放松"
        } else {
            "眉心与目光的紧张感增强"
        };
        return join_prefix(&clause[..i], face);
    }
    let Some(i) = SPEECH_VERBS.iter().filter_map(|v| speech_verb_at(clause, v)).min() else {
        return clause.to_string();
    };
    let prefix = &clause[..i];
    if ["没", "不", "未", "只等", "等着"].iter().any(|n| prefix.contains(n)) {
        return LIPS_CLOSED.to_string();
    }
    join_prefix(prefix, LIPS_MOVING)
}

/// 动词在分句里的字节位置；`问题`、`小说`、`回应声`（是声音不是说话）这类跳过。
fn speech_verb_at(clause: &str, verb: &str) -> Option<usize> {
    clause.match_indices(verb).map(|(i, _)| i).find(|&i| {
        let after = &clause[i..];
        let upto = &clause[..i + verb.len()];
        !after[verb.len()..].starts_with('声')
            && !["问题", "讲台", "讲究", "说明书", "说话声"].iter().any(|w| after.starts_with(w))
            && !["小说", "传说", "听说", "据说", "疑问", "访问", "学问"].iter().any(|w| upto.ends_with(w))
    })
}

/// 去掉动词前的「高声」「地」这类修饰，短主语直接接上（众人唇部自然开合），长的用逗号隔开。
fn join_prefix(prefix: &str, visual: &str) -> String {
    let mut p = prefix.trim();
    while let Some(rest) = ["地", "高声", "低声", "轻声", "大声", "厉声", "齐声", "沉声", "冷声", "柔声", "随即", "然后", "并"]
        .iter()
        .find_map(|s| p.strip_suffix(s))
    {
        p = rest.trim();
    }
    match p.chars().count() {
        0 => visual.to_string(),
        1..=4 => format!("{p}{visual}"),
        _ => format!("{p}，{visual}"),
    }
}

/// 删掉台词后剩下的空壳：`【对白｜王总】`、`王总：` 这类。
fn is_dialogue_residue(line: &str, spoken: &[(&Dialogue, String)]) -> bool {
    let line = line.trim_end_matches(['。', '，']);
    if line.is_empty() || spoken.iter().any(|(d, _)| d.character.trim() == line) {
        return true;
    }
    if line.starts_with('【') && line.ends_with('】') {
        return true;
    }
    (line.ends_with('：') || line.ends_with(':')) && line.chars().count() <= 12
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
    fn video_prompt_renders_dialogues_in_h3_grammar_once() {
        let d = |c: &str, t: &str, x: &str| Dialogue { character: c.into(), speech_type: t.into(), text: x.into() };
        let p = video_prompt(
            "王总拍桌",
            &[
                d("王总", "dialogue", "迟到了！"),
                d("林小满", "offscreen_dialogue", "“对不起”"),
                d("林小满", "monologue", "完了"),
                d("旁白", "narration", "这是她入职第一天"),
                d("王总", "dialogue", "  "),
                d("王总", "dialogue", "滚出去"),
            ],
        );
        let lines: Vec<&str> = p.lines().collect();
        assert_eq!(lines[0], "王总拍桌");
        assert_eq!(lines[1], "王总 (S1) says: <d>[Chinese] 迟到了！</d>.");
        assert_eq!(lines[2], "林小满 (S2) says in a clearly identified off-screen voice: <d>[Chinese] 对不起</d>.");
        assert_eq!(
            lines[3],
            "林小满 (S2) delivers an internal monologue: <d>[Chinese] 完了</d> while their lips remain completely closed."
        );
        assert!(lines[4].starts_with("Audio-only narration track (S3) says: <d>[Chinese] 这是她入职第一天</d>."));
        assert_eq!(lines[5], "王总 (S1) says: <d>[Chinese] 滚出去</d>.");
        assert!(lines[6].contains("no additional speech") && lines[6].ends_with(NO_ON_SCREEN_TEXT), "{}", lines[6]);
        assert_eq!(lines.len(), 7);
        // 不能出现会被念出来的中文说明
        assert!(!p.contains("开口说") && !p.contains("台词按顺序"));
    }

    #[test]
    fn video_prompt_moves_inline_quotes_out_of_the_action() {
        let d = |c: &str, x: &str| Dialogue { character: c.into(), speech_type: "dialogue".into(), text: x.into() };
        // 正文里原样写着的台词删掉，只在 <d> 里出现一次；删剩的「【对白｜X】」「X：」空壳一起去掉
        let p = video_prompt(
            "李小虎抬手，高声下令：“出发！”话音刚落众人呐喊。\n【对白｜魏景龙】虎子，兑现了。\n刘大龙：“明白！”",
            &[d("李小虎", "出发！"), d("魏景龙", "虎子，兑现了。"), d("刘大龙", "明白！")],
        );
        let lines: Vec<&str> = p.lines().collect();
        // 冒号跟着台词一起删，不留「高声下令：」这种会把后文变成台词的壳；「下令」「话音刚落」「呐喊」换成嘴部动作
        assert_eq!(lines[0], "李小虎抬手，唇部自然开合。唇部停止开合并闭合，众人唇部自然开合。");
        assert!(!lines[0].contains('：'));
        assert_eq!(lines[1], "李小虎 (S1) says: <d>[Chinese] 出发！</d>.");
        assert_eq!(lines[2], "魏景龙 (S2) says: <d>[Chinese] 虎子，兑现了。</d>.");
        assert_eq!(lines[3], "刘大龙 (S3) says: <d>[Chinese] 明白！</d>.");
        assert_eq!(p.matches("出发！").count(), 1);
        assert_eq!(lines.len(), 5);

        // 一对引号里装了两句台词（老仓库「大憨劝阵」原文）：逐句删完不能剩「：“。”」
        let p = video_prompt(
            "随后他侧身靠近，语气认真：“虎哥，前面交给我们就行。你在后面压阵。”\n\
             李小虎应道：“等你们有兄弟的时候，我就退到后头。”说完，他仍留在原处。",
            &[d("大憨", "虎哥，前面交给我们就行。"), d("大憨", "你在后面压阵。"), d("李小虎", "等你们有兄弟的时候，"), d("李小虎", "我就退到后头。")],
        );
        let lines: Vec<&str> = p.lines().collect();
        assert_eq!(lines[0], "随后他侧身靠近，眉心与目光的紧张感增强。");
        assert_eq!(lines[1], "李小虎唇部自然开合。唇部停止开合并闭合，他仍留在原处。");
        assert!(!lines[0].contains('“') && !lines[1].contains('“'), "{p}");
        assert_eq!(lines[2], "大憨 (S1) says: <d>[Chinese] 虎哥，前面交给我们就行。</d>.");
        assert_eq!(lines.len(), 7);

        // 老仓库 3 镜 v2 里被念出来的原文（台词已删）：说话描写全换成看得见的动作，声音描写和视线方向不动
        let p = video_prompt(
            "大憨走到李小虎身侧，没急着开口，只等他把话交代完。随后他侧身靠近，语气认真：“虎哥。”\n\
             李小虎嘴角带着笑意，语气轻松地应道：“好。”说完，他仍留在原处。\n\
             魏景龙眼眶发红地开口回应。回应声压过街面，他望向画外的说话者，没有问题。",
            &[d("大憨", "虎哥。"), d("李小虎", "好。")],
        );
        let lines: Vec<&str> = p.lines().collect();
        assert_eq!(lines[0], "大憨走到李小虎身侧，唇部保持闭合。随后他侧身靠近，眉心与目光的紧张感增强。");
        assert_eq!(lines[1], "李小虎嘴角带着笑意，神情放松。唇部停止开合并闭合，他仍留在原处。");
        assert_eq!(lines[2], "魏景龙眼眶发红，唇部自然开合。回应声压过街面，他望向画外的说话者，没有问题。");
        for bad in ["开口", "交代", "语气", "应道", "说完"] {
            assert!(!lines[..3].concat().contains(bad), "{bad}: {p}");
        }

        // 没台词的镜头嘴闭着
        let silent = video_prompt("她低声说了句什么，转身离开。", &[]);
        assert!(silent.starts_with("她唇部保持闭合，转身离开。\n"), "{silent}");

        // 没台词：正文 + 「不要人声」约束 + 不要字幕
        let silent = video_prompt(" 推门 ", &[]);
        assert_eq!(silent, format!("推门\n{SOUNDSCAPE_SILENT} {NO_ON_SCREEN_TEXT}"));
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
