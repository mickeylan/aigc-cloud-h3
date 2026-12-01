//! 人物站位分析：照旧仓库 `scene_blocking.go` 移植。
//!
//! 旧仓库是用户点「分析站位」→ 审核 → 保存，保存后的 `blocking_json` 作为空间连续性上下文
//! 喂给视频提示词编写器（`sceneBlockingPromptContext`）。本仓库没有审核界面，写提示词前自动跑一次；
//! 失败不挡出片（旧仓库也是：没存站位时编写器照常写）。

use serde::{Deserialize, Serialize};

const SYSTEM: &str = include_str!("../../prompts/h3/blocking-system.md");
/// 旧仓库 `sceneBlockingFacingGuidance`：分析和下游编写器共用。
const FACING: &str = include_str!("../../prompts/h3/blocking-facing.md");
const MAX_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Character {
    name: String,
    position: String,
    facing: String,
    gaze: String,
    visibility: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Relation {
    #[serde(skip_serializing_if = "String::is_empty")]
    id: String,
    kind: String,
    subject: String,
    reference: String,
    relation: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    start: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    end: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    functional_end: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    trajectory: String,
    source: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    evidence: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Blocking {
    #[serde(skip_serializing_if = "is_zero")]
    schema_version: i64,
    facts: Vec<String>,
    suggestions: Vec<String>,
    characters: Vec<Character>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    relations: Vec<Relation>,
    camera: String,
    start: String,
    end: String,
    summary: String,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// 旧仓库系统提示词（`system + "\n" + sceneBlockingFacingGuidance`）。
pub fn system_prompt() -> String {
    format!("{}\n{}", SYSTEM.trim_end(), FACING.trim_end())
}

/// 旧仓库用户提示词。本仓库不存上一镜站位，固定写「无」。
pub fn user_prompt(title: &str, content: &str, visible: &[String], location: &str) -> String {
    format!(
        "场景标题：{title}\n场景原文：{content}\n可见人物：{}\n地点：{location}\n上一镜已保存站位（可能为空）：无",
        visible.join("、")
    )
}

/// 旧仓库 `parseSceneBlocking`：校验后返回规范化 JSON。
pub fn parse(raw: &str) -> Result<String, String> {
    let mut raw = raw.trim();
    if raw.is_empty() || raw.len() > MAX_BYTES {
        return Err(format!("站位内容必须为1至{MAX_BYTES}字节"));
    }
    if let Some(rest) = raw.strip_prefix("```") {
        raw = rest.strip_prefix("json").unwrap_or(rest);
        raw = raw.trim().trim_end_matches("```").trim();
    }
    let out: Blocking = serde_json::from_str(raw).map_err(|e| format!("站位JSON无效: {e}"))?;
    if out.characters.len() > 100 || out.facts.len() > 100 || out.suggestions.len() > 100 || out.relations.len() > 40 {
        return Err("站位条目过多".into());
    }
    for (i, r) in out.relations.iter().enumerate() {
        let kind_ok = matches!(r.kind.as_str(), "interpersonal" | "camera" | "object_function" | "motion");
        let source_ok = matches!(r.source.as_str(), "fact" | "suggestion");
        if !kind_ok || !source_ok || [&r.subject, &r.reference, &r.relation].iter().any(|v| v.trim().is_empty()) {
            return Err(format!("空间关系{}字段无效", i + 1));
        }
        if r.source == "fact" && !r.evidence.iter().any(|e| !e.trim().is_empty()) {
            return Err(format!("事实空间关系{}必须提供原文证据", i + 1));
        }
    }
    serde_json::to_string(&out).map_err(|e| e.to_string())
}

/// 旧仓库 `sceneBlockingPromptContext`：接在编写器用户提示词【实际参考绑定】之后。
pub fn context(blocking_json: &str) -> String {
    if blocking_json.trim().is_empty() {
        return String::new();
    }
    format!(
        "\n\n【用户已保存的人物站位（事实/AI建议已分栏；作为空间连续性上下文，不得覆盖Scene剧情，不得从引用图片补细节）】\n{}\n{}",
        blocking_json.trim(),
        FACING.trim_end()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 提示词是旧仓库原文() {
        let s = system_prompt();
        assert!(s.starts_with("你是影视场面调度助手。只输出合法JSON"));
        assert!(s.contains("\n朝向必须同时说明两套关系"));
        let u = user_prompt("场景2：夺桥出征", "镜头推近", &["李小虎".into(), "三马路群众".into()], "三马路街面");
        assert_eq!(u, "场景标题：场景2：夺桥出征\n场景原文：镜头推近\n可见人物：李小虎、三马路群众\n地点：三马路街面\n上一镜已保存站位（可能为空）：无");
    }

    #[test]
    fn 校验关系字段与事实证据() {
        let ok = r#"```json
{"schema_version":2,"facts":["李小虎站在队伍最前方"],"suggestions":[],"characters":[{"name":"李小虎","position":"前景正中","facing":"正面朝镜头","gaze":"扫视队伍","visibility":"全身"}],
 "relations":[{"kind":"interpersonal","subject":"三马路群众","reference":"李小虎","relation":"站在他身后","source":"fact","evidence":["站在队伍最前方"]}],"camera":"正面","start":"","end":"","summary":"群众在他身后"}
```"#;
        let json = parse(ok).unwrap();
        assert!(json.contains("\"relation\":\"站在他身后\"") && !json.contains("\"id\""), "{json}");
        assert!(parse(r#"{"relations":[{"kind":"x","subject":"a","reference":"b","relation":"c","source":"fact"}]}"#)
            .unwrap_err()
            .contains("空间关系1字段无效"));
        assert!(parse(r#"{"relations":[{"kind":"camera","subject":"a","reference":"b","relation":"c","source":"fact"}]}"#)
            .unwrap_err()
            .contains("必须提供原文证据"));
        assert!(parse("不是 JSON").unwrap_err().contains("站位JSON无效"));
    }

    #[test]
    fn 上下文带旧仓库标题与朝向规则() {
        let c = context("{\"summary\":\"x\"}");
        assert!(c.starts_with("\n\n【用户已保存的人物站位"));
        assert!(c.contains("】\n{\"summary\":\"x\"}\n朝向必须同时说明"));
        assert_eq!(context(" "), "");
    }
}
