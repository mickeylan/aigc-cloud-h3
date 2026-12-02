//! H3 视频提示词：移植旧仓库 `HandleRegenerateSceneVideoPrompt` 链的已支持分支。
//!
//! 提交视频前跑一次（调模型在服务层），顺序同旧仓库：
//! 1. 站位分析（[`blocking`]，旧仓库 `scene_blocking.go`）：谁站哪、朝向、视线、遮挡，结果喂给编写器。
//! 2. 文本模型按旧仓库「H3 视觉编写器」提示词（`prompts/h3/`），把中文分镜正文编译成英文镜头稿：
//!    `[Shot 1] …` / `[Shot 2] At 00:03.500, …`，角色写中文真名，台词处只写占位符 `[[D1]]`。
//! 3. [`draft_issues`] 校验；不过就带着问题清单让模型改（[`repair_prompt`]），旧仓库最多 2 次。
//! 4. 台词落位（[`place_markers`]）：占位符齐全就确定性换成
//!    `<Subject 1> (S1) says: <d>[Chinese] …</d>.`；不齐或全挤在镜尾，交给台词规划器
//!    （[`placement_request`] / [`apply_plan`]，旧仓库 `h3_dialogue_generation_repair.go`）。台词字节只来自结构化对白。
//! 5. [`six_sections`] 确定性组装六段式。
//! 6. 导演简报（[`brief`]，旧仓库 `h3_director_brief.go`）：改写 summary、追加站位类 retention；失败保持原样。
//!
//! 起因：直接把中文剧本正文交给视频模型，它会把正文当台词念出来；旧仓库从不这样做。
//!
//! 场景类型：恢复正文动作词 + 有效对白分类及三类编写器指令，初稿和修复使用同类指令。
//! 动作镜：追加旧专用技能原文（V8），采用专用修复模板和剧情节点锚点；锚点检查遗漏、重复、顺序和末镜，
//! 不等价于验证攻击者/受击者语义。保留原技能仙术文字以便逐字追溯，不新增仙术功能/专用校验。
//! 修复稿的切镜数不得少于修复前（[`shot_reduction`]）。
//! 尚未移植：显式 SceneMode、导演 Shot 输入、单人演武/仙术专用校验及其时间线平衡分支、
//! 中文母稿与翻译确认（旧仓库要人工审核）、上一镜站位继承。不能视为旧链完整迁移。

pub mod blocking;
pub mod brief;

use std::collections::BTreeMap;

use std::sync::LazyLock;

use regex::Regex;
use schema::models::{ReferenceRole, StoryboardTarget};

use crate::prompt::{is_keyframe, PreparedReference};
use crate::script::Dialogue;

const SYSTEM: &str = include_str!("../prompts/h3/visual-writer-system.md");
const USER: &str = include_str!("../prompts/h3/visual-writer-user.md");
const SPLIT: &str = include_str!("../prompts/h3/visual-writer-split.md");
const REPAIR: &str = include_str!("../prompts/h3/visual-writer-repair.md");
const PLACEMENT: &str = include_str!("../prompts/h3/dialogue-placement-system.md");

/// 片长不到这个秒数不建议拆镜（旧仓库 `minSuggestedCutSceneSeconds`）。
const MIN_SPLIT_SECS: i64 = 9;
/// 比较切点时容忍的毫秒取整误差（旧仓库 `h3ContractTimestampTolerance`）。
const TIME_TOLERANCE: f64 = 0.08;

static SHOT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[Shot\s+([0-9]+)(\s*\|[^\]]*)?\](?:\s+At\s+([0-9]{2}):([0-9]{2})\.([0-9]{3}),)?").unwrap()
});
static MARKER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\[\[D([0-9]+)\]\]\.?").unwrap());
static BARE_TIME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[.!?]\s+)At\s+[0-9]{2}:[0-9]{2}\.[0-9]{2,3},").unwrap());
/// 旧仓库 `h3VisualDraftResiduePattern`，外加六段式的段名（编写器只该输出 detailed_description 正文）。
static RESIDUE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)MM:SS\.mmm|\b(?:dialogue|voice)\s+continues?\s+off-screen\b|\bshot\s+(?:dissolves?|fades?|wipes?)\b|\b(?:she|he|they)\s+says\s+(?:hand|gaze|eyes|body)\b|\b(?:subject_definitions|retention_analysis|detailed_description|overall_soundscape|non_diegetic_music)\s*:",
    )
    .unwrap()
});
/// 旧仓库 `h3InvisiblePsychologyPattern`。
static PSYCHOLOGY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:feels?|felt|becomes?)\s+(?:reassured|relieved|confident|worried|hopeful)|\b(?:inner|internal)\s+(?:thought|feeling|emotion)|\brenewed confidence\b").unwrap()
});
static HAN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{Han}+").unwrap());
static SUBJECT_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<Subject ([0-9]+)>").unwrap());
/// 「眼眶发红」直译成 red eyes，视频会画成发红发光的眼睛（实测魏景龙两次都这样；旧仓库同样的稿，没管）。我们自己的规则。
static RED_EYES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:red|reddened|reddening|bloodshot|crimson|glowing)[\s-]+(?:eyes?|eye[\s-]?rims?|rims)\b|\beyes?\s+(?:(?:are|is|turn|turning|look|looking|become|becoming|grow|growing|redden|reddening)\s+)?(?:visibly\s+|slightly\s+)?(?:red|reddened|bloodshot)\b|\bred-rimmed\b").unwrap()
});
/// 剧本里表示强忍泪水的写法。
const TEARFUL: [&str; 6] = ["眼眶发红", "眼眶泛红", "红了眼", "眼圈发红", "眼圈红", "眼睛通红"];
const TEARFUL_HINT: &str = "「眼眶发红」一类写法是强忍泪水的可见表情：写成 eyes glistening with held-back tears（可加下颌绷紧、喝结滚动），不得写 red / reddened / bloodshot / glowing eyes，视频会把眼睛画成发红发光";

/// 英文稿里是否把眼睛写成了红色。
pub fn mentions_red_eyes(text: &str) -> bool {
    RED_EYES.is_match(text)
}

/// 旧仓库 `h3BareShotPattern`。
static BARE_SHOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[Shot\s+([0-9]+)(?:\s*\|[^\]]*)?\]").unwrap());

/// 写一镜 H3 提示词需要的全部事实。
#[derive(Clone, Debug)]
pub struct H3Scene<'a> {
    pub title: &'a str,
    /// 分镜中文正文（剧本 `content`，台词可能原样写在里面）。
    pub content: &'a str,
    pub location: &'a str,
    pub duration_secs: i64,
    /// 全片画风（剧本 visual_bible，可空）。
    pub style: &'a str,
    pub dialogues: &'a [Dialogue],
    /// 按 `<Picture N>` 编号排好的参考图（`number_references` 的结果）。
    pub references: &'a [PreparedReference],
    /// 出镜或说话、但没有参考图的角色名。
    pub unreferenced: &'a [String],
    /// 出镜（可见）的角色名，给站位分析用。
    pub visible: &'a [String],
    /// 站位分析结果（[`blocking::parse`] 的 JSON），没有就空。
    pub blocking: &'a str,
}

/// 一句有效台词。
#[derive(Clone, Debug, PartialEq, Eq)]
struct Line {
    speaker: String,
    kind: &'static str,
    text: String,
}

impl H3Scene<'_> {
    /// 有名字的角色参考图：`(角色名, Picture 序号)`。旧仓库 Subject 序号即 Picture 序号；
    /// 角色图总是排在最前，所以和 `prompt::number_references` 的 Subject 序号一致。
    fn subjects(&self) -> Vec<(&str, usize)> {
        self.references
            .iter()
            .filter(|r| r.role == ReferenceRole::Subject)
            .filter_map(|r| r.name.as_deref().map(|n| (n, r.picture_index)))
            .collect()
    }

    /// 场景参考图：`(名字, Picture 序号)`。编写器按提示词逐字写名字，组装时换成环境引用。
    fn scenes(&self) -> Vec<(&str, usize)> {
        self.references
            .iter()
            .filter(|r| r.role == ReferenceRole::Scene && r.storyboard_target.is_none() && !r.label.trim().is_empty() && !is_keyframe(&r.label))
            .map(|r| (r.label.trim(), r.picture_index))
            .collect()
    }

    fn lines(&self) -> Vec<Line> {
        valid_dialogues(self.dialogues)
    }

    pub fn duration(&self) -> f64 {
        self.duration_secs as f64
    }

    /// 剧情正文；地点写在第一行（实测正文只顺带提一句「街面」时，整段拍成了白底棚拍）。
    fn facts(&self) -> String {
        let content = self.content.trim();
        match self.location.trim() {
            "" => content.to_string(),
            loc => format!("场景地点：{loc}。\n{content}"),
        }
    }

    /// 要求的 Shot 数；0 表示由编写器决定。
    pub fn expected_shots(&self) -> usize {
        suggested_shots(self.content, self.duration_secs)
    }
}

/// 文戏默认模板；保留给静态模板检查使用。
pub fn system_prompt() -> &'static str {
    SYSTEM.trim_end()
}

/// 旧仓库 h3ActionCuePattern / classifyH3SceneMode 的正文分类分支。
/// 当前没有导演 Shot 和显式 SceneMode 字段，因此不假装恢复了这两类输入。
static ACTION_CUES: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"攻击|格挡|闪避|挥剑|挥刀|拔剑|拔刀|刺向|劈向|斩|咬向|咬去|扑咬|蛇口大张|射出|飞射|拳|踢|撞击|追逐|冲锋|交锋|搏斗|战斗|爆炸|开火|射击|扑向|抓住|挣脱|摔倒|击退|击中|防守|反击|施法|法术|结印|阵法|剑气|刀气|掌印|雷法|火球|冰锥|符箓|法宝|黑网|大网|网绳|对轰|能量碰撞|冲击波|护盾|结界"
).unwrap());

/// 原文是否属于动作镜（旧仓库 `classifyH3SceneMode` 的正文动作词分支）。
/// 初稿、修复、校验都问这一个函数，避免三处各判一次而分叉。
pub fn is_action_scene(content: &str) -> bool {
    ACTION_CUES.is_match(content)
}

/// 原文来自旧仓库 h3SceneModeInstruction，不增写动作或限制切镜。
pub fn system_prompt_for_scene(s: &H3Scene<'_>) -> String {
    let instruction = if is_action_scene(s.content) {
        if s.lines().is_empty() {
            "本镜为武戏或仙术对轰：每个Shot只保留一个可验证结果，写清主体起点、实时速度、运动方向、攻防对象、武器或法术归属及结束姿态；接触/落空/被挡与受力位移只写原文已写出的结果。仙术必须写清能量来源、飞行方向与落到目标上的空间结果；仅当原文写明对撞或抵抗时才写碰撞点与冲击。动作按正常实时速度呈现，no slow motion, no bullet time, no lingering pause。保持空间轴线；运镜由你按动作可读性设计，每个Shot一个主要摄影机任务。"
        } else {
            "本镜为文武混合：结构化对白与反应逐字保留；动作仍按实时速度呈现，写清方向以及原文已写出的接触和结果，文戏写清说话人、接收者、站位与必要反应。不得让对白说明动作，不得让动作吞掉原文对白；no slow motion, no bullet time, no lingering pause。"
        }
    } else {
        return system_prompt().to_string();
    };
    let (base, _) = system_prompt().rsplit_once("场景类型规则：").expect("模板缺少场景类型规则");
    // 旧 SkillService 将 baseSystem 与技能系统文本拼接。只迁移提示词，不引入技能框架。
    format!("{base}场景类型规则：{instruction}\n\n{}", include_str!("../prompts/h3/action-writer-system.md"))
}

/// 编写器的用户提示词（旧仓库同名模板，没有导演镜头 / 站位继承这几块）。
pub fn user_prompt(s: &H3Scene) -> String {
    let split = match s.expected_shots() {
        n if n > 1 => SPLIT.trim_end().replace("{{shots}}", &n.to_string()),
        _ => String::new(),
    };
    let facts = s.facts();
    let tearful = if TEARFUL.iter().any(|w| s.content.contains(w)) {
        format!("\n\n【可见表情改写】\n{TEARFUL_HINT}")
    } else {
        String::new()
    };
    USER.trim_end()
        .replace("{{duration}}", &format!("{:.1}", s.duration()))
        .replace("{{split_task}}", &split)
        .replace("{{dialogues}}", &dialogue_context(&s.lines()))
        .replace("{{bindings}}", &bindings(s))
        .replace("{{ledger}}", &event_ledger(&facts))
        .replace("{{content}}", &facts)
        + &tearful
        + &blocking::context(s.blocking)
        + &plot_ledger(s)
}

/// 校验没过时让模型改稿的用户提示词（旧仓库同一套系统提示词 + 这份）。
pub fn repair_prompt(s: &H3Scene, draft: &str, issues: &[String]) -> String {
    let shot_rule = match s.expected_shots() {
        n if n > 0 => format!(
            "Produce exactly {n} Shot paragraphs in original event order; omit, merge, reorder, retime, or invent nothing."
        ),
        _ => "Keep the draft's Shot structure in original event order; omit, reorder, or invent nothing.".to_string(),
    };
    // 旧仓库只把时间线问题记成备注；这里是硬校验，所以把格式写明
    let shot_rule = format!(
        "{shot_rule} [Shot 1] never carries a timestamp: write `[Shot 1] ` followed directly by the opening action. Every later Shot is `[Shot N] At MM:SS.mmm, ` with times strictly increasing and below {:.1} seconds.",
        s.duration()
    );
    // 占位符修丢了由台词规划器补（旧仓库同）
    let extra_rule = if s.lines().is_empty() {
        " There is no structured Dialogue: all visible characters keep their lips closed; remove every mouth-opening, preparing-to-speak, shouting, calling, or speaking cue."
    } else {
        ""
    };
    if is_action_scene(s.content) {
        // 旧 combatActionRepairRequestWithIssues；保留现有硬结构/对白占位符约束。
        return include_str!("../prompts/h3/action-writer-repair.md")
            .replace("{{duration}}", &format!("{:.1}", s.duration()))
            .replace("{{structure}}", &format!("\nOUTPUT STRUCTURE: {shot_rule}{extra_rule}\n"))
            .replace("{{issues}}", &format!("\nEXACT VALIDATION FAILURES TO FIX:\n{}\nPreserve every already-valid concrete action from the failed draft and change only what is necessary to resolve these failures.\n", issues.join("；")))
            .replace("{{facts}}", &s.facts())
            .replace("{{draft}}", draft.trim())
            + &dialogue_context(&s.lines())
            + &bindings(s)
            + &plot_ledger(s);
    }
    REPAIR
        .trim_end()
        .replace("{{shot_rule}}", &shot_rule)
        .replace("{{extra_rule}}", &extra_rule)
        .replace("{{issues}}", &issues.join("；"))
        .replace("{{draft}}", draft.trim())
        .replace("{{facts}}", &s.facts())
}

/// 去掉模型可能包的 Markdown 代码块。
pub fn clean_draft(raw: &str) -> String {
    let t = raw.trim();
    let t = match t.strip_prefix("```") {
        Some(rest) => rest.split_once('\n').map(|(_, body)| body).unwrap_or(""),
        None => t,
    };
    t.trim().trim_end_matches("```").trim().to_string()
}

/// 旧仓库动作规则里写明的禁止项：「动作按正常实时速度呈现，no slow motion, no bullet time,
/// no lingering pause」，也不许长时间蓄力和定格。
static SLOW_MOTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\bslow[\s-]?(?:motion|mo)\b|\bslowmo\b|\bbullet[\s-]?time\b|\bprolonged\s+(?:charging|charge)\b|\blingering\s+pause\b|\bfreez(?:e|es|ed)\s+frame\b",
    )
    .unwrap()
});

/// 原文里出现这些词，才说明防守/反击是原文写出来的。
static DEFENSE_SOURCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"格挡|闪避|反击|防守|招架|架住|挡开|挡住|挡下|回击|还手|避开|躲开").unwrap()
});

/// 英文稿里表示防守/反击的动作词。只列确定指向「挡/躲/还手」的写法。
static DEFENSE_ACTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\bcounter-?attacks?\b|\bblocks?\s+the\s+(?:blow|strike|punch|attack|blade|swing)\b|\bparr(?:y|ies)\b|\bdeflects?\b|\bdodges?\b|\bsidesteps?\b",
    )
    .unwrap()
});

// 旧 h3PictureAsEntityPattern：参考图不能自己成为动作实体。
static PICTURE_AS_ENTITY: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)<Picture\s+\d+>\s+(?:itself\s+)?(?:descend(?:s|ed|ing)?|fall(?:s|ing)?|fl(?:y|ies|ying)|attack(?:s|ed|ing)?|wrap(?:s|ped|ping)?|strike(?:s|struck|striking)|move(?:s|d|ing)?)\b"
).unwrap());

/// 动作镜的确定性禁止项，非动作镜返回空。
/// 剧情锚点另查标记完整性，不假装验证了参与者语义。
pub fn action_issues(draft: &str, s: &H3Scene) -> Vec<String> {
    if !is_action_scene(s.content) {
        return Vec::new();
    }
    let mut issues = Vec::new();
    if PICTURE_AS_ENTITY.is_match(draft) {
        issues.push("参考Picture只能约束外观，不能作为自行移动或攻击的实体".into());
    }
    if let Some(m) = SLOW_MOTION.find(draft) {
        issues.push(format!(
            "动作镜不得写慢镜头、子弹时间或滞留停顿：删掉「{}」，按正常实时速度写",
            m.as_str().trim()
        ));
    }
    if !DEFENSE_SOURCE.is_match(s.content) {
        if let Some(m) = DEFENSE_ACTION.find(draft) {
            issues.push(format!(
                "原文没有防守或反击，不得补出「{}」：只写原文已写出的接触和结果",
                m.as_str().trim()
            ));
        }
    }
    issues
}

/// 编写器英文稿的硬问题。空表示通过。
/// 台词占位符不在这里查：不齐的交给台词规划器（[`place_markers`]）。
pub fn draft_issues(draft: &str, s: &H3Scene) -> Vec<String> {
    let draft = draft.trim();
    if draft.is_empty() {
        return vec!["模型返回了空动作正文".into()];
    }
    let mut issues = Vec::new();
    if is_action_scene(s.content) {
        issues.extend(plot_anchor_issues(draft, plot_nodes(s.content).len()));
    }
    let stripped = strip_plot_anchors(draft);
    let draft = stripped.as_str();

    let mut han_check = draft.to_string();
    for (name, _) in s.subjects().into_iter().chain(s.scenes()) {
        han_check = han_check.replace(name, "");
    }
    // 实测（老仓库 3 镜）：只报「仍含中文：三马路群众」，模型修 2 次仍照写中文名；得告诉它改写成什么
    for name in s.unreferenced {
        if han_check.contains(name.as_str()) {
            issues.push(format!(
                "角色「{name}」没有参考图，不得写其中文名：改用英文可见身份（如 the crowd、the man in the doorway）"
            ));
            han_check = han_check.replace(name.as_str(), "");
        }
    }
    let han: Vec<&str> = HAN.find_iter(&han_check).map(|m| m.as_str()).take(5).collect();
    if !han.is_empty() {
        issues.push(format!("仍含未翻译的中文视觉正文：{}", han.join("、")));
    }
    if draft.contains("<Subject ") {
        issues.push("初稿不得自行猜测Subject编号".into());
    }
    if draft.contains("<d>") || draft.contains("</d>") {
        issues.push("正文不得输出台词或<d>标签".into());
    }
    if RESIDUE.is_match(draft) {
        issues.push("仍含字段标题、模板残留或解释文字".into());
    }
    if PSYCHOLOGY.is_match(draft) {
        issues.push("仍含不可见心理活动，必须改写为可见表情或动作".into());
    }
    if mentions_red_eyes(draft) {
        issues.push(TEARFUL_HINT.into());
    }
    for (name, _) in s.subjects() {
        if !draft.contains(name) {
            issues.push(format!("遗漏角色{name}（必须逐字写中文真名）"));
        }
    }
    issues.extend(action_issues(draft, s));
    issues.extend(shot_issues(draft, s.duration(), s.expected_shots()));
    issues
}

/// Shot 结构：以 `[Shot 1]` 开头、编号从 1 连续、Shot 1 不带时间、之后的切点严格递增且在片长内。
fn shot_issues(draft: &str, duration: f64, expected: usize) -> Vec<String> {
    let mut issues = Vec::new();
    if !draft.starts_with("[Shot 1]") {
        issues.push("正文必须以[Shot 1]开头".into());
    }
    let mut previous = 0.0;
    let mut count = 0;
    for (i, cap) in SHOT.captures_iter(draft).enumerate() {
        count += 1;
        let n: usize = cap[1].parse().unwrap_or(usize::MAX);
        if cap.get(2).is_some() {
            issues.push(format!("Shot {n}的标记只能写成[Shot {n}]，不得带｜说明"));
        }
        if n != i + 1 {
            issues.push(format!("Shot编号必须从1起连续递增：第{}个是Shot {n}", i + 1));
        }
        let at = cap.get(3).map(|_| {
            let num = |k: usize| cap[k].parse::<f64>().unwrap_or(0.0);
            num(3) * 60.0 + num(4) + num(5) / 1000.0
        });
        match (i, at) {
            // 实测：只说「不得带At时间」，模型修 2 次仍写 `[Shot 1] At 00:00.000,`；得说清楚删哪段
            (0, Some(_)) => issues.push("Shot 1不得带At时间：删掉[Shot 1]后面的「At MM:SS.mmm,」，Shot 1直接从0秒开始写画面".into()),
            (0, None) => {}
            (_, None) => issues.push(format!("Shot {n}缺少官方At MM:SS.mmm,切入时间")),
            (_, Some(t)) => {
                if t <= previous + TIME_TOLERANCE {
                    issues.push(format!("Shot {n}的At时间{}没有晚于上一切点", timestamp(t)));
                }
                if t >= duration - TIME_TOLERANCE {
                    issues.push(format!("Shot {n}的At时间{}超出片长{duration:.1}秒", timestamp(t)));
                }
                previous = t;
            }
        }
    }
    if count == 0 {
        issues.push("缺少官方[Shot 1]标记".into());
    }
    if BARE_TIME.is_match(draft) {
        issues.push("时间切点必须使用官方[Shot N] At MM:SS.mmm,标记，不能在正文中写裸At时间".into());
    }
    if expected > 0 && count != expected {
        issues.push(format!("Shot数量为{count}，期望{expected}"));
    }
    issues
}

/// 稿子里有几个 `[Shot N]` 标记。
pub fn shot_count(draft: &str) -> usize {
    BARE_SHOT.captures_iter(draft).count()
}

/// 正常切镜不减：修复稿的 Shot 数少于修复前时报一条问题，返回 `None` 表示没减。
///
/// 旧仓库只要求「不得省略切镜」；这里换成可校验的计数下限，避免修复时把 5 镜合成 1 镜。
pub fn shot_reduction(before: usize, after: &str) -> Option<String> {
    let now = shot_count(after);
    (now < before).then(|| format!("修复后切镜从{before}个减到{now}个：正常切镜不减，保留原Shot拆分"))
}

/// 台词落位第一步的结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Placed {
    /// 台词已确定性插好的正文（角色名已换成 `<Subject N>`）。
    Done(String),
    /// 要台词规划器：去掉占位符的纯画面正文，和必须保留的已知落位（台词下标 → Shot 号）。
    NeedPlan { visual: String, known: BTreeMap<usize, usize> },
}

/// 旧仓库 `applyH3DialogueMarkers` + `composeH3DialogueTimeline` 的入口判断：
/// 占位符恰好 `[[D1]]`…`[[Dn]]` 各一次且没全挤在镜尾，就直接渲染；否则去掉占位符交给规划器。
pub fn place_markers(draft: &str, s: &H3Scene) -> Placed {
    let lines = s.lines();
    let body = bind_names(draft.trim(), s);
    let visual = strip_markers(&body);
    if lines.is_empty() {
        return Placed::Done(visual);
    }
    let found: Vec<usize> = MARKER.captures_iter(&body).map(|c| c[1].parse().unwrap_or(0)).collect();
    if found != (1..=lines.len()).collect::<Vec<_>>() {
        return Placed::NeedPlan { visual, known: BTreeMap::new() };
    }
    // 旧仓库：全部台词都在镜尾扎堆（且不止一句）时重新规划，已知的 Shot 归属保留
    if lines.len() > 1 && only_at_shot_ends(&body) {
        let known = MARKER
            .find_iter(&body)
            .enumerate()
            .filter_map(|(i, m)| shot_at(&body, m.start()).map(|shot| (i, shot)))
            .collect();
        return Placed::NeedPlan { visual, known };
    }
    Placed::Done(render_markers(&body, s))
}

/// 旧仓库台词规划器的系统提示词。
pub fn placement_system_prompt() -> &'static str {
    PLACEMENT.trim_end()
}

/// 旧仓库台词规划器的用户提示词（JSON；字段按字母序，同 Go `json.Marshal(map)`）。
/// `previous_error` 是上一次规划不合格的原因（旧仓库第 2 次尝试带上）。
pub fn placement_request(s: &H3Scene, visual: &str, known: &BTreeMap<usize, usize>, previous_error: Option<&str>) -> String {
    let quotes: Vec<serde_json::Value> = s
        .lines()
        .iter()
        .enumerate()
        .map(|(i, l)| {
            serde_json::json!({"index": i, "order": i + 1, "character": l.speaker, "speech_type": l.kind, "text": l.text})
        })
        .collect();
    let shots: Vec<usize> = BARE_SHOT.captures_iter(visual).map(|c| c[1].parse().unwrap_or(0)).collect();
    let known: BTreeMap<String, usize> = known.iter().map(|(k, v)| (k.to_string(), *v)).collect();
    let payload = serde_json::json!({
        "scene_content": s.content.trim(),
        "accepted_visual_timeline": visual,
        "actual_shot_numbers": shots,
        "quotes": quotes,
        "known_placements_must_preserve": known,
    });
    let mut request = payload.to_string();
    if let Some(e) = previous_error {
        request.push_str("\nPrevious plan invalid: ");
        request.push_str(e);
    }
    request
}

#[derive(Debug, serde::Deserialize)]
struct Plan {
    #[serde(default)]
    placements: Vec<PlanPlacement>,
}

#[derive(Debug, serde::Deserialize)]
struct PlanPlacement {
    index: i64,
    shot: i64,
    #[serde(default)]
    after: String,
}

/// 校验规划器的 JSON 并插入台词（旧仓库 `validateH3DialoguePlan` + `applyH3DialoguePlan`）。
/// 规划只决定位置；插进去的仍是确定性渲染的结构化对白。
pub fn apply_plan(raw: &str, s: &H3Scene, visual: &str, known: &BTreeMap<usize, usize>) -> Result<String, String> {
    let lines = s.lines();
    let plan: Plan = serde_json::from_str(clean_draft(raw).trim()).map_err(|e| format!("invalid JSON plan: {e}"))?;
    if plan.placements.len() != lines.len() {
        return Err(format!("plan must contain exactly {} placements", lines.len()));
    }
    let shots: Vec<i64> = BARE_SHOT.captures_iter(visual).map(|c| c[1].parse().unwrap_or(-1)).collect();
    let mut last = -1;
    for (position, p) in plan.placements.iter().enumerate() {
        if p.index != position as i64 {
            return Err("indices must occur exactly once in source order".into());
        }
        if !shots.contains(&p.shot) {
            return Err(format!("unknown shot {}", p.shot));
        }
        if p.shot < last {
            return Err("placements must be monotonic".into());
        }
        last = p.shot;
        if known.get(&position).is_some_and(|k| *k as i64 != p.shot) {
            return Err("known placement changed".into());
        }
        if !p.after.is_empty() {
            let ok = shot_bounds(visual, p.shot as usize).is_some_and(|(a, b)| visual[a..b].matches(p.after.as_str()).count() == 1);
            if !ok {
                return Err(format!("quote {position} after anchor must occur exactly once in shot {}", p.shot));
            }
        }
    }
    // 先插占位符，复用确定性渲染
    let mut inserts: Vec<(usize, usize)> = Vec::new();
    for (order, p) in plan.placements.iter().enumerate() {
        let Some((start, end)) = shot_bounds(visual, p.shot as usize) else {
            continue; // 校验过的规划走不到这里
        };
        let at = if p.after.is_empty() {
            start + visual[start..end].trim_end().len()
        } else {
            start + visual[start..end].find(p.after.as_str()).unwrap_or(0) + p.after.len()
        };
        inserts.push((at, order));
    }
    inserts.sort();
    let mut marked = String::new();
    let mut last_at = 0;
    for (at, order) in inserts {
        marked.push_str(&visual[last_at..at]);
        marked.push_str(&format!(" [[D{}]]", order + 1));
        last_at = at;
    }
    marked.push_str(&visual[last_at..]);
    if !known.is_empty() && only_at_shot_ends(&marked) {
        return Err("dialogue remains clustered at shot ends; use after anchors at the actual speaking beats before subsequent visual action".into());
    }
    Ok(render_markers(&marked, s))
}

/// 占位符换成台词（旧仓库 `renderH3PlannedDialogue`）。`body` 的名字已换成 `<Subject N>`。
fn render_markers(body: &str, s: &H3Scene) -> String {
    let lines = s.lines();
    let ids = speaker_ids(&lines);
    let subjects = s.subjects();
    MARKER
        .replace_all(body, |cap: &regex::Captures| {
            let k: usize = cap[1].parse().unwrap_or(0);
            match k.checked_sub(1).and_then(|i| lines.get(i).map(|l| (i, l))) {
                Some((i, l)) => format!(" {}", render_line(l, ids[i], &subjects)),
                None => String::new(),
            }
        })
        .trim()
        .to_string()
}

fn strip_markers(body: &str) -> String {
    MARKER.replace_all(body, "").trim().to_string()
}

/// `[Shot n]` 段落的字节范围（含标记本身，到下一个 Shot 标记为止）。
fn shot_bounds(body: &str, shot: usize) -> Option<(usize, usize)> {
    let marks: Vec<(usize, usize)> = BARE_SHOT
        .captures_iter(body)
        .map(|c| (c.get(0).unwrap().start(), c[1].parse().unwrap_or(0)))
        .collect();
    let i = marks.iter().position(|(_, n)| *n == shot)?;
    Some((marks[i].0, marks.get(i + 1).map(|m| m.0).unwrap_or(body.len())))
}

fn shot_at(body: &str, at: usize) -> Option<usize> {
    BARE_SHOT
        .captures_iter(body)
        .take_while(|c| c.get(0).unwrap().start() < at)
        .last()
        .and_then(|c| c[1].parse().ok())
}

/// 旧仓库 `h3DialogueOnlyAtShotEnds`：每句台词后面到本镜结束都只剩别的台词和标点。
fn only_at_shot_ends(marked: &str) -> bool {
    let positions: Vec<usize> = MARKER.find_iter(marked).map(|m| m.end()).collect();
    !positions.is_empty()
        && positions.iter().all(|&end| {
            let Some(shot) = shot_at(marked, end) else {
                return false;
            };
            let Some((_, shot_end)) = shot_bounds(marked, shot) else {
                return false;
            };
            let tail = MARKER.replace_all(&marked[end.min(shot_end)..shot_end], "");
            tail.trim_matches(|c: char| c.is_whitespace() || ".!?。！？；;".contains(c)).is_empty()
        })
}

/// 编写器稿走确定性路径直接组装（占位符齐全时）；要台词规划器时报错。
pub fn assemble(draft: &str, s: &H3Scene) -> Result<String, String> {
    match place_markers(draft, s) {
        Placed::Done(body) => six_sections(&body, s),
        Placed::NeedPlan { .. } => Err("台词占位符不齐或全挤在镜尾，要台词规划器".into()),
    }
}

/// 确定性组装六段式提示词。`body` 是台词已插好、名字已换好的正文。
pub fn six_sections(body: &str, s: &H3Scene) -> Result<String, String> {
    let lines = s.lines();
    let subjects = s.subjects();
    let body = body.trim().to_string();
    let leftover = han_outside_dialogue(&body);
    if !leftover.is_empty() {
        return Err(format!("视频提示词正文仍有中文：{}", leftover.join("、")));
    }
    let body = match english_style(s.style) {
        style if style.is_empty() => body,
        style => format!("The target video uses a {style} style.\n{body}"),
    };

    let definitions: Vec<String> = s.references.iter().map(definition).collect();
    let groups: Vec<usize> = s.references.iter().filter(|r| is_group(r)).map(|r| r.picture_index).collect();
    let retention = retention(&body, &subjects, &groups);
    Ok(format!(
        "subject_definitions:\n{}\n\nsummary:\n[reference generation] Generate a {}-second video from the defined references and shot timeline as one continuous full-frame scene.\n\nretention_analysis:\n{}\n\ndetailed_description:\n{body}\n\noverall_soundscape:\n{}\n\nnon_diegetic_music:\nN/A",
        definitions.join("\n"),
        s.duration_secs,
        retention.join("\n"),
        soundscape(&lines),
    ))
}

/// 角色名换成 `<Subject N>`、场景名换成环境引用（旧仓库 `useSubjectTags` / `bindEnvironmentSubjectsToShots`）。
/// 长名字先换，免得「李小虎」被「小虎」截断。
fn bind_names(body: &str, s: &H3Scene) -> String {
    let mut names: Vec<(&str, String)> = s
        .subjects()
        .into_iter()
        .map(|(n, p)| (n, format!("<Subject {p}>")))
        .chain(s.scenes().into_iter().map(|(n, p)| (n, format!("the environment established by <Picture {p}>"))))
        .collect();
    names.sort_by_key(|(n, _)| std::cmp::Reverse(n.chars().count()));
    // 先换成占位符，避免换好的标记再被别的名字命中
    let mut text = body.to_string();
    for (k, (name, _)) in names.iter().enumerate() {
        text = text.replace(name, &format!("\u{0}{k}\u{0}"));
    }
    for (k, (_, tag)) in names.iter().enumerate() {
        text = text.replace(&format!("\u{0}{k}\u{0}"), tag);
    }
    text
}

/// `<d>…</d>` 以外的中文片段。
fn han_outside_dialogue(text: &str) -> Vec<String> {
    let mut plain = String::new();
    let mut rest = text;
    while let Some(i) = rest.find("<d>") {
        plain.push_str(&rest[..i]);
        match rest[i..].find("</d>") {
            Some(j) => rest = &rest[i + j + 4..],
            None => {
                rest = "";
                break;
            }
        }
    }
    plain.push_str(rest);
    HAN.find_iter(&plain).map(|m| m.as_str().to_string()).take(5).collect()
}

/// 角色图是四视图还是标准像（看 label）。旧仓库：描述必须与实际提交的那张图一致，
/// 把四视图说成标准像（或反过来）会让模型找不存在的视角信息。返回（英文描述，中文绑定名）。
fn character_sheet_kind(label: &str) -> (&'static str, &'static str) {
    if label.contains("群像") {
        ("group reference", "群像")
    } else if label.contains("四视图") {
        ("four-view reference", "四视图")
    } else {
        ("single standard portrait reference", "标准像")
    }
}

/// 旧仓库 `englishH3ReferenceDescription` / `h3VideoSubjects` 里本仓库用得到的几类。
fn definition(r: &PreparedReference) -> String {
    let p = r.picture_index;
    if let Some(target) = r.storyboard_target {
        return match target {
            StoryboardTarget::Start => format!("<Picture {p}> establishes the exact full-frame opening composition and state at 0.00 seconds."),
            StoryboardTarget::End => format!("<Picture {p}> provides an ending-state reference; use it as guidance rather than a mandatory exact final frame."),
            StoryboardTarget::Keyframe => format!("<Picture {p}> provides a composition and action-state reference for the user-selected moment: {}. It does not define the opening state.", r.moment),
        };
    }
    if r.role == ReferenceRole::Scene && is_keyframe(&r.label) {
        return format!("<Picture {p}> provides a generic important-moment full-frame composition and action-state reference; its time is unspecified and it does not define the opening state.");
    }
    match (r.role, r.name.as_deref()) {
        // 我们自己的规则：群体按「一个人」定义时，视频把参考图里那个人复制了一百多份。
        // 实测（彩色群像版）：只写 ignore its plain background 时，s2 中段切成白底棚拍、群众照群像原样排成一排，
        // s1 群众也按群像的人和站位逐个照搬，所以写明它只是衣着样本
        (ReferenceRole::Subject, Some(name)) if is_group(r) => format!(
            "<Subject {p}> is the group named 「{name}」; <Picture {p}> is only a clothing sample sheet of a few representative members on a blank backdrop. \
             Every visible member is a distinct individual with their own face, age, build, hairstyle and everyday clothing, \
             matching the era, social type and clothing palette of <Picture {p}>; never duplicate one person and never dress the group in a uniform. \
             Never show the blank backdrop of <Picture {p}>, never reproduce its single-row lineup or its member order, \
             and never copy its members one by one; members always appear inside the scene environment, arranged as each shot describes."
        ),
        // 实测（老仓库 3 镜 v3）：只挂一张白底标准像的镜头，整段拍成了白底棚拍
        (ReferenceRole::Subject, Some(name)) => format!(
            "<Subject {p}> is the character named 「{name}」 shown in the {} from <Picture {p}>. \
             <Picture {p}> defines only identity and wardrobe; ignore its plain background and framing.",
            character_sheet_kind(&r.label).0
        ),
        (ReferenceRole::Subject, None) => {
            format!("<Subject {p}> is the character shown in the identity reference from <Picture {p}>.")
        }
        (ReferenceRole::Scene, _) => format!(
            "<Picture {p}> establishes the full-frame environment and spatial layout throughout the video: the referenced environment named 「{}」.",
            r.label.trim()
        ),
        _ => format!("<Picture {p}> provides full-frame reference information: reference asset {p} ({}).", r.label.trim()),
    }
}

/// 群体角色的参考图（label 是群像）。
fn is_group(r: &PreparedReference) -> bool {
    r.role == ReferenceRole::Subject && r.label.contains("群像")
}

/// 只列正文里真的出现过的角色，以及出现在哪几个 Shot（旧仓库 `h3VisibleRetention`）。
/// 群体只保留整体气质，不写 fully_preserved：那会把每个成员都拉成参考图里那几个人。
fn retention(body: &str, subjects: &[(&str, usize)], groups: &[usize]) -> Vec<String> {
    let mut seen: Vec<(usize, Vec<usize>)> = subjects.iter().map(|(_, p)| (*p, Vec::new())).collect();
    let marks: Vec<(usize, usize)> = SHOT
        .captures_iter(body)
        .map(|c| (c.get(0).unwrap().start(), c[1].parse().unwrap_or(0)))
        .collect();
    for tag in SUBJECT_TAG.captures_iter(body) {
        let at = tag.get(0).unwrap().start();
        let Some(&(_, shot)) = marks.iter().rev().find(|(start, _)| *start <= at) else {
            continue;
        };
        let n: usize = tag[1].parse().unwrap_or(0);
        if let Some((_, shots)) = seen.iter_mut().find(|(p, _)| *p == n) {
            if !shots.contains(&shot) {
                shots.push(shot);
            }
        }
    }
    seen.into_iter()
        .filter(|(_, shots)| !shots.is_empty())
        .map(|(p, shots)| {
            let labels: Vec<String> = shots.iter().map(|s| format!("[Shot {s}]")).collect();
            if groups.contains(&p) {
                format!(
                    "<Subject {p}> (appears in {}): group_look_preserved - era, social type and everyday clothing palette only; each member keeps a different face and outfit.",
                    labels.join(", ")
                )
            } else {
                format!("<Subject {p}> (appears in {}): fully_preserved - identity and visible appearance.", labels.join(", "))
            }
        })
        .collect()
}

/// 旧仓库 `validSceneDialogues`：说话人、发声方式归一，空台词和无说话人的对白丢掉。
fn valid_dialogues(dialogues: &[Dialogue]) -> Vec<Line> {
    dialogues
        .iter()
        .filter_map(|d| {
            let text = d.text.trim().trim_matches(|c| matches!(c, '“' | '”' | '"' | '「' | '」')).trim();
            let name = d.character.trim();
            let t = d.speech_type.trim().to_lowercase();
            let kind = if is_narrator(name) || t == "narration" {
                "narration"
            } else if t == "monologue" || (name.contains("独白") && (t.is_empty() || t == "dialogue")) {
                "monologue"
            } else if t == "offscreen_dialogue" {
                "offscreen_dialogue"
            } else {
                "dialogue"
            };
            let speaker = if kind == "narration" { "旁白" } else { name };
            (!text.is_empty() && !speaker.is_empty()).then(|| Line {
                speaker: speaker.to_string(),
                kind,
                text: text.to_string(),
            })
        })
        .collect()
}

/// 旁白类说话人：不是角色，不需要参考图。
pub fn is_narrator(name: &str) -> bool {
    matches!(name.to_lowercase().as_str(), "旁白" | "画外音" | "voiceover" | "narrator")
}

/// 同一说话人同一个 `(Sn)`，旁白共用一个（旧仓库 `dialogueSpeakerIDs`）。
fn speaker_ids(lines: &[Line]) -> Vec<usize> {
    let mut keys: Vec<&str> = Vec::new();
    lines
        .iter()
        .map(|l| {
            let key = if l.kind == "narration" { "\u{0}narrator" } else { l.speaker.as_str() };
            match keys.iter().position(|k| *k == key) {
                Some(i) => i + 1,
                None => {
                    keys.push(key);
                    keys.len()
                }
            }
        })
        .collect()
}

/// 旧仓库 `renderH3PlannedDialogue`（独白走 `renderStructuredDialogue` 的闭口写法）。
fn render_line(l: &Line, id: usize, subjects: &[(&str, usize)]) -> String {
    let speaker = if l.kind == "narration" {
        format!("Audio-only narration track (S{id})")
    } else {
        match subjects.iter().find(|(n, _)| *n == l.speaker) {
            Some((_, p)) => format!("<Subject {p}> (S{id})"),
            // 旧仓库这里写中文名；本仓库没有参考图的角色（如群众）只能指回编写器写的那句说话节拍
            None => format!("The speaker in this beat (S{id})"),
        }
    };
    let text = &l.text;
    match l.kind {
        "narration" => format!("{speaker} narrates: <d>[Chinese] {text}</d>."),
        "monologue" => format!(
            "{speaker} delivers an internal monologue: <d>[Chinese] {text}</d> while their lips remain completely closed."
        ),
        "offscreen_dialogue" => format!("{speaker} says in a clearly identified off-screen voice: <d>[Chinese] {text}</d>."),
        _ => format!("{speaker} says: <d>[Chinese] {text}</d>."),
    }
}

/// 旧仓库 `h3SoundscapeContractForDialogues`。
fn soundscape(lines: &[Line]) -> String {
    const BASE: &str = "Only natural location ambience and physically motivated diegetic action sounds are present.";
    if lines.is_empty() {
        return format!("{BASE} No dialogue, human voice, narration, singing, humming, musical tones, or rhythmic score are present.");
    }
    if lines.iter().all(|l| l.kind == "narration") {
        return format!("{BASE} Structured speech consists only of audio-only narration track (S1) and appears only in the shot timeline; visible characters remain silent, with no additional speech, singing, humming, musical tones, or rhythmic score.");
    }
    let mut out = format!("{BASE} Structured speech appears only in the shot timeline; no additional speech, voices, narration, singing, humming, musical tones, or rhythmic score are present.");
    if lines.iter().any(|l| l.kind == "monologue") {
        out.push_str(" Inner-monologue lines are audio-only inner voice, not sound spoken in the location; during each such line its character keeps their lips completely closed with no lip-sync. On-screen dialogue in other intervals remains normally spoken.");
    }
    out
}

/// 画风转英文（旧仓库 `h3EnglishStyle`）；还剩中文就退回 `cinematic`。
///
/// 旧仓库项目画风是「真人写实」这样的短词；本仓库是剧本 visual_bible 一整段，只取第一句。
/// 旧仓库退回 `cinematic visual style`，套进 `uses a … style.` 会成 `style style`，这里只留 `cinematic`。
pub fn english_style(style: &str) -> String {
    let head = style.trim().split(['，', ',', '。', '；', ';', '\n']).next().unwrap_or("").trim();
    let mut head = head.trim_end_matches("风格").trim_end_matches("画风").trim().to_string();
    if head.is_empty() {
        return String::new();
    }
    for (from, to) in [
        ("真人写实", "live-action realistic"),
        ("真人", "live-action"),
        ("写实", "realistic"),
        ("古风仙侠", "live-action xianxia"),
        ("仙侠", "xianxia"),
        ("修仙", "xianxia cultivation"),
        ("国风", "Chinese-inspired"),
        ("电影感", "cinematic"),
        ("二维动画", "2D animation"),
        ("2D动画", "2D animation"),
        ("三维动画", "3D animation"),
        ("3D国漫", "Chinese 3D animation"),
        ("水彩", "watercolor"),
        ("黏土", "claymation"),
        ("复古胶片", "vintage film"),
    ] {
        head = head.replace(from, to);
    }
    if HAN.is_match(&head) {
        return "cinematic".into();
    }
    head.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 旧仓库 `dialogueContext`。
fn dialogue_context(lines: &[Line]) -> String {
    if lines.is_empty() {
        return "无结构化对白；禁止生成说话、旁白或人声".into();
    }
    lines
        .iter()
        .enumerate()
        .map(|(i, l)| format!("D{} [speech_type={}] {}：{}", i + 1, l.kind, l.speaker, l.text))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 【实际参考绑定】：有图的写 `<Picture N>`；没图的角色交代用英文写（旧仓库每个出镜角色都有图，没遇到过）。
fn bindings(s: &H3Scene) -> String {
    let mut lines: Vec<String> = s
        .references
        .iter()
        .map(|r| {
            let p = r.picture_index;
            if let Some(target) = r.storyboard_target {
                return format!("- <Picture {p}>：用户指定{}参考；{}", target.label(), r.moment);
            }
            match (r.role, r.name.as_deref()) {
                (ReferenceRole::Subject, Some(name)) if is_group(r) => format!(
                    "- <Picture {p}>：群体「{name}」群像（只代表这群人的年代与衣着基调；场景剧情里的队伍、人群、众人都指它，写到时逐字写「{name}」；正文写成长相、衣着各不相同的多名成员，不得写成同一个人或统一服装）"
                ),
                (ReferenceRole::Subject, Some(name)) => {
                    format!("- <Picture {p}>：角色「{name}」{}", character_sheet_kind(&r.label).1)
                }
                (ReferenceRole::Subject, None) => format!("- <Picture {p}>：角色参考图（{}）", r.label.trim()),
                // 旧仓库 `sceneVideoReferenceFiles` 的原句
                (ReferenceRole::Scene, _) if is_keyframe(&r.label) => {
                    format!("- <Picture {p}>：当前分镜画面关键帧（通用重要时刻的构图与动作状态参考，不是开始画面）")
                }
                (ReferenceRole::Scene, _) => format!("- <Picture {p}>：场景「{}」参考图", r.label.trim()),
                _ => format!("- <Picture {p}>：画风参考（{}）", r.label.trim()),
            }
        })
        .collect();
    for name in s.unreferenced {
        lines.push(format!(
            "- 角色「{name}」：没有参考图；正文不写其中文名、不写Subject编号，用简洁英文写其可见身份（如 the crowd、an off-screen voice）"
        ));
    }
    if lines.is_empty() {
        return "（无参考图）".into();
    }
    lines.join("\n")
}

/// 旧仓库 `formatH3SourceEventLedger`：按句末标点切成 EVENT，中文引号里的标点不切。
fn source_events(source: &str) -> Vec<String> {
    let mut entries: Vec<String> = Vec::new();
    let mut clause = String::new();
    let mut depth = 0usize;
    for c in source.chars() {
        match c {
            '“' => depth += 1,
            '”' => depth = depth.saturating_sub(1),
            _ => {}
        }
        clause.push(c);
        if depth == 0 && matches!(c, '。' | '！' | '？' | '；' | '\n' | '\r') {
            let t = clause.trim();
            if !t.is_empty() {
                entries.push(t.to_string());
            }
            clause.clear();
        }
    }
    if !clause.trim().is_empty() {
        entries.push(clause.trim().to_string());
    }
    entries
}

fn event_ledger(source: &str) -> String {
    let entries = source_events(source);
    if entries.is_empty() {
        return "（当前正文为空）".into();
    }
    entries.iter().enumerate().map(|(i, e)| format!("EVENT {}: {e}", i + 1)).collect::<Vec<_>>().join("\n")
}

// 旧 h3_plot_anchor.go：锚点是完整性/顺序标记，不验证句子实际语义。
static PLOT_ANCHOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*[〔\[【]P([0-9]{1,3})[〕\]】]").unwrap());
static QUOTED_DIALOGUE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[“\"][^”\"]*[”\"]"#).unwrap());
static NODE_TEXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{Han}A-Za-z]").unwrap());

fn plot_nodes(source: &str) -> Vec<String> {
    source_events(source).iter().filter_map(|e| {
        let visual = QUOTED_DIALOGUE.replace_all(e, "");
        let visual = SHOT.replace_all(&visual, "");
        let visual = visual.trim();
        NODE_TEXT.is_match(visual).then(|| visual.to_string())
    }).collect()
}

fn plot_ledger(s: &H3Scene<'_>) -> String {
    if !is_action_scene(s.content) { return String::new(); }
    let nodes = plot_nodes(s.content);
    if nodes.is_empty() { return String::new(); }
    let mut out = "\n\n〔剧情节点账本〕在完成每个节点的那句话末尾紧跟一次〔P01〕形式的锚点；每个锚点恰好一次、按编号顺序，最后一个节点落在最后一个Shot里。锚点由系统删除。".to_string();
    for (i, node) in nodes.iter().enumerate() {
        out.push_str(&format!("\nP{:02} {node}", i + 1));
    }
    // 对白编号/口型仍用已迁移的结构化 Dialogue 上下文，绝不把剧情引号当新增对白。
    out
}

pub fn strip_plot_anchors(text: &str) -> String {
    PLOT_ANCHOR.replace_all(text, "").trim().to_string()
}

fn plot_anchor_issues(text: &str, node_count: usize) -> Vec<String> {
    let matches: Vec<_> = PLOT_ANCHOR.captures_iter(text).collect();
    // 旧 actionTrustIssues 的兼容分支：完全没输出锚点时不假装确定剧情漏失。
    if node_count == 0 || matches.is_empty() { return Vec::new(); }
    let mut issues = Vec::new();
    let mut counts = vec![0usize; node_count + 1];
    let mut previous = 0;
    let mut ordered = true;
    let mut last_position = None;
    for m in matches {
        let n = m[1].parse::<usize>().unwrap();
        if n == 0 || n > node_count {
            issues.push(format!("出现账本外的剧情锚点P{n:02}"));
            continue;
        }
        counts[n] += 1;
        if counts[n] > 1 { continue; }
        if n < previous { ordered = false; }
        previous = n;
        if n == node_count { last_position = Some(m.get(0).unwrap().start()); }
    }
    let labels = |repeated: bool| (1..=node_count)
        .filter(|&n| if repeated { counts[n] > 1 } else { counts[n] == 0 })
        .map(|n| format!("P{n:02}")).collect::<Vec<_>>().join("、");
    let missing = labels(false);
    let repeated = labels(true);
    if !missing.is_empty() { issues.push(format!("缺少剧情锚点{missing}：对应剧情节点未完成或未标注")); }
    if !repeated.is_empty() { issues.push(format!("剧情锚点{repeated}重复：每个节点只能完成一次")); }
    if !ordered { issues.push("剧情锚点顺序错乱：剧情节点必须按原文顺序完成".into()); }
    if let (Some(position), Some(shot)) = (last_position, SHOT.find_iter(text).last()) {
        if position < shot.start() { issues.push("最后一个剧情节点没有落在最后一个Shot".into()); }
    }
    issues
}

/// 旧仓库 `suggestedUnstructuredH3ShotCount` 的文戏部分：≥9 秒且命中两组以上可见阶段词时拆 2 镜。
fn suggested_shots(content: &str, duration: i64) -> usize {
    if duration < MIN_SPLIT_SECS || content.contains("[Shot ") {
        return 0;
    }
    let groups: [&[&str]; 3] = [
        &["穿上", "披上", "换上", "穿入", "系紧", "扣紧", "整理衣襟", "披风"],
        &["走向", "推开房门", "推开门", "打开房门", "跨过门槛", "踏入长廊"],
        &["灵气", "威压", "气息", "宫灯", "灯焰", "震得", "摇曳"],
    ];
    if groups.iter().filter(|g| g.iter().any(|t| content.contains(t))).count() >= 2 {
        2
    } else {
        0
    }
}

fn timestamp(t: f64) -> String {
    let ms = (t * 1000.0).round() as u64;
    format!("{:02}:{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn portrait(p: usize, name: &str) -> PreparedReference {
        PreparedReference {
            picture_index: p,
            role: ReferenceRole::Subject,
            label: format!("{name} 标准像"),
            data_uri: "data:image/png;base64,A".into(),
            name: Some(name.into()),
            storyboard_target: None,
            moment: String::new(),
        }
    }

    fn line(c: &str, t: &str, x: &str) -> Dialogue {
        Dialogue { character: c.into(), speech_type: t.into(), text: x.into() }
    }

    /// 老仓库 scene 200「夺桥出征」。
    const CONTENT: &str = "镜头推近站在队伍最前方的李小虎。他带着战前笑意扫视整支队伍，随即豪气抬手，目光越过镜头投向所有人，高声下令：“干翻金虎，夺回大铁桥！出发！”话音刚落，一百多名三马路群众整齐挥臂，齐声呐喊：“虎哥！虎哥！”";

    fn scene<'a>(refs: &'a [PreparedReference], dialogues: &'a [Dialogue], unreferenced: &'a [String]) -> H3Scene<'a> {
        H3Scene {
            title: "场景2：夺桥出征",
            content: CONTENT,
            location: "三马路街面",
            duration_secs: 8,
            style: "真人写实风格，90年代中国城市江湖题材",
            dialogues,
            references: refs,
            unreferenced,
            visible: &[],
            blocking: "",
        }
    }

    const GOOD: &str = "[Shot 1] A frontal medium-long shot shows 李小虎 at the front of the formation on the street as the camera pushes in; he scans the crowd with a confident smile.\n\
        [Shot 2] At 00:01.400, a frontal close-up frames 李小虎 above the chest. He raises his right arm with an open palm and shouts past the camera. [[D1]] He keeps the arm raised.\n\
        [Shot 3] At 00:04.200, a frontal wide view looks along the street as more than one hundred people raise their arms and shout toward him. [[D2]]";

    #[test]
    fn 旧规则禁止图片自行攻击而非正常参考引用() {
        let mut s = scene(&[], &[], &[]);
        s.content = "三毛挥刀。";
        assert!(action_issues("<Picture 1> attacks him.", &s).join("；").contains("不能作为自行移动"));
        assert!(action_issues("He strikes in the environment from <Picture 4>.", &s).is_empty());
    }

    #[test]
    fn 旧动作技能与专用修复保留主体和连续过程() {
        let ds = [line("三毛", "dialogue", "还有谁！")];
        let refs = [portrait(1, "三毛"), portrait(2, "魏景龙"), portrait(3, "歪嘴")];
        let mut s = scene(&refs, &ds, &[]);
        s.content = "三毛挥刀，魏景龙按住歪嘴。歪嘴不再挣脱。三毛扛走歪嘴。";
        let system = system_prompt_for_scene(&s);
        assert!(system.contains("动作与反馈必须属于正确主体"));
        assert!(system.contains("跨Shot只换机位，不重启动作"));
        assert!(system.contains("最后约1.5秒"));
        assert!(!system.contains("{final_settle}"));
        let user = user_prompt(&s);
        assert!(user.contains("P01 三毛挥刀，魏景龙按住歪嘴。"));
        assert!(user.contains("P03 三毛扛走歪嘴。"));
        let repair = repair_prompt(&s, "[Shot 1] Invalid.", &["缺少剧情锚点P02".into()]);
        assert!(repair.starts_with("Rewrite this combat or spell-clash draft"));
        assert!(repair.contains("weapon/spell ownership"));
        assert!(repair.contains("缺少剧情锚点P02"));
        assert!(repair.contains("〔剧情节点账本〕"));
        assert!(repair.contains("还有谁！"));
        assert!(!repair.contains("{{"));
    }

    #[test]
    fn 旧剧情锚点检查缺失重复顺序和末镜并剥离() {
        assert_eq!(plot_nodes("三毛挥刀，大喊：“还有谁！”歪嘴瘫软。三毛扛人。"),
            vec!["三毛挥刀，大喊：歪嘴瘫软。", "三毛扛人。"]);
        let good = "[Shot 1] Sanmao strikes.〔P01〕\n[Shot 2] At 00:03.000, Wei releases. [P02] Sanmao carries him.【P03】";
        assert!(plot_anchor_issues(good, 3).is_empty());
        assert!(!strip_plot_anchors(good).contains("P0"));
        assert!(plot_anchor_issues("[Shot 1] No markers.", 3).is_empty());
        let issues = plot_anchor_issues("[Shot 1] B.〔P02〕 A.〔P01〕 A.〔P01〕 C.〔P04〕\n[Shot 2] At 00:03.000, End.", 3).join("；");
        for signal in ["缺少剧情锚点P03", "P01重复", "顺序错乱", "账本外"] {
            assert!(issues.contains(signal), "{issues}");
        }
        assert!(plot_anchor_issues("[Shot 1] End.〔P01〕 [Shot 2] At 00:03.000, Again.", 1).join("；").contains("最后一个Shot"));
        // 进入普通中文残留检查前先剥离标记，不误报中文角色名/锚点。
        let mut s = scene(&[], &[], &[]);
        s.content = "挥刀。扛人。";
        assert!(draft_issues("[Shot 1] He strikes.〔P01〕\n[Shot 2] At 00:03.000, He carries.〔P02〕", &s).is_empty());
    }

    #[test]
    fn 场景类型沿用旧分类_动作不再固定文戏() {
        let no_dialogues = [];
        let dialogues = [line("三毛", "dialogue", "还有谁！")];
        let mut s = scene(&[], &no_dialogues, &[]);
        assert_eq!(system_prompt_for_scene(&s), system_prompt());
        // 223 原文中的「挣脱」命中旧仓库动作词，不另造分类规则。
        s.content = "三毛松开歪嘴的衣领，抡起砍刀连续砸下，魏景龙死死按住歪嘴，不让他挣脱。";
        let action = system_prompt_for_scene(&s);
        assert!(action.contains("本镜为武戏或仙术对轰"));
        assert!(action.contains("攻防对象、武器或法术归属及结束姿态"));
        assert!(!action.contains("本镜为文戏："));
        s.dialogues = &dialogues;
        let mixed = system_prompt_for_scene(&s);
        assert!(mixed.contains("本镜为文武混合"));
        assert!(mixed.contains("写清方向以及原文已写出的接触和结果"));
        assert!(!mixed.contains("本镜为文戏："));
        assert!(mixed.contains("切镜不越轴"));
        // 对白自身提到打斗，不把没有动作的画面误分为武戏。
        s.content = "三毛站着说话。";
        assert_eq!(system_prompt_for_scene(&s), system_prompt());
        assert!(!is_action_scene(s.content));
    }

    /// 场景 223「三毛失控」首句：持械砸下 + 按住 + 挣脱。
    const S223: &str = "三毛松开歪嘴的衣领，抡起砍刀连续砸下，魏景龙死死按住歪嘴，不让他挣脱。";

    fn action_scene<'a>(refs: &'a [PreparedReference]) -> H3Scene<'a> {
        H3Scene { content: S223, ..scene(refs, &[], &[]) }
    }

    #[test]
    fn 动作镜拦慢镜头与自编防守() {
        let refs = [portrait(1, "三毛"), portrait(2, "魏景龙"), portrait(3, "歪嘴")];
        let s = action_scene(&refs);
        assert!(is_action_scene(s.content));

        let ok = "[Shot 1] 三毛 releases 歪嘴's collar and brings the machete down repeatedly while 魏景龙 presses 歪嘴 down.";
        assert_eq!(draft_issues(ok, &s), Vec::<String>::new());

        let slow = "[Shot 1] 三毛 brings the machete down in slow motion while 魏景龙 presses 歪嘴 down.";
        let issues = draft_issues(slow, &s);
        assert!(issues.iter().any(|i| i.contains("不得写慢镜头、子弹时间或滞留停顿")), "{issues:?}");

        let invented = "[Shot 1] 三毛 raises the machete and 歪嘴 blocks the blow while 魏景龙 presses 歪嘴 down.";
        let issues = draft_issues(invented, &s);
        assert!(issues.iter().any(|i| i.contains("原文没有防守或反击，不得补出")), "{issues:?}");

        // 原文写明防守/反击时才放行，不误报。
        let fought = H3Scene { content: "三毛挥刀砍下，歪嘴格挡。", ..scene(&refs, &[], &[]) };
        assert!(draft_issues(invented, &fought).iter().all(|i| !i.contains("不得补出")));

        // 文戏不查动作项。
        let talk = H3Scene { content: "三毛站着说话。", ..scene(&refs, &[], &[]) };
        assert!(action_issues(slow, &talk).is_empty());
    }

    #[test]
    fn 修复不减少切镜() {
        let five = "[Shot 1] A man raises a machete.\n[Shot 2] At 00:02.000, He brings it down.\n\
            [Shot 3] At 00:04.000, Another man presses the third down.\n[Shot 4] At 00:06.000, He stops moving.\n\
            [Shot 5] At 00:08.000, The first man lifts him onto his shoulder.";
        assert_eq!(shot_count(five), 5);
        assert!(shot_reduction(5, five).is_none());
        assert!(shot_reduction(5, "[Shot 1] A man raises a machete, brings it down, presses the third down, then lifts him.").is_some());
        assert!(shot_reduction(5, &format!("{five}\n[Shot 6] At 00:09.000, He runs into the crowd.")).is_none());

        // 修复沿用同一套系统指令，且提示里本来就有「不得省略切镜」，没有新增文本。
        let refs = [portrait(1, "三毛")];
        let s = action_scene(&refs);
        assert!(system_prompt_for_scene(&s).contains("no slow motion, no bullet time, no lingering pause"));
        let r = repair_prompt(&s, "x", &["甲".into()]);
        assert!(r.contains("Keep the draft's Shot structure in original event order; omit, reorder, or invent nothing."), "{r}");
    }

    /// 场景 223 实际提交稿的 detailed_description 正文（`.local/demo_run/223-20261130-134530/prompt_sent.txt`）。
    /// 只作固件，不联网、不生成视频。
    const BODY_223: &str = "[Shot 1] A chest-height medium-wide view of the environment established by <Picture 4> establishes <Subject 1> at screen left, <Subject 3> at center, and <Subject 2> leaning over him at screen right. <Subject 1> releases <Subject 3>’s collar, raises the machete overhead, and brings it down repeatedly. <Subject 2> presses <Subject 3> down with both hands, keeping his torso from rising as the camera holds steady and ambient light flashes along the descending blade.\n\n\
        [Shot 2] At 00:02.200, a waist-level medium close-up from the established side centers <Subject 3> between the two standing men. His rapid twists weaken until his body goes limp and his eyes close. <Subject 2> maintains his hold until the movement stops, then removes both hands. A gentle push-in follows their separation under steady ambient light.\n\n\
        [Shot 3] At 00:03.800, an eye-level medium shot keeps <Subject 2> and the limp <Subject 3> at screen right while <Subject 1> stands at screen left with the machete in hand. <Subject 1> turns toward the open street and shouts, his mouth opening clearly as he looks down the road. <Subject 1> (S1) says: <d>[Chinese] 还有谁！</d>.\n\n\
        [Shot 4] At 00:04.600, the camera widens as <Subject 1> bends beside <Subject 3>, hooks an arm beneath the limp body, and pulls him upward before settling him across his shoulder. <Subject 2> remains at screen right with empty hands. <Subject 1> keeps the machete clenched in his other hand, then pivots toward screen right as the dispersing crowd comes into view farther down the environment established by <Picture 4>.\n\n\
        [Shot 5] At 00:06.200, a medium tracking shot from the established side follows <Subject 1> accelerating from screen left toward screen right with <Subject 3> draped across his shoulder and the machete still gripped in one hand. People stream away through the environment established by <Picture 4> and cross the foreground. <Subject 1> raises his head and shouts along the street in right-facing three-quarter profile, his mouth opening clearly. <Subject 1> (S1) says: <d>[Chinese] 我是三毛！将士们，随我追击叛军！</d>.\n\
        The camera continues tracking at his pace until <Subject 1> runs deeper into the scattered crowd, with <Subject 3> still across his shoulder and the machete visible in his hand.";

    #[test]
    fn 场景223记录稿切镜不被削减() {
        let refs = [portrait(1, "三毛"), portrait(2, "魏景龙"), portrait(3, "歪嘴")];
        let s = action_scene(&refs);
        assert_eq!(shot_count(BODY_223), 5, "记录稿是 5 镜");
        assert!(shot_reduction(5, BODY_223).is_none());
        // 新加的动作校验不能对这条真实提交稿误报。
        assert_eq!(action_issues(BODY_223, &s), Vec::<String>::new());
        // 切点按原序出现且都在 10 秒片长内。
        let mut last = 0;
        for cut in ["At 00:02.200,", "At 00:03.800,", "At 00:04.600,", "At 00:06.200,"] {
            let at = BODY_223.find(cut).unwrap_or_else(|| panic!("缺少切点 {cut}"));
            assert!(at > last, "{cut} 未按原序出现");
            last = at;
        }
    }

    #[test]
    fn 系统提示词是旧仓库原文() {
        let s = system_prompt();
        assert!(s.starts_with("你是 MiniMax H3 Ref2VA 视频导演兼镜头编译者"));
        assert!(s.contains("按每秒9个汉字估算"));
        assert!(s.contains("标准像只负责人物身份与服装") && !s.contains("四视图"));
        assert!(s.contains("本镜为文戏"));
        assert!(!s.contains("%s"));
    }

    #[test]
    fn 用户提示词带剧情_事件清单_对白编号与参考绑定() {
        let refs = [portrait(1, "李小虎")];
        let ds = [line("李小虎", "dialogue", "“干翻金虎，夺回大铁桥！出发！”"), line("三马路群众", "", "虎哥！虎哥！")];
        let un = ["三马路群众".to_string()];
        let u = user_prompt(&scene(&refs, &ds, &un));
        assert!(u.starts_with("目标时长：8.0秒。完整编译用户当前正文"), "{u}");
        assert!(u.contains("【场景剧情（视觉与时间线最高权威）】\n场景地点：三马路街面。\n镜头推近"));
        // 引号里的「！」不切事件
        assert!(u.contains("EVENT 2: 镜头推近站在队伍最前方的李小虎。\nEVENT 3: 他带着战前笑意"), "{u}");
        assert!(u.contains("高声下令：“干翻金虎，夺回大铁桥！出发！”话音刚落"));
        assert!(u.contains("D1 [speech_type=dialogue] 李小虎：干翻金虎，夺回大铁桥！出发！\nD2 [speech_type=dialogue] 三马路群众：虎哥！虎哥！"));
        assert!(u.contains("- <Picture 1>：角色「李小虎」标准像\n- 角色「三马路群众」：没有参考图"));
        assert!(!u.contains("{{"), "{u}");
        assert!(!u.contains("无结构化Shot"), "8 秒不拆镜");

        let silent = user_prompt(&scene(&refs, &[], &[]));
        assert!(silent.contains("无结构化对白；禁止生成说话、旁白或人声"));
    }

    #[test]
    fn 多阶段长镜要求拆两镜() {
        let s = H3Scene {
            content: "她披上披风，推开房门走向长廊。",
            duration_secs: 10,
            ..scene(&[], &[], &[])
        };
        assert_eq!(s.expected_shots(), 2);
        assert!(user_prompt(&s).contains("必须生成恰好2个内部Shot"));
        assert!(draft_issues("[Shot 1] She fastens the cloak and walks out.", &s).iter().any(|i| i == "Shot数量为1，期望2"));
        assert!(repair_prompt(&s, "x", &[]).contains("Produce exactly 2 Shot paragraphs"));
    }

    #[test]
    fn 合格英文稿通过校验() {
        let refs = [portrait(1, "李小虎")];
        let ds = [line("李小虎", "dialogue", "干翻金虎，夺回大铁桥！出发！"), line("三马路群众", "dialogue", "虎哥！虎哥！")];
        assert_eq!(draft_issues(GOOD, &scene(&refs, &ds, &[])), Vec::<String>::new());
    }

    #[test]
    fn 不合格英文稿逐条报出() {
        let refs = [portrait(1, "李小虎")];
        let ds = [line("李小虎", "dialogue", "出发！"), line("三马路群众", "dialogue", "虎哥！")];
        let s = scene(&refs, &ds, &[]);
        let has = |draft: &str, want: &str| {
            let issues = draft_issues(draft, &s);
            assert!(issues.iter().any(|i| i.contains(want)), "缺「{want}」：{issues:?}");
        };
        has("[Shot 1] 李小虎高声下令。 [[D1]] [[D2]]", "仍含未翻译的中文视觉正文：高声下令");
        has("[Shot 1] At 00:00.500, 李小虎 shouts. [[D1]] [[D2]]", "Shot 1不得带At时间：删掉[Shot 1]后面的");
        has("[Shot 1] 李小虎 waits.\n[Shot 2] 李小虎 shouts. [[D1]] [[D2]]", "Shot 2缺少官方At");
        has("[Shot 1] 李小虎 waits.\n[Shot 2] At 00:03.000, 李小虎 shouts. [[D1]]\n[Shot 3] At 00:02.000, The crowd shouts. [[D2]]", "Shot 3的At时间00:02.000没有晚于上一切点");
        has("[Shot 1] 李小虎 waits.\n[Shot 2] At 00:08.000, 李小虎 shouts. [[D1]] [[D2]]", "超出片长8.0秒");
        has("[Shot 1] 李小虎 waits.\n[Shot 3] At 00:02.000, 李小虎 shouts. [[D1]] [[D2]]", "第2个是Shot 3");
        has("[Shot 1] <Subject 1> shouts. 李小虎 [[D1]] [[D2]]", "初稿不得自行猜测Subject编号");
        has("[Shot 1] 李小虎 says: <d>出发！</d> [[D1]] [[D2]]", "不得输出台词");
        has("[Shot 1] He shouts. [[D1]] [[D2]]", "遗漏角色李小虎");
        has("detailed_description:\n[Shot 1] 李小虎 shouts. [[D1]] [[D2]]", "正文必须以[Shot 1]开头");
        has("[Shot 1] 李小虎 feels confident and shouts. [[D1]] [[D2]]", "不可见心理活动");
        let un = ["三马路群众".to_string()];
        let issues = draft_issues("[Shot 1] 李小虎 shouts. [[D1]] 三马路群众 cheer. [[D2]]", &scene(&refs, &ds, &un));
        assert_eq!(
            issues,
            vec!["角色「三马路群众」没有参考图，不得写其中文名：改用英文可见身份（如 the crowd、the man in the doorway）".to_string()]
        );
        // 占位符不齐不算编写器稿的问题：交给台词规划器（旧仓库同）
        assert_eq!(draft_issues("[Shot 1] 李小虎 shouts. [[D2]] The crowd answers. [[D1]]", &s), Vec::<String>::new());
    }

    #[test]
    fn 修复提示词带问题清单_权威事实和占位符要求() {
        let refs = [portrait(1, "李小虎")];
        let ds = [line("李小虎", "dialogue", "出发！")];
        let r = repair_prompt(&scene(&refs, &ds, &[]), " [Shot 1] 李小虎下令。 ", &["甲".into(), "乙".into()]);
        assert!(r.starts_with("Rewrite the draft into concise official English H3 shot prose"));
        assert!(r.contains("Keep the draft's Shot structure in original event order"));
        assert!(r.contains("[Shot 1] never carries a timestamp") && r.contains("below 8.0 seconds"), "{r}");
        assert!(!r.contains("[[D") && !r.contains("结构化对白"), "占位符由台词规划器补：{r}");
        assert!(r.contains("EXACT FAILURES TO FIX:\n甲；乙\n\nAUTHORITATIVE SCENE FACTS:\n场景地点：三马路街面。\n镜头推近"));
        assert!(r.ends_with("INCOMPLETE DRAFT TO REPAIR:\n[Shot 1] 李小虎下令。"));
        let silent = repair_prompt(&scene(&refs, &[], &[]), "x", &[]);
        assert!(silent.contains("all visible characters keep their lips closed"));
    }

    #[test]
    fn 组装六段式_台词确定性插入() {
        let refs = [portrait(1, "李小虎")];
        let ds = [line("李小虎", "dialogue", "干翻金虎，夺回大铁桥！出发！"), line("三马路群众", "dialogue", "虎哥！虎哥！")];
        let p = assemble(GOOD, &scene(&refs, &ds, &[])).unwrap();
        let sections: Vec<&str> = p.split("\n\n").collect();
        assert_eq!(
            sections[0],
            "subject_definitions:\n<Subject 1> is the character named 「李小虎」 shown in the single standard portrait reference from <Picture 1>. <Picture 1> defines only identity and wardrobe; ignore its plain background and framing."
        );
        assert_eq!(sections[1], "summary:\n[reference generation] Generate a 8-second video from the defined references and shot timeline as one continuous full-frame scene.");
        assert_eq!(sections[2], "retention_analysis:\n<Subject 1> (appears in [Shot 1], [Shot 2]): fully_preserved - identity and visible appearance.");
        let body = sections[3].strip_prefix("detailed_description:\n").unwrap();
        assert!(body.starts_with("The target video uses a live-action realistic style.\n[Shot 1] A frontal medium-long shot shows <Subject 1> at the front"), "{body}");
        assert!(body.contains("shouts past the camera. <Subject 1> (S1) says: <d>[Chinese] 干翻金虎，夺回大铁桥！出发！</d>. He keeps the arm raised."), "{body}");
        assert!(body.ends_with("shout toward him. The speaker in this beat (S2) says: <d>[Chinese] 虎哥！虎哥！</d>."), "{body}");
        assert!(!body.contains("李小虎") && !body.contains("[[D"));
        assert!(sections[4].starts_with("overall_soundscape:\nOnly natural location ambience") && sections[4].contains("Structured speech appears only in the shot timeline; no additional speech"));
        assert_eq!(sections[5], "non_diegetic_music:\nN/A");
        assert_eq!(sections.len(), 6);
        for h in ["subject_definitions:", "summary:", "retention_analysis:", "detailed_description:", "overall_soundscape:", "non_diegetic_music:"] {
            assert_eq!(p.matches(h).count(), 1, "{h}");
        }
    }

    #[test]
    fn 四视图按四视图描述() {
        let mut sheet = portrait(2, "三马路群众");
        sheet.label = "三马路群众 四视图".into();
        let refs = [portrait(1, "李小虎"), sheet];
        let ds = [line("李小虎", "dialogue", "出发！"), line("三马路群众", "dialogue", "虎哥！")];
        let s = scene(&refs, &ds, &[]);
        assert!(user_prompt(&s).contains("- <Picture 1>：角色「李小虎」标准像\n- <Picture 2>：角色「三马路群众」四视图"));
        let p = assemble("[Shot 1] 李小虎 shouts. [[D1]] 三马路群众 answer. [[D2]]", &s).unwrap();
        assert!(p.contains("<Subject 2> is the character named 「三马路群众」 shown in the four-view reference from <Picture 2>."), "{p}");
        assert!(p.contains("<Subject 2> (S2) says: <d>[Chinese] 虎哥！</d>."), "{p}");
    }

    #[test]
    fn 群像按群体定义_不完整保留() {
        let mut group = portrait(2, "三马路群众");
        group.label = "三马路群众 群像".into();
        let refs = [portrait(1, "李小虎"), group];
        let ds = [line("李小虎", "dialogue", "出发！"), line("三马路群众", "dialogue", "虎哥！")];
        let s = scene(&refs, &ds, &[]);
        assert!(user_prompt(&s).contains("- <Picture 2>：群体「三马路群众」群像（只代表这群人的年代与衣着基调"));
        let p = assemble("[Shot 1] 李小虎 shouts. [[D1]] 三马路群众 answer. [[D2]]", &s).unwrap();
        assert!(p.contains("<Subject 2> is the group named 「三马路群众」; <Picture 2> is only a clothing sample sheet"), "{p}");
        assert!(p.contains("Never show the blank backdrop of <Picture 2>, never reproduce its single-row lineup"), "{p}");
        assert!(p.contains("never duplicate one person and never dress the group in a uniform"), "{p}");
        assert!(p.contains("<Subject 1> (appears in [Shot 1]): fully_preserved"), "{p}");
        assert!(p.contains("<Subject 2> (appears in [Shot 1]): group_look_preserved - era, social type"), "{p}");
    }

    #[test]
    fn 眼眶发红不写成红眼() {
        for bad in ["His eyes are visibly red.", "fixes his reddened eyes on him", "red-rimmed eyes", "eyes turning red", "bloodshot eyes"] {
            assert!(mentions_red_eyes(bad), "{bad}");
        }
        for ok in ["eyes glistening with held-back tears", "a red jacket", "red neon over his eyes' reflection", "the red sign"] {
            assert!(!mentions_red_eyes(ok), "{ok}");
        }
        let refs = [portrait(1, "李小虎")];
        let s = H3Scene { content: "魏景龙眼眶发红地开口回应。", ..scene(&refs, &[], &[]) };
        assert!(user_prompt(&s).contains("【可见表情改写】\n「眼眶发红」一类写法是强忍泪水的可见表情"));
        assert!(!user_prompt(&scene(&refs, &[], &[])).contains("可见表情改写"));
        let issues = draft_issues("[Shot 1] 李小虎 stares, his eyes visibly red.", &s);
        assert!(issues.iter().any(|i| i.contains("held-back tears")), "{issues:?}");
    }

    #[test]
    fn 旁白_独白_画外音与无台词的写法() {
        let refs = [portrait(1, "林小满")];
        let ds = [
            line("林小满", "monologue", "完了"),
            line("旁白", "", "这是她入职第一天"),
            line("林小满", "offscreen_dialogue", "对不起"),
            line("", "dialogue", "无主台词丢掉"),
        ];
        // 全挤在镜尾要交给台词规划器（旧仓库 `h3DialogueOnlyAtShotEnds`）
        assert!(assemble("[Shot 1] 林小满 freezes at the door. [[D1]] [[D2]] [[D3]]", &scene(&refs, &ds, &[])).is_err());
        let p = assemble("[Shot 1] 林小满 freezes at the door. [[D1]] [[D2]] [[D3]] She steps back.", &H3Scene { style: "", ..scene(&refs, &ds, &[]) }).unwrap();
        assert!(p.contains("<Subject 1> (S1) delivers an internal monologue: <d>[Chinese] 完了</d> while their lips remain completely closed."));
        assert!(p.contains("Audio-only narration track (S2) narrates: <d>[Chinese] 这是她入职第一天</d>."));
        assert!(p.contains("<Subject 1> (S1) says in a clearly identified off-screen voice: <d>[Chinese] 对不起</d>."));
        assert!(p.contains("detailed_description:\n[Shot 1]"), "画风为空不写画风句");
        assert!(p.contains("Inner-monologue lines are audio-only inner voice"));

        let silent = assemble("[Shot 1] 林小满 stands still.", &scene(&refs, &[], &[])).unwrap();
        assert!(silent.contains("No dialogue, human voice, narration"));
        assert!(!silent.contains("<d>"));
    }

    #[test]
    fn 站位接在编写器用户提示词末尾() {
        let refs = [portrait(1, "李小虎")];
        let s = H3Scene { blocking: "{\"summary\":\"群众在他身后\"}", ..scene(&refs, &[], &[]) };
        assert!(user_prompt(&s).ends_with(&blocking::context(s.blocking)));
        assert!(user_prompt(&s).contains("【用户已保存的人物站位"));
    }

    #[test]
    fn 场景图与关键帧用旧仓库原句() {
        let scene_ref = |p: usize, label: &str| PreparedReference {
            picture_index: p,
            role: ReferenceRole::Scene,
            label: label.into(),
            data_uri: "data:image/png;base64,A".into(),
            name: None,
            storyboard_target: None,
            moment: String::new(),
        };
        let refs = [portrait(1, "李小虎"), scene_ref(2, "三马路街面"), scene_ref(3, "分镜画面关键帧")];
        let s = scene(&refs, &[], &[]);
        let u = user_prompt(&s);
        assert!(u.contains("- <Picture 2>：场景「三马路街面」参考图\n- <Picture 3>：当前分镜画面关键帧（通用重要时刻的构图与动作状态参考，不是开始画面）"), "{u}");
        let p = assemble("[Shot 1] 李小虎 stands.", &s).unwrap();
        assert!(p.contains("<Picture 3> provides a generic important-moment full-frame composition and action-state reference; its time is unspecified and it does not define the opening state."), "{p}");
        assert!(!p.contains("分镜画面关键帧"), "{p}");
    }

    #[test]
    fn 占位符不齐或全在镜尾时要规划器() {
        let refs = [portrait(1, "李小虎")];
        let ds = [line("李小虎", "dialogue", "出发！"), line("三马路群众", "dialogue", "虎哥！")];
        let s = scene(&refs, &ds, &[]);
        assert!(matches!(place_markers(GOOD, &s), Placed::Done(_)), "台词在镜中间：确定性插入");
        match place_markers("[Shot 1] 李小虎 shouts. [[D2]] The crowd answers. [[D1]]", &s) {
            Placed::NeedPlan { visual, known } => {
                assert_eq!(visual, "[Shot 1] <Subject 1> shouts. The crowd answers.");
                assert!(known.is_empty());
            }
            other => panic!("{other:?}"),
        }
        let ends = "[Shot 1] 李小虎 raises his arm. [[D1]]\n[Shot 2] At 00:04.000, The crowd cheers. [[D2]].";
        match place_markers(ends, &s) {
            Placed::NeedPlan { known, .. } => assert_eq!(known, BTreeMap::from([(0, 1), (1, 2)])),
            other => panic!("{other:?}"),
        }
        // 没台词时占位符直接去掉
        assert_eq!(place_markers("[Shot 1] 李小虎 stands. [[D1]]", &scene(&refs, &[], &[])), Placed::Done("[Shot 1] <Subject 1> stands.".into()));
    }

    #[test]
    fn 台词规划器请求与校验() {
        let refs = [portrait(1, "李小虎")];
        let ds = [line("李小虎", "dialogue", "出发！"), line("三马路群众", "dialogue", "虎哥！")];
        let s = scene(&refs, &ds, &[]);
        let visual = "[Shot 1] <Subject 1> raises his arm and shouts. He keeps the arm up.\n[Shot 2] At 00:04.000, The crowd cheers back. They wave.";
        let known = BTreeMap::from([(0, 1)]);
        let req = placement_request(&s, visual, &known, Some("unknown shot 3"));
        let (json, tail) = req.split_once('\n').unwrap();
        let v: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(v["actual_shot_numbers"], serde_json::json!([1, 2]));
        assert_eq!(v["quotes"][1], serde_json::json!({"index":1,"order":2,"character":"三马路群众","speech_type":"dialogue","text":"虎哥！"}));
        assert_eq!(v["known_placements_must_preserve"], serde_json::json!({"0": 1}));
        assert_eq!(tail, "Previous plan invalid: unknown shot 3");
        assert!(placement_system_prompt().starts_with("Place each reviewed quote"));

        let plan = r#"{"placements":[{"index":0,"shot":1,"after":"shouts."},{"index":1,"shot":2,"after":""}]}"#;
        let out = apply_plan(plan, &s, visual, &known).unwrap();
        assert_eq!(out, "[Shot 1] <Subject 1> raises his arm and shouts. <Subject 1> (S1) says: <d>[Chinese] 出发！</d>. He keeps the arm up.\n[Shot 2] At 00:04.000, The crowd cheers back. They wave. The speaker in this beat (S2) says: <d>[Chinese] 虎哥！</d>.");

        let err = |plan: &str| apply_plan(plan, &s, visual, &known).unwrap_err();
        assert!(err("x").contains("invalid JSON plan"));
        assert!(err(r#"{"placements":[{"index":0,"shot":1}]}"#).contains("exactly 2"));
        assert!(err(r#"{"placements":[{"index":1,"shot":1},{"index":0,"shot":2}]}"#).contains("source order"));
        assert!(err(r#"{"placements":[{"index":0,"shot":1},{"index":1,"shot":3}]}"#).contains("unknown shot 3"));
        assert!(err(r#"{"placements":[{"index":0,"shot":2},{"index":1,"shot":2}]}"#).contains("known placement changed"));
        assert!(err(r#"{"placements":[{"index":0,"shot":1,"after":"waves"},{"index":1,"shot":2}]}"#).contains("exactly once in shot 1"));
        assert!(err(r#"{"placements":[{"index":0,"shot":1},{"index":1,"shot":2}]}"#).contains("clustered at shot ends"));
    }

    #[test]
    fn 正文残留中文时组装报错() {
        let refs = [portrait(1, "李小虎")];
        assert!(assemble("[Shot 1] 李小虎 walks past 大憨.", &scene(&refs, &[], &[])).unwrap_err().contains("大憨"));
    }

    #[test]
    fn 画风取第一句再转英文() {
        assert_eq!(english_style("真人写实风格，90年代中国城市江湖题材"), "live-action realistic");
        assert_eq!(english_style("真人写实"), "live-action realistic");
        assert_eq!(english_style("日系赛璐璐"), "cinematic");
        assert_eq!(english_style("  "), "");
    }

    #[test]
    fn 去掉代码块() {
        assert_eq!(clean_draft("```text\n[Shot 1] A.\n```"), "[Shot 1] A.");
        assert_eq!(clean_draft(" [Shot 1] A. "), "[Shot 1] A.");
    }
}
