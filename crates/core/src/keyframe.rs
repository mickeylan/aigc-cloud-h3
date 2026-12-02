//! 分镜关键帧（纯文生图）：照旧仓库无参考图时的 Qwen-Image 静止首帧链移植——
//! `redesignQwenSceneImagePrompt`（hasRefs=false）、`finishQwenScenePrompt`、
//! `validateQwenScenePrompt` 与执行期的 `buildQwenSceneExecutionPrompt`。
//! 栖枢图片模型不接参考图（实测 images/edits 报「references must be empty」），所以只走这一支。

use std::sync::LazyLock;

use regex::Regex;

const SYSTEM: &str = include_str!("../prompts/h3/keyframe-t2i-system.md");

static IMAGE_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<image([1-9][0-9]*)>").unwrap());

/// 旧仓库 `framingRule`：本场有人物时追加。
const FRAMING_RULE: &str = "\n本场有人物：优先中景、中近景或近景，保证主要人物面部清晰并占据足够像素；避免远景、大远景和人物在画面中过小。只有剧情必须交代宏大空间时才可用全景，但人物脸部仍须清晰可辨。";

pub struct KeyframeScene<'a> {
    pub genre: &'a str,
    pub style: &'a str,
    pub location: &'a str,
    /// 道具名，旧仓库是逗号分隔串。
    pub props: &'a [String],
    /// 剧本原文（旧仓库没有导演镜头时用 `sc.Content`）。
    pub content: &'a str,
    pub has_characters: bool,
    pub aspect_ratio: &'a str,
    /// `(类别, 名称, 描述)`，类别是「场景」/「道具」。
    pub assets: &'a [(String, String, String)],
}

pub fn system_prompt() -> &'static str {
    SYSTEM.trim_end()
}

/// 用户指定目标瞬间；旧静止分镜规则保留，时间选择由用户控制而非模型挑选。
pub fn target_prompts(s: &KeyframeScene, target: &str, moment: &str) -> Result<(String, String), String> {
    let rule = match target {
        "start" => "首帧：只画本镜开始时、主要动作尚未展开的起始状态；不得把后续动作结果提前。",
        "end" => "尾帧：只画本镜剧情已经完成时的最终状态；不得继续推进剧情。",
        "keyframe" => "关键帧：只画用户指定的动作瞬间，不得自行换成其他精彩时刻。",
        _ => return Err("画面用途只能是首帧、尾帧或关键帧".into()),
    };
    if target == "keyframe" && moment.trim().is_empty() {
        return Err("请说明关键帧要定格的剧情瞬间".into());
    }
    let system = system_prompt()
        .replace("single static opening-keyframe", "single static user-selected narrative frame")
        .replace("Use only supplied opening-keyframe visual facts.", "Use the supplied plot only to resolve the user-selected instant. The selected instant overrides any suggestion to choose the most informative instant.");
    let user = user_prompt(s)
        .replace("输出一个静止首帧的最终画面描述", "输出用户指定时刻的一张静止画面描述")
        .replace("Opening-keyframe visual facts (the only Shot facts allowed):", "Authoritative plot (context, not an action sequence to draw):");
    Ok((system, format!("{user}\n\n【用户指定画面用途（优先）】\n{rule}\n用户补充的瞬间要求：{}\n只提取该瞬间实际可见的角色、站位、持物、姿态和环境，不能把多个阶段拼在一张图里。", moment.trim())))
}

/// 旧仓库 `assetContextForScene`。
fn asset_context(assets: &[(String, String, String)]) -> String {
    if assets.is_empty() {
        return String::new();
    }
    let lines: Vec<String> = assets
        .iter()
        .map(|(kind, name, desc)| {
            let desc = if desc.trim().is_empty() { "外观保持与参考图完全一致" } else { desc.trim() };
            format!("- {kind}「{name}」：{desc}")
        })
        .collect();
    format!("【道具与场景设定（必须严格遵守，保证道具与环境一致）】\n{}", lines.join("\n"))
}

pub fn user_prompt(s: &KeyframeScene) -> String {
    let framing = if s.has_characters { FRAMING_RULE } else { "" };
    format!(
        "User request:\n输出一个静止首帧的最终画面描述，不要复述导演参数。题材：{}；画风：{}；地点：{}；道具：{}。{}\n\nOpening-keyframe visual facts (the only Shot facts allowed):\n{}\n\nVerified appearance and environment facts:\n{}\n\n无输入参考图。\nExplicit output aspect ratio: {}",
        s.genre,
        s.style,
        s.location,
        s.props.join(","),
        framing,
        s.content.trim(),
        asset_context(s.assets),
        s.aspect_ratio.trim()
    )
}

/// 第二次尝试的用户提示词（旧仓库一次修复）。
pub fn retry_prompt(user: &str, issue: &str) -> String {
    format!("{user}\n\n上一次输出被静止首帧规则拒绝，原因：{issue}\n请保留上次已写明的全部可见画面证据，只修正该问题，并重新输出合法 JSON。")
}

/// 旧仓库 `finishQwenScenePrompt`（无参考图）：解析 → 禁词 → 去指令开头 →
/// `ensureQwenSceneReferenceBindings` 的清洗与压缩（无参考图时不加绑定头）→ 校验。
pub fn finish(raw: &str) -> Result<String, String> {
    let prompt = parse_result(raw).map_err(|e| format!("提示词格式无效: {e}"))?;
    for forbidden in ["subject_definitions:", "retention_analysis:", "detailed_description:", "<Subject ", "<Picture ", "素材名", "主体信息"] {
        if prompt.contains(forbidden) {
            return Err(format!("错误包含H3结构或占位词“{forbidden}”"));
        }
    }
    if prompt.chars().count() < 20 {
        return Err("提示词过短".into());
    }
    // 清噪按行走，要在去职责句（会把多行并成一串句子）之前
    let prompt = strip_binding_header(normalize_opening(&prompt).trim());
    let prompt = compact(&strip_duty_repetition(&strip_constraint_noise(&prompt)), 1400);
    validate(&prompt)?;
    Ok(prompt)
}

const BINDING_HEADER: &str = "静止剧情首帧。参考绑定：";
const BINDING_BODY_MARKER: &str = "。画面：";

/// 旧仓库 `stripQwenSceneBindingHeader`：去掉存量提示词里叠上的绑定头。
fn strip_binding_header(prompt: &str) -> String {
    let mut prompt = prompt.to_string();
    while prompt.starts_with(BINDING_HEADER) {
        let Some(i) = prompt.find(BINDING_BODY_MARKER) else { break };
        prompt = prompt[i + BINDING_BODY_MARKER.len()..].trim().to_string();
    }
    prompt
}

/// 旧仓库 `stripH3StoryboardConstraintNoise`：按行去掉候选帧 / 负向约束这类执行元数据。
fn strip_constraint_noise(value: &str) -> String {
    let value = value.replace("\r\n", "\n");
    let kept: Vec<&str> = value
        .split('\n')
        .filter(|line| {
            let t = line.trim();
            if t.is_empty() {
                return true;
            }
            if t.contains("五帧候选批次保持同一瞬间") || t.starts_with("静态候选帧硬约束") || t.starts_with("负向硬约束") {
                return false;
            }
            // 没有标题的展开负向清单
            !((t.starts_with("禁止") || t.starts_with("不要")) && t.matches('，').count() + t.matches(',').count() >= 2)
        })
        .collect();
    kept.join("\n").trim().to_string()
}

/// 旧仓库 `qwenDutyVerbs` / `qwenDutyObjects`：两边都命中才算参考图职责句（「柳石仅用右手」不算）。
const DUTY_VERBS: [&str; 6] = ["仅用于确定", "仅锁定", "严格遵循", "仅提供", "作为身份来源", "作为环境来源"];
const DUTY_OBJECTS: [&str; 10] = ["身份", "外形", "面部", "年龄感", "身体比例", "环境结构", "空间布局", "固定陈设", "造型", "材质"];

fn is_duty_text(value: &str) -> bool {
    DUTY_VERBS.iter().any(|v| value.contains(v)) && DUTY_OBJECTS.iter().any(|o| value.contains(o))
}

/// 旧仓库 `stripQwenReferenceDutyRepetition`：按「，」分句去掉职责从句，保留同句里的构图。
fn strip_duty_repetition(value: &str) -> String {
    let kept: Vec<String> = split_sentences(value)
        .into_iter()
        .filter(|s| !s.starts_with("重构一张独立新画布上的静止剧情首帧"))
        .filter_map(|sentence| {
            let (core, trailing) = match sentence.chars().last() {
                Some(c) if is_terminator(c) => (&sentence[..sentence.len() - c.len_utf8()], c.to_string()),
                _ => (sentence.as_str(), String::new()),
            };
            let clauses: Vec<&str> = core.split('，').filter(|c| !c.trim().is_empty() && !is_duty_text(c)).collect();
            (!clauses.is_empty()).then(|| clauses.join("，") + &trailing)
        })
        .collect();
    join_sentences(&kept)
}

/// 旧仓库 `parseQwenImagePromptResult`（文生图必须带 wh_ratio）。
fn parse_result(raw: &str) -> Result<String, String> {
    let (Some(start), Some(end)) = (raw.find('{'), raw.rfind('}')) else {
        return Err("model output does not contain a JSON object".into());
    };
    if end < start {
        return Err("model output does not contain a JSON object".into());
    }
    let v: serde_json::Value = serde_json::from_str(&raw[start..=end]).map_err(|e| format!("invalid model JSON: {e}"))?;
    let prompt = v.get("rewritten_prompt").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
    let ratio = v.get("wh_ratio").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
    if prompt.is_empty() || prompt.contains("```") {
        return Err("模型未返回有效 rewritten_prompt".into());
    }
    let prompt = if prompt.contains(['\r', '\n']) { prompt.split_whitespace().collect::<Vec<_>>().join(" ") } else { prompt };
    if ratio.is_empty() {
        return Err("文生图必须返回 wh_ratio".into());
    }
    let ok = ratio.split_once(':').is_some_and(|(w, h)| {
        [w, h].iter().all(|x| !x.is_empty() && !x.starts_with('0') && x.chars().all(|c| c.is_ascii_digit()))
    });
    if !ok {
        return Err("模型返回无效 wh_ratio".into());
    }
    Ok(prompt)
}

const REQUEST_OPENINGS: [&str; 24] = [
    "请生成一张", "请生成一个", "请创建一张", "请创建", "请设计一个", "请设计", "请画一张",
    "生成一张", "生成一个", "创建一张", "创建一个", "设计一张", "设计一个", "画一张",
    "Please generate an image of", "Please generate an image", "Please generate", "Please create an image of", "Please create",
    "Generate an image of", "Generate an image", "Generate a", "Create an image of", "Create an image",
];

/// 旧仓库 `normalizeQwenSceneOpening`：去掉「请生成一张」这类指令开头，后面不足 20 字就原样留给校验报错。
fn normalize_opening(prompt: &str) -> String {
    let mut trimmed = prompt.trim().to_string();
    for _ in 0..REQUEST_OPENINGS.len() {
        let Some(opening) = REQUEST_OPENINGS.iter().find(|o| {
            trimmed.len() >= o.len() && trimmed.is_char_boundary(o.len()) && trimmed[..o.len()].eq_ignore_ascii_case(o)
        }) else {
            break;
        };
        let rest = trimmed[opening.len()..].trim().trim_start_matches(['：', ':', '，', ',', '、', '。', ' ', '\t']).to_string();
        if rest.chars().count() < 20 {
            return trimmed;
        }
        let mut chars = rest.chars();
        trimmed = match chars.next() {
            Some(c) if c.is_ascii() => c.to_ascii_uppercase().to_string() + chars.as_str(),
            _ => rest,
        };
    }
    trimmed
}

/// 旧仓库 `validateQwenScenePrompt`（referenceCount=0）。
fn validate(prompt: &str) -> Result<(), String> {
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return Err("提示词为空".into());
    }
    let lower = trimmed.to_lowercase();
    for prefix in ["设计一个", "请生成", "请创建", "生成一张", "Create an image", "Generate an image"] {
        if lower.starts_with(&prefix.to_lowercase()) {
            return Err(format!("提示词仍是生成指令而不是最终画面描述（以“{prefix}”开头）"));
        }
    }
    for forbidden in [
        "核心设计", "起始状态", "结束状态", "转场采用", "运镜意图", "slow_tracking", "语速稍快", "镜头1核心", "镜头2核心", "镜头3核心",
        "跟拍", "推镜", "拉镜", "摇镜", "镜头跟随", "镜头推进", "镜头后拉", "连续动作",
    ] {
        if trimmed.contains(forbidden) {
            return Err(format!("提示词包含非静止画面导演元数据“{forbidden}”"));
        }
    }
    if let Some(m) = IMAGE_TAG.find(trimmed) {
        return Err(format!("文生图提示词不得包含输入图标签{}", m.as_str()));
    }
    Ok(())
}

fn is_terminator(c: char) -> bool {
    matches!(c, '。' | '；' | ';' | '！' | '？' | '\n' | '.' | '!' | '?')
}

/// 旧仓库 `splitVisualSentences`：终止符跟着句子走；拉丁终止符后面要有空白才算句末。
fn split_sentences(value: &str) -> Vec<String> {
    let chars: Vec<char> = value.chars().collect();
    let mut out = Vec::new();
    let (mut start, mut i) = (0, 0);
    while i < chars.len() {
        let c = chars[i];
        if !is_terminator(c) || (matches!(c, '.' | '!' | '?') && i + 1 < chars.len() && !chars[i + 1].is_whitespace()) {
            i += 1;
            continue;
        }
        let mut end = i;
        while end + 1 < chars.len() && is_terminator(chars[end + 1]) {
            end += 1;
        }
        let s: String = chars[start..=end].iter().collect::<String>().trim().to_string();
        if !s.is_empty() {
            out.push(s);
        }
        start = end + 1;
        i = end + 1;
    }
    let tail: String = chars[start.min(chars.len())..].iter().collect::<String>().trim().to_string();
    if !tail.is_empty() {
        out.push(tail);
    }
    out
}

fn join_sentences(sentences: &[String]) -> String {
    let mut b = String::new();
    for (i, s) in sentences.iter().enumerate() {
        if i > 0 && sentences[i - 1].chars().last().is_some_and(|c| c.is_ascii()) {
            b.push(' ');
        }
        b.push_str(s);
    }
    b
}

fn truncate(sentence: &str, max: usize) -> String {
    let chars: Vec<char> = sentence.chars().collect();
    if chars.len() <= max {
        return sentence.to_string();
    }
    let cut: String = chars[..max].iter().collect();
    if let Some(i) = cut.rfind(char::is_whitespace) {
        if cut[..i].chars().count() > max / 2 {
            return cut[..i].trim().to_string();
        }
    }
    cut.trim().to_string()
}

/// 旧仓库 `compactStaticVisualPrompt`：去重句、限长，先给结尾的构图总览句留位置。
pub fn compact(value: &str, max: usize) -> String {
    let value = value.trim();
    if max == 0 || value.chars().count() <= max {
        return value.to_string();
    }
    let mut seen = std::collections::HashSet::new();
    let sentences: Vec<String> = split_sentences(value)
        .into_iter()
        .filter(|s| {
            let key: String = s.trim_end_matches(['。', '；', ';', '！', '？', '.', '!', '?', '\n']).split_whitespace().collect::<String>().to_lowercase();
            !key.is_empty() && seen.insert(key)
        })
        .collect();
    match sentences.len() {
        0 => return truncate(value, max),
        1 => return truncate(&sentences[0], max),
        _ => {}
    }
    let joined = join_sentences(&sentences);
    if joined.chars().count() <= max {
        return joined;
    }
    let (closing, body) = sentences.split_last().unwrap();
    let keep_closing = closing.chars().count() <= max / 3;
    let budget = if keep_closing { max - closing.chars().count() - 1 } else { max };
    let mut kept = Vec::new();
    let mut total = 0;
    for s in body {
        let len = s.chars().count();
        if total + len + 1 > budget {
            continue;
        }
        kept.push(s.clone());
        total += len + 1;
    }
    if kept.is_empty() {
        return truncate(&body[0], budget);
    }
    if keep_closing {
        kept.push(closing.clone());
    }
    join_sentences(&kept)
}

/// 旧仓库 `buildQwenSceneExecutionPrompt`（无参考图）：提交前再压一次；画面里没点到任何角色名时加零人物约束。
///
/// 旧仓库还把「挂了角色参考图」算作有人；本仓库文生图不带参考图，改用本镜有可见角色（`has_visible`）
/// ——否则剧本里没写角色名的画面提示词（如「写字楼门口，短发女孩」）会被强制清空人物。
pub fn execution_prompt(prompt: &str, character_names: &[String], has_visible: bool) -> String {
    let prompt = compact(prompt, 1400);
    let mut parts = vec![prompt.clone()];
    if !has_visible && !character_names.iter().any(|n| !n.is_empty() && prompt.contains(n.as_str())) {
        parts.push("【主体硬约束】纯场景空镜，画面中零人物、零人形主体、零人群、零角色剪影；不得因项目角色资料、参考图中的路人或模型习惯自行添加人物。 No people, no person, no human figure, no crowd, no character silhouette.".into());
    }
    parts.join("\n")
}

/// 旧仓库 `sceneImageSize`：关键帧至少全高清。
pub fn keyframe_size(aspect_ratio: &str) -> &'static str {
    match aspect_ratio.trim() {
        "9:16" => "1080x1920",
        "1:1" => "1920x1920",
        _ => "1920x1080",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 用户目标覆盖自动挑瞬间且不混用首尾() {
        let s = KeyframeScene { genre: "江湖", style: "写实", location: "老街", props: &[], content: "三毛举刀，歪嘴倒下，三毛扛人跑远。", has_characters: true, aspect_ratio: "16:9", assets: &[] };
        for (target, word) in [("start", "首帧："), ("end", "尾帧："), ("keyframe", "关键帧：")] {
            let (system, user) = target_prompts(&s, target, "三毛举刀尚未落下").unwrap();
            assert!(user.contains(word));
            assert!(user.contains(s.content));
            assert!(!system.contains("single static opening-keyframe"));
            assert!(system.contains("selected instant overrides"));
            assert!(system.contains("body orientation, support foot and weight"));
            assert!(!user.contains("Opening-keyframe visual facts"));
        }
        assert!(target_prompts(&s, "keyframe", "  ").is_err());
        assert!(target_prompts(&s, "unknown", "").is_err());
    }

    #[test]
    fn 系统和用户提示词是旧仓库原文() {
        assert!(system_prompt().starts_with("You are the Qwen-Image-2.1 text-to-image prompt program."));
        assert!(system_prompt().contains("prohibition lists, and state each identity, environment and prop responsibility only once.\nThis is a Qwen-Image-2.1 single static opening-keyframe prompt"));
        let assets = [("场景".to_string(), "三马路街面".to_string(), "老街".to_string())];
        let props = ["砍刀".to_string()];
        let s = KeyframeScene { genre: "江湖", style: "写实", location: "三马路街面", props: &props, content: "李小虎站在街口", has_characters: true, aspect_ratio: "16:9", assets: &assets };
        let u = user_prompt(&s);
        assert!(u.starts_with("User request:\n输出一个静止首帧的最终画面描述，不要复述导演参数。题材：江湖；画风：写实；地点：三马路街面；道具：砍刀。\n本场有人物："), "{u}");
        assert!(u.contains("\n\nOpening-keyframe visual facts (the only Shot facts allowed):\n李小虎站在街口\n\nVerified appearance and environment facts:\n【道具与场景设定（必须严格遵守，保证道具与环境一致）】\n- 场景「三马路街面」：老街\n\n无输入参考图。\nExplicit output aspect ratio: 16:9"), "{u}");
    }

    #[test]
    fn 解析与校验() {
        let ok = r#"```json
{"rewritten_prompt":"请生成一张中近景固定平视的写实街景，李小虎位于画面中央，身体正面朝向摄影机，双手垂在身侧。","wh_ratio":"16:9"}
```"#;
        let p = finish(ok).unwrap();
        assert!(p.starts_with("中近景固定平视"), "{p}");
        assert!(finish(r#"{"rewritten_prompt":"中近景固定平视的写实街景，李小虎位于画面中央，镜头推进到他脸上。","wh_ratio":"16:9"}"#).unwrap_err().contains("镜头推进"));
        assert!(finish(r#"{"rewritten_prompt":"中近景固定平视的写实街景，李小虎位于画面中央，身体正面朝向摄影机。"}"#).unwrap_err().contains("wh_ratio"));
        assert!(finish(r#"{"rewritten_prompt":"短","wh_ratio":"16:9"}"#).unwrap_err().contains("过短"));
    }

    #[test]
    fn 清洗负向清单与参考图职责从句() {
        let raw = "静止剧情首帧。参考绑定：场景图。画面：固定平视中景，李小虎站在路口，场景图仅用于确定环境结构与空间布局。\n禁止文字，禁止水印，禁止拼图\n柳石仅用右手握刀，刀尖朝下。";
        let got = strip_duty_repetition(&strip_constraint_noise(&strip_binding_header(raw)));
        assert_eq!(got, "固定平视中景，李小虎站在路口。柳石仅用右手握刀，刀尖朝下。");
    }

    #[test]
    fn 压缩保留结尾总览句并去重() {
        let body = "甲".repeat(30) + "。";
        let text = format!("{body}{body}{}{}整体构图是中景。", "乙".repeat(40) + "。", "丙".repeat(40) + "。");
        let c = compact(&text, 80);
        assert!(c.ends_with("整体构图是中景。"), "{c}");
        assert_eq!(c.matches(&body).count(), 1, "{c}");
        assert!(c.chars().count() <= 80, "{c}");
    }

    #[test]
    fn 执行稿没点名角色就加零人物约束() {
        let names = ["李小虎".to_string()];
        assert!(execution_prompt("空无一人的老街。", &names, false).contains("【主体硬约束】纯场景空镜"));
        assert_eq!(execution_prompt("李小虎站在街口。", &names, false), "李小虎站在街口。");
        assert_eq!(execution_prompt("短发女孩站在门口。", &names, true), "短发女孩站在门口。");
        assert_eq!(keyframe_size("16:9"), "1920x1080");
    }
}
