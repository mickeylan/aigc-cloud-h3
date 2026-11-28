//! 参考图编号与提示词拼装。
//!
//! 规则来自旧仓库（`new-aigc-comfyui-minimax-h3`）的 H3 约定：
//!
//! - 参考图按固定顺序编号，`<Picture 1>`、`<Picture 2>`……
//!   **这个顺序就是提交给栖枢的 `references[]` 顺序**，两边必须一致。
//! - 角色参考图除了 `<Picture N>`，还额外给一个 `<Subject N>`，提示词里用
//!   `<Subject N>` 指代角色、用 `<Picture N>` 指代图片本身。
//! - 栖枢认这些标记（2026-11-23 实测：`<Picture N>` 与 `references[]` 顺序一一对应），
//!   所以客户端拼好之后逐字提交，不做二次改写。

use schema::models::ReferenceRole;

/// 一张参考图的输入。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefInput {
    pub role: ReferenceRole,
    /// 给人看的名字，例如「林小满 标准像」。
    pub label: String,
    /// `data:image/...;base64,...`。
    pub data_uri: String,
}

impl RefInput {
    pub fn new(role: ReferenceRole, label: impl Into<String>, data_uri: impl Into<String>) -> Self {
        Self { role, label: label.into(), data_uri: data_uri.into() }
    }
}

/// 拼装好的一个分镜视频请求素材。
#[derive(Clone, Debug, PartialEq)]
pub struct PreparedVideo {
    /// 最终提交的提示词正文。
    pub prompt: String,
    /// 按 `<Picture N>` 顺序排好的参考图（不含首帧）。
    pub references: Vec<PreparedReference>,
    /// 首帧（如果有）。
    pub start_frame: Option<String>,
}

/// 一张参考图的最终形态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedReference {
    /// `<Picture N>` 里的 N，从 1 开始。
    pub picture_index: usize,
    pub role: ReferenceRole,
    pub label: String,
    pub data_uri: String,
}

/// 拼装失败。
#[derive(Debug, thiserror::Error)]
pub enum PrepareError {
    #[error("没有可用提示词")]
    EmptyPrompt,
    #[error("参考图 {index} 的数据不是合法的 data URI：{reason}")]
    BadDataUri { index: usize, reason: String },
}

/// 把参考图按规则编号并生成引用块。
///
/// 规则：
/// 1. 角色（subject）排前面，其次场景，再次画风；首帧不参与编号。
///    —— 旧仓库里身份图优先，同级按用户 ↑↓ 顺序。
/// 2. 编号从 1 开始，顺序即 `<Picture N>`。
/// 3. 每个角色参考图额外得到一个 `<Subject N>`（角色序号独立连续）。
pub fn number_references(refs: &[RefInput]) -> Result<(Vec<PreparedReference>, Vec<String>), PrepareError> {
    let mut ordered: Vec<&RefInput> = refs
        .iter()
        .filter(|r| r.role != ReferenceRole::StartFrame)
        .collect();
    // 稳定排序：subject(0) → scene(1) → style(2)，同级保持原顺序
    ordered.sort_by_key(|r| match r.role {
        ReferenceRole::Subject => 0,
        ReferenceRole::Scene => 1,
        ReferenceRole::Style => 2,
        ReferenceRole::StartFrame => 3,
    });

    let mut prepared = Vec::new();
    let mut subject_lines = Vec::new();
    for (i, r) in ordered.iter().enumerate() {
        if !r.data_uri.starts_with("data:") {
            return Err(PrepareError::BadDataUri {
                index: i + 1,
                reason: "应以 data: 开头".into(),
            });
        }
        let picture_index = i + 1;
        if r.role == ReferenceRole::Subject {
            let subject_index = subject_lines.len() + 1;
            subject_lines.push(format!(
                "<Subject {subject_index}> is the character shown in <Picture {picture_index}>, described as {label}.",
                label = r.label
            ));
        }
        prepared.push(PreparedReference {
            picture_index,
            role: r.role,
            label: r.label.clone(),
            data_uri: r.data_uri.clone(),
        });
    }
    Ok((prepared, subject_lines))
}

/// 生成参考图引用块（放在提示词正文前面）。
pub fn build_reference_block(prepared: &[PreparedReference], subject_lines: &[String]) -> String {
    if prepared.is_empty() {
        return String::new();
    }
    let mut lines: Vec<String> = Vec::new();
    if !subject_lines.is_empty() {
        lines.push("subject_definitions:".to_string());
        lines.extend(subject_lines.iter().cloned());
        lines.push(String::new());
    }
    lines.push("reference_images:".to_string());
    for r in prepared {
        lines.push(format!("- <Picture {}>: {}", r.picture_index, r.label));
    }
    lines.join("\n")
}

/// 把正文里常见的「图 2」「参考图2」「Picture 2」统一成 `<Picture 2>`。
///
/// 只动明确带序号的写法，不碰裸数字，也不动已经有尖括号的标记。
pub fn normalize_picture_markers(text: &str) -> String {
    // 已有的 <Picture N> 先保护起来，避免二次处理
    let mut out = String::with_capacity(text.len());
    let bytes: Vec<char> = text.chars().collect();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == '<' {
            // 复制整个尖括号片段
            let start = i;
            while i < bytes.len() && bytes[i] != '>' {
                i += 1;
            }
            if i < bytes.len() {
                i += 1; // 吃掉 '>'
            }
            out.extend(&bytes[start..i]);
            continue;
        }
        // 匹配候选词：图 / 图片 / 参考图 / picture / image / ref
        let rest: String = bytes[i..].iter().collect();
        let lower = rest.to_lowercase();
        let matched = ["参考图", "图片", "picture ", "image ", "图"]
            .iter()
            .find_map(|kw| {
                if lower.starts_with(kw) {
                    Some(*kw)
                } else {
                    None
                }
            });
        if let Some(kw) = matched {
            let kw_len = kw.chars().count();
            let after: String = bytes[i + kw_len..].iter().take(4).collect();
            let trimmed = after.trim_start();
            let num_str: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !num_str.is_empty() {
                let num: usize = num_str.parse().unwrap_or(0);
                if num >= 1 {
                    // 跳过词与数字之间的空格
                    let spaces = after.len() - trimmed.len();
                    out.push_str(&format!("<Picture {num}>"));
                    i += kw_len + spaces + num_str.chars().count();
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

/// 拼装最终提交给栖枢的提示词。
///
/// 组成：
/// 1. 参考图引用块（`subject_definitions:` + `reference_images:`）
/// 2. 英文执行稿正文（标记已归一化）
pub fn compose_prompt(draft: &str, prepared: &[PreparedReference], subject_lines: &[String]) -> String {
    let block = build_reference_block(prepared, subject_lines);
    let body = normalize_picture_markers(draft.trim());
    if block.is_empty() {
        return body;
    }
    if body.is_empty() {
        return block;
    }
    format!("{block}\n\n{body}")
}

/// 一次性把分镜素材拼成可提交的请求。
pub fn prepare_video(
    draft: &str,
    refs: &[RefInput],
) -> Result<PreparedVideo, PrepareError> {
    let (prepared, subject_lines) = number_references(refs)?;
    let start_frame = refs
        .iter()
        .find(|r| r.role == ReferenceRole::StartFrame)
        .map(|r| r.data_uri.clone());
    let prompt = compose_prompt(draft, &prepared, &subject_lines);
    if prompt.trim().is_empty() && prepared.is_empty() {
        return Err(PrepareError::EmptyPrompt);
    }
    Ok(PreparedVideo { prompt, references: prepared, start_frame })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(n: &str) -> String {
        format!("data:image/png;base64,{n}")
    }

    #[test]
    fn 角色参考图排在最前并连续编号() {
        let refs = vec![
            RefInput::new(ReferenceRole::Scene, "旧仓库", d("AAA")),
            RefInput::new(ReferenceRole::Subject, "林小满", d("BBB")),
            RefInput::new(ReferenceRole::Style, "国漫风", d("CCC")),
        ];
        let (prepared, subject_lines) = number_references(&refs).unwrap();
        assert_eq!(prepared.len(), 3);
        assert_eq!(prepared[0].label, "林小满");
        assert_eq!(prepared[0].picture_index, 1);
        assert_eq!(prepared[1].label, "旧仓库");
        assert_eq!(prepared[1].picture_index, 2);
        assert_eq!(prepared[2].picture_index, 3);
        assert_eq!(subject_lines.len(), 1);
        assert!(subject_lines[0].contains("<Subject 1>"));
        assert!(subject_lines[0].contains("<Picture 1>"));
    }

    #[test]
    fn 同级参考图保持原有顺序() {
        let refs = vec![
            RefInput::new(ReferenceRole::Subject, "甲", d("A")),
            RefInput::new(ReferenceRole::Subject, "乙", d("B")),
        ];
        let (prepared, subject_lines) = number_references(&refs).unwrap();
        assert_eq!(prepared[0].label, "甲");
        assert_eq!(prepared[1].label, "乙");
        assert_eq!(subject_lines.len(), 2);
        assert!(subject_lines[1].contains("<Subject 2>"));
    }

    #[test]
    fn 首帧不参与编号但被单独取出() {
        let refs = vec![
            RefInput::new(ReferenceRole::StartFrame, "上一镜尾帧", d("S")),
            RefInput::new(ReferenceRole::Subject, "甲", d("A")),
        ];
        let out = prepare_video("正文", &refs).unwrap();
        assert_eq!(out.references.len(), 1);
        assert_eq!(out.references[0].picture_index, 1);
        assert_eq!(out.start_frame.as_deref(), Some(d("S").as_str()));
    }

    #[test]
    fn 提示词正文里的图N被归一化() {
        assert_eq!(normalize_picture_markers("参考图2 里的女孩"), "<Picture 2> 里的女孩");
        assert_eq!(normalize_picture_markers("图 3 是背景"), "<Picture 3> 是背景");
        assert_eq!(normalize_picture_markers("Picture 1 shows a girl"), "<Picture 1> shows a girl");
        assert_eq!(normalize_picture_markers("已经是 <Picture 4> 了"), "已经是 <Picture 4> 了");
        // 没有序号的「图」不动
        assert_eq!(normalize_picture_markers("一张图"), "一张图");
        // 裸数字不动
        assert_eq!(normalize_picture_markers("3 个镜头"), "3 个镜头");
    }

    #[test]
    fn 拼装结果包含引用块与正文() {
        let refs = vec![RefInput::new(ReferenceRole::Subject, "林小满", d("A"))];
        let out = prepare_video("[Shot 1] 林小满推开门", &refs).unwrap();
        assert!(out.prompt.contains("subject_definitions:"));
        assert!(out.prompt.contains("<Subject 1> is the character shown in <Picture 1>"));
        assert!(out.prompt.contains("reference_images:"));
        assert!(out.prompt.contains("- <Picture 1>: 林小满"));
        assert!(out.prompt.contains("[Shot 1] 林小满推开门"));
    }

    #[test]
    fn 空提示词且无参考图报错() {
        assert!(matches!(prepare_video("   ", &[]), Err(PrepareError::EmptyPrompt)));
    }

    #[test]
    fn 非datauri素材被拒() {
        let refs = vec![RefInput::new(ReferenceRole::Subject, "甲", "C:/local.png")];
        assert!(matches!(
            number_references(&refs),
            Err(PrepareError::BadDataUri { .. })
        ));
    }
}
