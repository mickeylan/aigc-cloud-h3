//! 导演简报：照旧仓库 `h3_director_brief.go` 移植。
//!
//! 六段式拼好之后，让模型按已定稿的 detailed_description 写 summary，并追加 2–5 条连续性约束
//! （画面左右位置与朝向、谁在前景、结尾状态……）到 retention_analysis。
//! 模板 summary / retention 是兜底：调用、解析、校验任何一步失败都原样返回（旧仓库同）。

use std::sync::LazyLock;

use regex::Regex;

const SYSTEM: &str = include_str!("../../prompts/h3/director-brief-system.md");
const PREFIX: &str = "[reference generation]";
const HEADINGS: [&str; 6] = [
    "subject_definitions:",
    "summary:",
    "retention_analysis:",
    "detailed_description:",
    "overall_soundscape:",
    "non_diegetic_music:",
];

static HAN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{Han}").unwrap());
static QUOTED_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[「（(][^」）)]*[」）)]").unwrap());
// 模型常丢尖括号（"Subject 2"、"Subjects 5 and 1"）；H3 只认 <Subject N>，先补回来
static BARE_SUBJECT_LIST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bSubjects\s+([0-9]+(?:\s*,\s*[0-9]+)*\s*,?\s+and\s+[0-9]+)\b").unwrap());
static BARE_SUBJECT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(^|[^<])\bSubject\s+([0-9]+)\b").unwrap());
static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[0-9]+").unwrap());
static SUBJECT_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<Subject [0-9]+>").unwrap());

#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
struct Brief {
    summary: String,
    retention: Vec<String>,
}

pub fn system_prompt() -> &'static str {
    SYSTEM.trim_end()
}

/// 旧仓库用户提示词。六段式不全（没有 summary / retention / 正文）就返回 None，不调模型。
pub fn user_prompt(prompt: &str, duration_secs: f64) -> Option<String> {
    if !prompt.contains("summary:") || !prompt.contains("retention_analysis:") {
        return None;
    }
    let detail = section(prompt, "detailed_description:");
    if detail.is_empty() {
        return None;
    }
    Some(format!(
        "target_duration_seconds: {duration_secs:.0}\n\nsubject_definitions:\n{}\n\ndetailed_description:\n{detail}",
        section(prompt, "subject_definitions:")
    ))
}

/// 校验模型输出并改写 summary、追加 retention；任何不合格返回 None（调用方保留原提示词）。
pub fn apply(prompt: &str, raw: &str) -> Option<String> {
    let raw = raw.trim();
    let json = match (raw.find('{'), raw.rfind('}')) {
        (Some(a), Some(b)) if b > a => &raw[a..=b],
        _ => raw,
    };
    let brief: Brief = serde_json::from_str(json).ok()?;
    let definitions = section(prompt, "subject_definitions:");

    let mut summary = normalize_tags(&squash(&brief.summary));
    if !summary.starts_with(PREFIX) {
        summary = format!("{PREFIX} {summary}").trim().to_string();
    }
    if summary.len() < PREFIX.len() + 40 || summary.len() > 1200 || !allowed(&summary, &definitions) {
        return None;
    }
    let mut notes = Vec::new();
    for note in &brief.retention {
        let note = normalize_tags(&squash(note));
        if note.is_empty() {
            continue;
        }
        if note.len() > 400 || !allowed(&note, &definitions) {
            return None;
        }
        notes.push(note);
    }
    notes.truncate(5);

    let prompt = replace_section(prompt, "summary:", &summary);
    let retention = format!("{}\n{}", section(&prompt, "retention_analysis:"), notes.join("\n"));
    Some(replace_section(&prompt, "retention_analysis:", retention.trim()))
}

fn squash(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn normalize_tags(text: &str) -> String {
    let text = BARE_SUBJECT_LIST.replace_all(text, |c: &regex::Captures| {
        NUMBER.replace_all(c[1].trim(), "<Subject $0>").into_owned()
    });
    BARE_SUBJECT.replace_all(&text, "${1}<Subject ${2}>").into_owned()
}

/// 不得有台词、`<Picture N>`、引号外的中文，以及 subject_definitions 里没有的 Subject。
fn allowed(text: &str, definitions: &str) -> bool {
    if text.contains("<d>") || text.contains("<Picture") || super::mentions_red_eyes(text) {
        return false;
    }
    if HAN.is_match(&QUOTED_NAME.replace_all(text, "")) {
        return false;
    }
    SUBJECT_TAG.find_iter(text).all(|m| definitions.contains(m.as_str()))
}

/// 旧仓库 `h3PromptSection`。
pub fn section(prompt: &str, heading: &str) -> String {
    let Some(start) = prompt.find(heading) else {
        return String::new();
    };
    let rest = &prompt[start + heading.len()..];
    let end = HEADINGS.iter().filter_map(|h| rest.find(h)).min().unwrap_or(rest.len());
    rest[..end].trim().to_string()
}

/// 旧仓库 `replaceH3PromptSection`。
fn replace_section(prompt: &str, heading: &str, body: &str) -> String {
    let Some(start) = prompt.find(heading) else {
        return prompt.to_string();
    };
    let content_start = start + heading.len();
    let end = HEADINGS
        .iter()
        .filter_map(|h| prompt[content_start..].find(h).map(|i| content_start + i))
        .min()
        .unwrap_or(prompt.len());
    let tail = &prompt[end..];
    let tail = if tail.is_empty() { String::new() } else { format!("\n\n{}", tail.trim_start_matches('\n')) };
    format!("{}\n{}{tail}", &prompt[..content_start], body.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROMPT: &str = "subject_definitions:\n<Subject 1> is A.\n<Subject 2> is B.\n\nsummary:\n[reference generation] Generate a 8-second video.\n\nretention_analysis:\n<Subject 1> (appears in [Shot 1]): fully_preserved - identity and visible appearance.\n\ndetailed_description:\n[Shot 1] <Subject 1> stands in front.\n\noverall_soundscape:\nX\n\nnon_diegetic_music:\nN/A";

    #[test]
    fn 用户提示词按旧仓库格式() {
        let u = user_prompt(PROMPT, 8.0).unwrap();
        assert_eq!(u, "target_duration_seconds: 8\n\nsubject_definitions:\n<Subject 1> is A.\n<Subject 2> is B.\n\ndetailed_description:\n[Shot 1] <Subject 1> stands in front.");
        assert!(system_prompt().starts_with("你是 MiniMax H3 Ref2V 视频导演。只输出 JSON 对象"));
        assert_eq!(user_prompt("detailed_description:\nx", 8.0), None);
    }

    #[test]
    fn 合格简报改写摘要并追加约束() {
        let raw = r#"好的：{"summary":"In an 8-second clip, Subject 1 stands in the center foreground with Subjects 2 and 1 aligned.","retention":["<Subject 1> always occupies the foreground, with <Subject 2> directly behind him.",""]}"#;
        let p = apply(PROMPT, raw).unwrap();
        assert!(p.contains("summary:\n[reference generation] In an 8-second clip, <Subject 1> stands in the center foreground with <Subject 2> and <Subject 1> aligned.\n\nretention_analysis:"), "{p}");
        assert!(p.contains("visible appearance.\n<Subject 1> always occupies the foreground, with <Subject 2> directly behind him.\n\ndetailed_description:"), "{p}");
        assert!(p.ends_with("non_diegetic_music:\nN/A"));
    }

    #[test]
    fn 不合格简报原样不用() {
        let bad = |raw: &str| assert_eq!(apply(PROMPT, raw), None, "{raw}");
        bad("不是 JSON");
        bad(r#"{"summary":"too short"}"#);
        bad(r#"{"summary":"<Subject 3> walks to the center of the frame and raises his right arm high."}"#);
        bad(r#"{"summary":"<Subject 1> walks to the center of the frame and shouts 出发 loudly to all."}"#);
        bad(r#"{"summary":"<Subject 1> walks to the center of the frame as shown in <Picture 1> here."}"#);
        // 引号里的中文名放行
        assert!(apply(PROMPT, r#"{"summary":"<Subject 1> walks to the center of 「三马路街面」 and raises his right arm."}"#).is_some());
    }
}
