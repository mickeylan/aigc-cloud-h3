//! 场景（地点）空镜参考图：照旧仓库 `asset_service.go` 的 `buildAssetPrompt` 场景分支和
//! `project_service.go` 的 `styleDescriptor` 原文移植。道具分支、可读文字和巨构场景本仓库没有，不搬。

/// 旧仓库 `styleDescriptor`：把画风转成强约束描述，保证真人风格不被稀释成动漫/插画。
pub fn style_descriptor(style: &str) -> String {
    let s = style.trim();
    if s.is_empty() {
        return String::new();
    }
    let lower = s.to_lowercase();
    let has = |k: &str| lower.contains(k);
    if has("真人") || has("写实") || has("real") {
        "超写实真人照片风格：真实摄影质感、自然皮肤纹理与光影、人物与场景均为真实照片，严禁任何动漫/卡通/插画/绘画风格".into()
    } else if has("国漫") {
        "国漫插画风格：国风动漫插画质感、线条与色彩统一、角色为动漫形象，严禁真实照片风格".into()
    } else if has("日漫") {
        "日式动漫风格：日式动画插画质感、大眼睛角色、统一线条与上色，严禁真实照片风格".into()
    } else if has("韩漫") {
        "韩漫风格：精致唯美漫画插画、柔和光感、统一画风，严禁真实照片风格".into()
    } else if has("3d") || has("三维") {
        "3D动画电影风格：皮克斯式三维渲染质感、柔和光影、统一材质，严禁真实照片与二维插画风格".into()
    } else if has("水墨") {
        "中国水墨画风格：写意山水笔触、墨色晕染、留白构图，严禁写实照片风格".into()
    } else if has("像素") {
        "像素复古游戏风格：8-bit 像素块质感、统一调色板，严禁写实照片风格".into()
    } else if has("赛博") || has("cyber") {
        "赛博朋克风格：霓虹灯光、未来都市、高对比色调，画面为数字插画质感，严禁真实照片风格".into()
    } else {
        format!("全片统一采用「{s}」画风：所有角色、场景、光影严格保持该风格一致，严禁混入其他画风")
    }
}

/// 场景空镜提示词（旧仓库 `buildAssetPrompt` 场景分支）。
pub fn location_prompt(name: &str, description: &str, style: &str) -> String {
    let mut parts = vec!["【主体类型硬约束】这是无人物的环境场景空镜，人物数量必须为零".to_string()];
    let desc = style_descriptor(style);
    if !desc.is_empty() {
        parts.push(desc);
    }
    parts.push(format!("场景「{}」", name.trim()));
    if !description.trim().is_empty() {
        parts.push(format!("环境外观必须精确遵守：{}", description.trim()));
    }
    // 本仓库没有可读文字字段，按旧仓库无文字时的结尾
    parts.push("场景空镜参考图，全景构图，无人物，环境陈设与光影氛围完整清晰，高质量，禁止人物、水印和拼图，禁止文字".into());
    parts.join("，")
}

/// 旧仓库 `assetImageSize` 的场景尺寸：跟随项目画幅。
pub fn location_image_size(aspect_ratio: &str) -> &'static str {
    match aspect_ratio.trim() {
        "9:16" => "768x1344",
        "1:1" => "1024x1024",
        _ => "1344x768",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 场景空镜提示词是旧仓库原文() {
        let p = location_prompt("三马路街面", "九十年代老街，砖墙", "真人写实风格，90年代");
        assert_eq!(
            p,
            "【主体类型硬约束】这是无人物的环境场景空镜，人物数量必须为零，超写实真人照片风格：真实摄影质感、自然皮肤纹理与光影、人物与场景均为真实照片，严禁任何动漫/卡通/插画/绘画风格，场景「三马路街面」，环境外观必须精确遵守：九十年代老街，砖墙，场景空镜参考图，全景构图，无人物，环境陈设与光影氛围完整清晰，高质量，禁止人物、水印和拼图，禁止文字"
        );
        assert!(location_prompt("x", "", "").starts_with("【主体类型硬约束】这是无人物的环境场景空镜，人物数量必须为零，场景「x」，场景空镜参考图"));
    }

    #[test]
    fn 画风描述按关键词选() {
        assert!(style_descriptor("国漫古风").starts_with("国漫插画风格"));
        assert!(style_descriptor("Cyber city").starts_with("赛博朋克风格"));
        assert_eq!(style_descriptor("油画"), "全片统一采用「油画」画风：所有角色、场景、光影严格保持该风格一致，严禁混入其他画风");
        assert_eq!(style_descriptor("  "), "");
        assert_eq!(location_image_size("16:9"), "1344x768");
        assert_eq!(location_image_size("9:16"), "768x1344");
    }
}
