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

use schema::models::{ReferenceRole, StoryboardTarget};

/// 一张参考图的输入。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefInput {
    pub role: ReferenceRole,
    /// 给人看的名字，例如「林小满 标准像」。
    pub label: String,
    /// `data:image/...;base64,...`。
    pub data_uri: String,
    /// 角色标准像对应的角色名：正文里的这个名字会换成 `<Subject N>`。
    pub name: Option<String>,
    /// 分镜图派生参考图的目标瞬间；`None` = 不是分镜图。
    pub storyboard_target: Option<StoryboardTarget>,
    /// 关键帧的用户指定瞬间（仅 keyframe 非空）。
    pub moment: String,
}

impl RefInput {
    pub fn new(role: ReferenceRole, label: impl Into<String>, data_uri: impl Into<String>) -> Self {
        Self {
            role,
            label: label.into(),
            data_uri: data_uri.into(),
            name: None,
            storyboard_target: None,
            moment: String::new(),
        }
    }

    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        let name = name.into();
        self.name = (!name.trim().is_empty()).then(|| name.trim().to_string());
        self
    }

    /// 标明这张图是哪个目标瞬间的分镜图。视频用法由它决定，不看标签文字。
    pub fn with_storyboard(mut self, target: StoryboardTarget, moment: impl Into<String>) -> Self {
        self.storyboard_target = Some(target);
        self.moment = moment.into();
        self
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
    pub name: Option<String>,
    /// 分镜图派生参考图的目标瞬间；`None` = 不是分镜图。
    pub storyboard_target: Option<StoryboardTarget>,
    /// 关键帧的用户指定瞬间（仅 keyframe 非空）。
    pub moment: String,
}

/// 拼装失败。
#[derive(Debug, thiserror::Error)]
pub enum PrepareError {
    #[error("没有可用提示词")]
    EmptyPrompt,
    #[error("参考图 {index} 的数据不是合法的 data URI：{reason}")]
    BadDataUri { index: usize, reason: String },
}

/// 分镜画面关键帧：栖枢只认 subject / scene / style，关键帧以 `scene` 角色提交，靠标签里的「关键帧」区分。
/// 仅用于旧数据兼容；新数据一律看 [`PreparedReference::storyboard_target`]。
pub fn is_keyframe(label: &str) -> bool {
    label.contains("关键帧")
}

/// 分镜图派生的参考图（不分首帧/关键帧/结束状态）。用于旧数据兼容与排序。
pub fn is_storyboard_image(label: &str) -> bool {
    label.starts_with("分镜画面")
}

/// 把参考图按规则编号并生成引用块。
///
/// 规则：
/// 1. 角色（subject）排前面，其次场景，再次画风，分镜图最后；旧无用途元数据首帧不参与编号。
///    —— 旧仓库里身份图优先、关键帧压尾（`sceneVideoReferenceFiles`），同级按用户 ↑↓ 顺序。
/// 2. 编号从 1 开始，顺序即 `<Picture N>`。
/// 3. 每个角色参考图额外得到一个 `<Subject N>`（角色序号独立连续）。
pub fn number_references(refs: &[RefInput]) -> Result<(Vec<PreparedReference>, Vec<String>), PrepareError> {
    let mut ordered: Vec<&RefInput> = refs
        .iter()
        .filter(|r| r.role != ReferenceRole::StartFrame || r.storyboard_target == Some(StoryboardTarget::Start))
        .collect();
    // 稳定排序：subject(0) → scene(1) → style(2) → 分镜图(3)，同级保持原顺序。
    // 分镜图（首帧/关键帧/结束状态）一律压尾；显式首帧同时走Picture与frames.start（用户223镜验证组合）。
    ordered.sort_by_key(|r| {
        if r.storyboard_target.is_some() || is_storyboard_image(&r.label) || is_keyframe(&r.label) {
            return 3;
        }
        match r.role {
            ReferenceRole::Subject => 0,
            ReferenceRole::Scene => 1,
            ReferenceRole::Style => 2,
            ReferenceRole::StartFrame => 3,
        }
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
            // 实测（老仓库 3 镜 v3）：只挂一张白底标准像的镜头，整段拍成了白底棚拍
            subject_lines.push(format!(
                "<Subject {subject_index}> is the character shown in <Picture {picture_index}>, described as {label}. \
                 <Picture {picture_index}> defines only identity and wardrobe; ignore its plain background and framing.",
                label = r.label
            ));
        }
        prepared.push(PreparedReference {
            picture_index,
            // 用户验证的首帧组合：压尾 Picture 同时进入 frames.start；普通旧首帧仍只走 frames.start。
            role: if r.role == ReferenceRole::StartFrame { ReferenceRole::Scene } else { r.role },
            label: r.label.clone(),
            data_uri: r.data_uri.clone(),
            name: r.name.clone(),
            storyboard_target: r.storyboard_target,
            moment: r.moment.clone(),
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
    let body = name_subjects(&normalize_picture_markers(draft.trim()), prepared);
    if block.is_empty() {
        return body;
    }
    if body.is_empty() {
        return block;
    }
    format!("{block}\n\n{body}")
}

/// 正文里的角色名换成 `<Subject N>`（照旧仓库：除台词外正文不出现角色名）；`<d>…</d>` 里的台词不动。
/// 长名字先换，免得「李小虎」被「小虎」截断。
fn name_subjects(body: &str, prepared: &[PreparedReference]) -> String {
    let mut names: Vec<(&str, usize)> = prepared
        .iter()
        .filter(|r| r.role == ReferenceRole::Subject)
        .enumerate()
        .filter_map(|(i, r)| r.name.as_deref().map(|n| (n, i + 1)))
        .collect();
    if names.is_empty() {
        return body.to_string();
    }
    names.sort_by_key(|(n, _)| std::cmp::Reverse(n.chars().count()));

    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    loop {
        let (plain, spoken) = match rest.find("<d>") {
            Some(i) => match rest[i..].find("</d>") {
                Some(j) => (&rest[..i], Some(&rest[i..i + j + 4])),
                None => (rest, None),
            },
            None => (rest, None),
        };
        // 先换成占位符，避免已换好的 `<Subject 1>` 再被别的名字命中
        let mut text = plain.to_string();
        for (k, (name, _)) in names.iter().enumerate() {
            text = text.replace(name, &format!("\u{0}{k}\u{0}"));
        }
        for (k, (_, n)) in names.iter().enumerate() {
            text = text.replace(&format!("\u{0}{k}\u{0}"), &format!("<Subject {n}>"));
        }
        out.push_str(&text);
        match spoken {
            Some(s) => {
                out.push_str(s);
                rest = &rest[plain.len() + s.len()..];
            }
            None => return out,
        }
    }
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
    fn storyboard_start_is_last_picture_and_explicit_start() {
        let refs = vec![
            RefInput::new(ReferenceRole::StartFrame, "分镜画面首帧", d("S")).with_storyboard(StoryboardTarget::Start, ""),
            RefInput::new(ReferenceRole::Subject, "人物", d("A")),
            RefInput::new(ReferenceRole::Scene, "街道", d("B")),
        ];
        let out = prepare_video("test", &refs).unwrap();
        assert_eq!(out.references.len(), 3);
        assert_eq!(out.references[2].role, ReferenceRole::Scene);
        assert_eq!(out.references[2].picture_index, 3);
        assert_eq!(out.references[2].data_uri, d("S"));
        assert_eq!(out.start_frame, Some(d("S")));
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
    fn 分镜关键帧排在最后() {
        let refs = vec![
            RefInput::new(ReferenceRole::Scene, "分镜关键帧", d("K")),
            RefInput::new(ReferenceRole::Scene, "三马路街面", d("L")),
            RefInput::new(ReferenceRole::Subject, "甲", d("A")),
        ];
        let (prepared, _) = number_references(&refs).unwrap();
        let labels: Vec<&str> = prepared.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, ["甲", "三马路街面", "分镜关键帧"]);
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
    fn 正文角色名换成subject_台词不动() {
        let refs = vec![
            RefInput::new(ReferenceRole::Subject, "李小虎 标准像", d("A")).with_name("李小虎"),
            RefInput::new(ReferenceRole::Subject, "大憨 标准像", d("B")).with_name("大憨"),
            RefInput::new(ReferenceRole::Subject, "手动图", d("C")),
        ];
        let out = prepare_video(
            "大憨走到李小虎身侧。\n大憨 (S1) says: <d>[Chinese] 李小虎，交给大憨。</d>.\n李小虎 (S2) says: <d>[Chinese] 好。</d>.",
            &refs,
        )
        .unwrap();
        let body = out.prompt.split("\n\n").last().unwrap();
        assert_eq!(
            body,
            "<Subject 2>走到<Subject 1>身侧。\n<Subject 2> (S1) says: <d>[Chinese] 李小虎，交给大憨。</d>.\n<Subject 1> (S2) says: <d>[Chinese] 好。</d>."
        );
        // 引用块里的 label 照旧带名字；标准像只管长相，不管背景
        assert!(out.prompt.contains("described as 李小虎 标准像. <Picture 1> defines only identity and wardrobe"));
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
