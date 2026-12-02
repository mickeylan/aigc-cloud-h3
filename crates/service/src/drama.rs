//! 剧本链路：创作方案 → 分集剧本 → 分镜，角色档案与标准像。
//!
//! 调文本模型的操作要跑几十秒到几分钟，所以每个操作拆成两步：
//!
//! - `begin_*`：校验、拒绝重复触发、把状态置 `generating`，立即返回；
//! - `run_*`：真正调模型并落库，**不返回错误**，失败写进该行的 `status/error`。
//!
//! 桌面壳先 `begin_*`，再用 `tauri::async_runtime::spawn` 跑 `run_*`；
//! 应用重启时残留的 `generating` 由 `Db::fail_interrupted_generations` 标成失败。
//!
//! 标准像生图复用栖枢图片链路，提交 / 轮询 / 落盘在 `worker::tick` 里。

use chat_client::{ChatClient, ChatRequest};
use manju_core::h3::{self, H3Scene};
use manju_core::script::{self as ms, PlanEpisode, PlanInput, ProfileResult, ScriptError};
use schema::models::{Character, SceneDraft, SceneImage, StoryboardTarget};

use crate::state::AppState;
use crate::utils::{new_id, now_iso};

/// 语法修复最多几次（旧仓库同为 2）。
const MAX_REPAIRS: u32 = 2;

fn text_client(settings: &crate::Settings) -> Result<ChatClient, String> {
    ChatClient::new(&settings.text_base_url, &settings.text_api_key, chat_client::DEFAULT_TIMEOUT_SECS)
        .map_err(|e| e.to_string())
}

/// 调模型并解析。语法错误最多让模型修 2 次；缺内容（`Incomplete`）直接报错，修语法没用。
///
/// 返回解析结果和最终能解析的那份原文。
async fn chat_json<T>(
    client: &ChatClient,
    model: &str,
    system: String,
    user: String,
    parse: impl Fn(&str) -> Result<T, ScriptError>,
) -> Result<(T, String), String> {
    let mut raw = client
        .chat(&ChatRequest::new(model, system, user))
        .await
        .map_err(|e| e.to_string())?;
    let mut attempt = 0;
    loop {
        match parse(&raw) {
            Ok(v) => return Ok((v, raw)),
            Err(ScriptError::BadJson(err)) if attempt < MAX_REPAIRS => {
                attempt += 1;
                tracing::warn!("模型输出不是合法 JSON，第 {attempt} 次修复：{err}");
                raw = client
                    .chat(&ChatRequest::new(model, ms::repair_system_prompt(attempt, &err), raw))
                    .await
                    .map_err(|e| e.to_string())?;
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}

// ---------------- 创作方案 ----------------

/// 开始生成创作方案。正在生成时拒绝。
pub async fn begin_plan(state: &AppState, project_id: &str, input: &PlanInput) -> Result<(), String> {
    input.validate().map_err(|e| e.to_string())?;
    state.db.get_project(project_id).await.map_err(|e| e.to_string())?;
    if let Some(plan) = state.db.get_plan(project_id).await.map_err(|e| e.to_string())? {
        if plan.status == "generating" {
            return Err("创作方案正在生成，请稍候".into());
        }
    }
    let now = now_iso();
    let input_json = serde_json::to_string(input).map_err(|e| e.to_string())?;
    state.db.set_plan_input(project_id, &input_json, &now).await.map_err(|e| e.to_string())?;
    state
        .db
        .set_plan_status(project_id, "generating", None, &now)
        .await
        .map_err(|e| e.to_string())
}

/// 生成创作方案并落库：方案 JSON、分集梗概、角色草稿。
pub async fn run_plan(state: &AppState, project_id: &str, input: &PlanInput) {
    if let Err(e) = generate_plan(state, project_id, input).await {
        let _ = state.db.set_plan_status(project_id, "failed", Some(&e), &now_iso()).await;
    }
}

async fn generate_plan(state: &AppState, project_id: &str, input: &PlanInput) -> Result<(), String> {
    let settings = state.settings_snapshot().await;
    let client = text_client(&settings)?;
    let (plan, raw) = chat_json(
        &client,
        &settings.text_model,
        ms::plan_system_prompt(),
        ms::plan_user_prompt(input),
        ms::parse_plan,
    )
    .await?;
    let plan_json = ms::normalize_plan_json(&raw).map_err(|e| e.to_string())?;

    let now = now_iso();
    let default_secs = if input.episode_seconds > 0 { input.episode_seconds } else { ms::DEFAULT_EPISODE_SECONDS };
    let mut max_n = 0;
    for ep in &plan.episodes {
        let secs = if ep.target_duration > 0.0 { ep.target_duration.round() as i64 } else { default_secs };
        let scenes = if ep.target_scenes > 0 { ep.target_scenes } else { ms::DEFAULT_EPISODE_SCENES };
        state
            .db
            .upsert_episode(&new_id(), project_id, ep.n, &ep.title, &ep.brief, &ep.hook, secs, scenes, &now)
            .await
            .map_err(|e| e.to_string())?;
        max_n = max_n.max(ep.n);
    }
    state.db.delete_episodes_after(project_id, max_n).await.map_err(|e| e.to_string())?;

    // 方案里的角色建成草稿；已有同名角色不覆盖（用户可能改过档案）
    for c in &plan.characters {
        if state.db.find_character_by_name(project_id, &c.name).await.map_err(|e| e.to_string())?.is_some() {
            continue;
        }
        let draft = Character {
            id: new_id(),
            project_id: project_id.to_string(),
            name: c.name.clone(),
            role: c.role.clone(),
            appearance: first_non_empty(&c.appearance, &c.trait_),
            personality: c.personality.clone(),
            background: c.background.clone(),
            relationships: c.relationships.clone(),
            emotions: c.emotions.clone(),
            habits: c.habits.clone(),
            wardrobe_detail: first_non_empty(&c.wardrobe_detail, &c.style),
            lighting_mood: c.lighting_mood.clone(),
            color_palette: c.color_palette.clone(),
            profile_status: "draft".into(),
            ..Default::default()
        };
        state.db.create_character(&draft, &now).await.map_err(|e| e.to_string())?;
    }

    state.db.set_plan_json(project_id, &plan_json, &now).await.map_err(|e| e.to_string())
}

fn first_non_empty(a: &str, b: &str) -> String {
    if a.trim().is_empty() { b.trim().to_string() } else { a.trim().to_string() }
}

// ---------------- 分集剧本 ----------------

/// 开始生成一集剧本。方案没就绪或这一集正在生成时拒绝。
///
/// 生成成功会**整集替换**该集分镜（旧视频 / 画面随级联删除），前端调用前要让用户确认。
pub async fn begin_episode(state: &AppState, episode_id: &str) -> Result<(), String> {
    let episode = state.db.get_episode(episode_id).await.map_err(|e| e.to_string())?;
    if episode.status == "generating" {
        return Err(format!("第 {} 集正在生成，请稍候", episode.n));
    }
    let plan = state.db.get_plan(&episode.project_id).await.map_err(|e| e.to_string())?;
    if !plan.is_some_and(|p| p.status == "ready" && !p.plan_json.trim().is_empty()) {
        return Err("请先生成创作方案".into());
    }
    state
        .db
        .set_episode_status(episode_id, "generating", None, &now_iso())
        .await
        .map_err(|e| e.to_string())
}

pub async fn run_episode(state: &AppState, episode_id: &str) {
    if let Err(e) = generate_episode(state, episode_id).await {
        let _ = state.db.set_episode_status(episode_id, "failed", Some(&e), &now_iso()).await;
    }
}

async fn generate_episode(state: &AppState, episode_id: &str) -> Result<(), String> {
    let episode = state.db.get_episode(episode_id).await.map_err(|e| e.to_string())?;
    let project_id = episode.project_id.clone();
    let plan = state
        .db
        .get_plan(&project_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "请先生成创作方案".to_string())?;
    let previous = state
        .db
        .list_episodes(&project_id)
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|e| e.n == episode.n - 1)
        .map(|e| e.script_text)
        .unwrap_or_default();
    let plan_episode = PlanEpisode {
        n: episode.n,
        title: episode.title.clone(),
        brief: episode.brief.clone(),
        hook: episode.hook.clone(),
        ..Default::default()
    };

    let settings = state.settings_snapshot().await;
    let client = text_client(&settings)?;
    let (script, _) = chat_json(
        &client,
        &settings.text_model,
        ms::script_system_prompt(episode.target_duration, episode.target_scenes),
        ms::script_user_prompt(&plan.plan_json, &plan_episode, &previous),
        ms::parse_script,
    )
    .await?;

    let now = now_iso();
    // 群体角色（群众、路人…）：正文泛指人群却没进出镜名单的镜也算它出镜，好挂上群像
    let mut groups: Vec<String> = state
        .db
        .list_characters(&project_id)
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|c| c.name)
        .filter(|n| ms::is_group_name(n))
        .collect();
    for (name, _) in script.scenes.iter().flat_map(ms::scene_cast) {
        if ms::is_group_name(&name) && !groups.contains(&name) {
            groups.push(name);
        }
    }
    let mut drafts = Vec::with_capacity(script.scenes.len());
    for s in &script.scenes {
        let mut cast = Vec::new();
        let mut names = ms::scene_cast(s);
        let listed: Vec<String> = names.iter().map(|(n, _)| n.clone()).collect();
        names.extend(ms::implied_groups(&s.content, &listed, &groups).into_iter().map(|n| (n, "visible")));
        for (name, kind) in names {
            let id = match state.db.find_character_by_name(&project_id, &name).await.map_err(|e| e.to_string())? {
                Some(c) => c.id,
                // 画面里出现但方案没有的人：建草稿角色，否则没法挂标准像
                None if kind == "visible" => {
                    let c = Character {
                        id: new_id(),
                        project_id: project_id.clone(),
                        name: name.clone(),
                        profile_status: "draft".into(),
                        ..Default::default()
                    };
                    state.db.create_character(&c, &now).await.map_err(|e| e.to_string())?.id
                }
                None => continue,
            };
            cast.push((id, kind.to_string()));
        }
        drafts.push(SceneDraft {
            id: new_id(),
            title: s.title.trim().to_string(),
            // 存剧本原文：提交视频前再由 H3 编写器编译成英文（`write_video_prompt`），台词在 dialogues_json
            prompt_zh: s.content.trim().to_string(),
            image_prompt: s.image_prompt.trim().to_string(),
            duration_secs: s.duration_secs(),
            location: s.location.trim().to_string(),
            props_json: serde_json::to_string(&ms::dedup_names(&s.props)).map_err(|e| e.to_string())?,
            dialogues_json: serde_json::to_string(&s.dialogues).map_err(|e| e.to_string())?,
            cast,
        });
    }
    state
        .db
        .replace_episode_scenes(episode_id, &script.script, &script.visual_bible, &drafts, &now)
        .await
        .map_err(|e| e.to_string())?;

    // 新分镜没有自动参考图：把已选定的标准像重新挂上
    for c in state.db.list_characters(&project_id).await.map_err(|e| e.to_string())? {
        if c.selected_image_id.is_some() {
            sync_portrait(state, &c.id).await?;
        }
    }
    // 场景空镜同理；新分镜里的地点名也顺手建上
    for l in sync_locations(state, &project_id).await? {
        if l.selected_image_id.is_some() {
            sync_location(state, &l.id).await?;
        }
    }
    Ok(())
}

// ---------------- 视频提示词 ----------------

/// 调一次文本模型。实测 MiniMax 偶发「Internal server error. Please retry」/ 响应体解码失败：这类错误重试 2 次。
async fn ask(client: &ChatClient, model: &str, stage: &str, system: &str, user: String) -> Result<String, String> {
    let req = ChatRequest::new(model, system, user);
    let mut tries = 0;
    loop {
        match client.chat(&req).await {
            Ok(raw) => return Ok(raw),
            Err(e) if tries < 2 => {
                tries += 1;
                tracing::warn!("{stage}调用失败，第 {tries} 次重试：{e}");
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// 把一镜中文分镜编译成 H3 六段式英文提示词，照旧仓库「重新生成视频提示词」这条链：
///
/// 1. 站位分析（失败不挡，旧仓库没存站位时也照常写）；
/// 2. 编写器写英文镜头稿和 `[[Dn]]` 占位符；校验不过就带着问题清单改，最多 2 次。
///    还不过直接报错：旧仓库会退回中文正文，但中文正文正是视频把叙述当台词念出来的原因，宁可不花这笔视频钱；
/// 3. 占位符不齐或全挤在镜尾时，台词规划器定位置，2 次不合格报错（旧仓库 502）；
/// 4. 组装六段式；
/// 5. 导演简报改写 summary、追加 retention，失败保持原样。
pub async fn write_video_prompt(state: &AppState, scene: &H3Scene<'_>) -> Result<String, String> {
    let settings = state.settings_snapshot().await;
    if settings.text_api_key.trim().is_empty() {
        return Err("还没填文本模型 API Key：视频提示词要用它把分镜编译成 H3 英文稿".into());
    }
    let client = text_client(&settings)?;
    let model = settings.text_model.as_str();

    let blocking_json = if scene.visible.is_empty() {
        String::new()
    } else {
        let user = h3::blocking::user_prompt(scene.title, scene.content, scene.visible, scene.location);
        match ask(&client, model, "站位分析", &h3::blocking::system_prompt(), user).await.and_then(|raw| h3::blocking::parse(&raw)) {
            Ok(json) => json,
            Err(e) => {
                tracing::warn!("站位分析失败，不带站位继续：{e}");
                String::new()
            }
        }
    };
    let scene = &H3Scene { blocking: &blocking_json, ..scene.clone() };

    // 初稿和修复共用同一场景类型，避免动作场景在修复时又退回文戏。
    let writer_system = h3::system_prompt_for_scene(scene);
    let writer = |user: String| ask(&client, model, "H3 编写器", &writer_system, user);
    let mut draft = h3::clean_draft(&writer(h3::user_prompt(scene)).await?);
    // 正常切镜不减：记住目前见过的最多切镜数，修复稿只能持平、不能减少。
    let mut shots_floor = h3::shot_count(&draft);
    let mut attempt = 0;
    loop {
        let mut issues = h3::draft_issues(&draft, scene);
        if issues.is_empty() {
            if let Some(reduction) = h3::shot_reduction(shots_floor, &draft) {
                issues.push(reduction);
            }
        }
        if issues.is_empty() {
            break;
        }
        if attempt >= MAX_REPAIRS {
            // 带上最后一稿：不然只看到问题清单，没法判断是提示词还是校验的问题
            let tail: String = draft.chars().take(1500).collect();
            return Err(format!("H3 视频提示词修了 {MAX_REPAIRS} 次仍不合格：{}\n最后一稿：\n{tail}", issues.join("；")));
        }
        attempt += 1;
        shots_floor = shots_floor.max(h3::shot_count(&draft));
        tracing::warn!("H3 编写器稿不合格，第 {attempt} 次修复：{}", issues.join("；"));
        draft = h3::clean_draft(&writer(h3::repair_prompt(scene, &draft, &issues)).await?);
    }

    // 旧剧情锚点只用于校验，不能泄漏给台词规划器、导演简报或视频模型。
    let draft = h3::strip_plot_anchors(&draft);
    let body = match h3::place_markers(&draft, scene) {
        h3::Placed::Done(body) => body,
        h3::Placed::NeedPlan { visual, known } => {
            let mut last_error: Option<String> = None;
            let mut placed = None;
            for _ in 0..2 {
                let user = h3::placement_request(scene, &visual, &known, last_error.as_deref());
                let raw = ask(&client, model, "台词规划", h3::placement_system_prompt(), user).await?;
                match h3::apply_plan(&raw, scene, &visual, &known) {
                    Ok(body) => {
                        placed = Some(body);
                        break;
                    }
                    Err(e) => {
                        tracing::warn!("台词规划不合格：{e}");
                        last_error = Some(e);
                    }
                }
            }
            placed.ok_or_else(|| format!("H3 台词规划 2 次都不合格：{}", last_error.unwrap_or_default()))?
        }
    };
    let prompt = h3::six_sections(&body, scene)?;

    let Some(user) = h3::brief::user_prompt(&prompt, scene.duration()) else {
        return Ok(prompt);
    };
    match ask(&client, model, "导演简报", h3::brief::system_prompt(), user).await {
        Ok(raw) => Ok(h3::brief::apply(&prompt, &raw).unwrap_or_else(|| {
            tracing::warn!("导演简报不合格，用模板摘要");
            prompt
        })),
        Err(e) => {
            tracing::warn!("导演简报失败，用模板摘要：{e}");
            Ok(prompt)
        }
    }
}

// ---------------- 角色档案 ----------------

pub async fn begin_profile(state: &AppState, character_id: &str) -> Result<(), String> {
    let c = state.db.get_character(character_id).await.map_err(|e| e.to_string())?;
    if c.status == "generating" {
        return Err(format!("「{}」的档案正在生成，请稍候", c.name));
    }
    state
        .db
        .set_character_status(character_id, "generating", None, &now_iso())
        .await
        .map_err(|e| e.to_string())
}

/// 生成角色档案。结果是草稿（`draft`），用户审核通过后才能生标准像。
pub async fn run_profile(state: &AppState, character_id: &str) {
    let result = generate_profile(state, character_id).await;
    let (status, err) = match &result {
        Ok(()) => ("idle", None),
        Err(e) => ("failed", Some(e.as_str())),
    };
    let _ = state.db.set_character_status(character_id, status, err, &now_iso()).await;
}

async fn generate_profile(state: &AppState, character_id: &str) -> Result<(), String> {
    let c = state.db.get_character(character_id).await.map_err(|e| e.to_string())?;
    let plan_json = state
        .db
        .get_plan(&c.project_id)
        .await
        .map_err(|e| e.to_string())?
        .map(|p| p.plan_json)
        .unwrap_or_default();
    let existing = ProfileResult {
        name: c.name.clone(),
        role: c.role.clone(),
        gender: c.gender.clone(),
        appearance: c.appearance.clone(),
        personality: c.personality.clone(),
        background: c.background.clone(),
        relationships: c.relationships.clone(),
        wardrobe_detail: c.wardrobe_detail.clone(),
        ..Default::default()
    };
    let settings = state.settings_snapshot().await;
    let client = text_client(&settings)?;
    let (p, _) = chat_json(
        &client,
        &settings.text_model,
        ms::PROFILE_SYSTEM_PROMPT.to_string(),
        ms::profile_user_prompt(&existing, &plan_json),
        ms::parse_profile,
    )
    .await?;

    let style = visual_style(state, &c.project_id).await;
    let mut updated = Character {
        role: p.role,
        gender: p.gender,
        appearance: p.appearance,
        personality: p.personality,
        background: p.background,
        relationships: p.relationships,
        emotions: p.emotions,
        habits: p.habits,
        wardrobe_detail: p.wardrobe_detail,
        lighting_mood: p.lighting_mood,
        color_palette: p.color_palette,
        profile_status: "draft".into(),
        ..c
    };
    // 拼不出来（比如性别没写明）就留空，等用户补全后再拼
    updated.reference_prompt =
        ms::character_prompt(&updated.name, &updated.gender, &updated.appearance, &updated.wardrobe_detail, &style)
            .unwrap_or_default();
    state.db.update_character_profile(&updated, &now_iso()).await.map_err(|e| e.to_string())
}

/// 全片画风：取第一份非空的 visual_bible。
pub(crate) async fn visual_style(state: &AppState, project_id: &str) -> String {
    state
        .db
        .list_episodes(project_id)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|e| e.visual_bible)
        .find(|v| !v.trim().is_empty())
        .unwrap_or_default()
}

/// 按当前档案拼标准像提示词（不落库，给前端「重新拼装」用）。
pub async fn build_reference_prompt(state: &AppState, character_id: &str) -> Result<String, String> {
    let c = state.db.get_character(character_id).await.map_err(|e| e.to_string())?;
    let style = visual_style(state, &c.project_id).await;
    ms::character_prompt(&c.name, &c.gender, &c.appearance, &c.wardrobe_detail, &style).map_err(|e| e.to_string())
}

/// 自动挂到分镜上的角色图叫什么：群体角色是群像，其余是标准像。
pub fn portrait_label(name: &str) -> String {
    if ms::is_group_name(name) {
        format!("{name} 群像")
    } else {
        format!("{name} 标准像")
    }
}

// ---------------- 标准像 ----------------

/// 建一条标准像生图记录，由 worker 提交。档案必须已审核通过。
pub async fn generate_portrait(state: &AppState, character_id: &str) -> Result<String, String> {
    let c = state.db.get_character(character_id).await.map_err(|e| e.to_string())?;
    if c.profile_status != "approved" {
        return Err(format!("「{}」的档案还没审核通过，不能生成标准像", c.name));
    }
    let prompt = if c.reference_prompt.trim().is_empty() {
        build_reference_prompt(state, character_id).await?
    } else {
        c.reference_prompt.trim().to_string()
    };
    let quality = state.settings_snapshot().await.image_quality;
    let size = if ms::is_group_name(&c.name) { ms::GROUP_SIZE } else { ms::PORTRAIT_SIZE };
    let id = new_id();
    state
        .db
        .create_character_image(&id, character_id, "qishu", &prompt, size, &quality, &now_iso())
        .await
        .map_err(|e| e.to_string())?;
    Ok(id)
}

/// 选定一张标准像，并自动挂到该角色可见的每一镜。返回受影响的分镜 id。
pub async fn select_portrait(state: &AppState, image_id: &str) -> Result<Vec<String>, String> {
    let image = state.db.get_character_image(image_id).await.map_err(|e| e.to_string())?;
    match image.file_path.as_deref() {
        Some(p) if std::path::Path::new(p).exists() => {}
        Some(p) => return Err(format!("标准像文件不存在：{p}")),
        None => return Err("这张标准像还没生成完".into()),
    }
    state.db.select_character_image(image_id, &now_iso()).await.map_err(|e| e.to_string())?;
    sync_portrait(state, &image.character_id).await
}

/// 把角色当前选定的标准像同步到它可见的分镜；没有选定就撤掉自动参考图。
pub async fn sync_portrait(state: &AppState, character_id: &str) -> Result<Vec<String>, String> {
    let c = state.db.get_character(character_id).await.map_err(|e| e.to_string())?;
    let path = match &c.selected_image_id {
        Some(id) => state.db.get_character_image(id).await.ok().and_then(|i| i.file_path),
        None => None,
    };
    state
        .db
        .sync_character_references(character_id, path.as_deref(), &portrait_label(&c.name), &now_iso())
        .await
        .map_err(|e| e.to_string())
}

// ---------------- 场景（地点）空镜 ----------------

/// 把创作方案里的 `locations` 同步进地点表（同名只补空描述），再补上分镜里出现但方案没写的地点名。
pub async fn sync_locations(state: &AppState, project_id: &str) -> Result<Vec<schema::models::Location>, String> {
    let now = now_iso();
    if let Some(plan) = state.db.get_plan(project_id).await.map_err(|e| e.to_string())? {
        if let Ok(p) = serde_json::from_str::<ms::Plan>(&plan.plan_json) {
            for l in p.locations.iter().filter(|l| !l.name.trim().is_empty()) {
                state
                    .db
                    .upsert_location(project_id, l.name.trim(), l.description.trim(), &now)
                    .await
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    let mut names: Vec<String> = Vec::new();
    for s in state.db.list_scenes(project_id).await.map_err(|e| e.to_string())? {
        let name = s.location.trim().to_string();
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    let known: Vec<String> = state.db.list_locations(project_id).await.map_err(|e| e.to_string())?.into_iter().map(|l| l.name).collect();
    for name in names.iter().filter(|n| !known.contains(n)) {
        state.db.upsert_location(project_id, name, "", &now).await.map_err(|e| e.to_string())?;
    }
    state.db.list_locations(project_id).await.map_err(|e| e.to_string())
}

/// 建一条场景空镜生图记录（旧仓库 `buildAssetPrompt` 场景分支），由 worker 提交。可多次生成，人工选定一张。
pub async fn generate_location_image(state: &AppState, location_id: &str) -> Result<String, String> {
    let l = state.db.get_location(location_id).await.map_err(|e| e.to_string())?;
    let project = state.db.get_project(&l.project_id).await.map_err(|e| e.to_string())?;
    let style = visual_style(state, &l.project_id).await;
    let prompt = manju_core::asset::location_prompt(&l.name, &l.description, &style);
    let quality = state.settings_snapshot().await.image_quality;
    let id = new_id();
    state
        .db
        .create_location_image(
            &id,
            location_id,
            "qishu",
            &prompt,
            manju_core::asset::location_image_size(&project.aspect_ratio),
            &quality,
            &now_iso(),
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(id)
}

/// 选定一张空镜，并自动挂到同名地点的每一镜。返回受影响的分镜 id。
pub async fn select_location_image(state: &AppState, image_id: &str) -> Result<Vec<String>, String> {
    let image = state.db.get_location_image(image_id).await.map_err(|e| e.to_string())?;
    match image.file_path.as_deref() {
        Some(p) if std::path::Path::new(p).exists() => {}
        Some(p) => return Err(format!("空镜文件不存在：{p}")),
        None => return Err("这张空镜还没生成完".into()),
    }
    state.db.select_location_image(image_id, &now_iso()).await.map_err(|e| e.to_string())?;
    sync_location(state, &image.location_id).await
}

/// 把地点当前选定的空镜同步到同名分镜；没有选定就撤掉自动参考图。
pub async fn sync_location(state: &AppState, location_id: &str) -> Result<Vec<String>, String> {
    let l = state.db.get_location(location_id).await.map_err(|e| e.to_string())?;
    let path = match &l.selected_image_id {
        Some(id) => state.db.get_location_image(id).await.ok().and_then(|i| i.file_path),
        None => None,
    };
    state.db.sync_location_references(location_id, path.as_deref(), &now_iso()).await.map_err(|e| e.to_string())
}

// ---------------- 分镜关键帧（纯文生图） ----------------

/// 上传图片的体积上限。超了当场拒绝：拖到提交视频时才失败要等好几分钟。
const MAX_IMPORT_BYTES: usize = 32 * 1024 * 1024;

/// 把用户本地图片导入成一张分镜画面候选（`provider = "import"`）。
///
/// 与生图候选同构：只在 `scene_images` 里多一条 `completed` 记录，
/// 选定和「分镜图用于视频」仍走既有接口——这里不自动选定、不自动挂参考图、不提交视频。
///
/// 格式按**内容**嗅探（PNG / JPEG / WebP），落盘用嗅探出的扩展名：
/// 扩展名决定将来 `data_uri` 的 MIME，抄用户文件名会标错类型。
/// 源文件只读；拷贝到 `projects/<project_id>/images/<uuid>.<ext>`，不覆盖任何已有文件。
pub async fn import_scene_image(
    state: &AppState,
    scene_id: &str,
    source_path: &str,
) -> Result<SceneImage, String> {
    let source = std::path::Path::new(source_path);
    if !source.is_file() {
        return Err(format!("文件不存在：{source_path}"));
    }
    let bytes = std::fs::read(source).map_err(|e| format!("读不到文件 {source_path}：{e}"))?;
    import_scene_image_bytes(state, scene_id, &bytes).await
}

/// 接收本地画布/3D渲染的导出图片；仍由用户预览后手动选定和用于视频。
pub async fn import_scene_image_bytes(state: &AppState, scene_id: &str, bytes: &[u8]) -> Result<SceneImage, String> {
    let scene = state.db.get_scene(scene_id).await.map_err(|e| e.to_string())?;
    let project = state.db.get_project(&scene.project_id).await.map_err(|e| e.to_string())?;
    if bytes.is_empty() { return Err("图片是空的".into()); }
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(format!(
            "图片超过 {} MB，先压缩再传",
            MAX_IMPORT_BYTES / (1024 * 1024)
        ));
    }
    let sniffed = manju_core::image::sniff(&bytes)?;

    let dir = state.data_dir.join("projects").join(&project.id).join("images");
    std::fs::create_dir_all(&dir).map_err(|e| format!("建目录失败 {}：{e}", dir.display()))?;
    let id = new_id();
    let dest = dir.join(format!("{id}.{}", sniffed.ext));
    // 先写临时名再 rename：写一半失败不会留下半张图，也不会碰到已有文件
    let tmp = dir.join(format!("{id}.{}.part", sniffed.ext));
    std::fs::write(&tmp, &bytes).map_err(|e| format!("写入失败 {}：{e}", tmp.display()))?;
    if let Err(e) = std::fs::rename(&tmp, &dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("落盘失败 {}：{e}", dest.display()));
    }

    match state
        .db
        .import_image(
            &id,
            scene_id,
            "import",
            &dest.to_string_lossy(),
            &scene.storyboard_target,
            &scene.storyboard_moment,
            sniffed.width,
            sniffed.height,
            &now_iso(),
        )
        .await
    {
        Ok(row) => Ok(row),
        Err(e) => {
            // 写库失败就把副本删掉，别留孤儿文件
            let _ = std::fs::remove_file(&dest);
            Err(e.to_string())
        }
    }
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct VideoFrameInfo {
    pub duration_secs: f64,
    pub fps: Option<f64>,
}

fn parse_rate(value: &str) -> Option<f64> {
    let (n, d) = value.split_once('/')?;
    let rate = n.parse::<f64>().ok()? / d.parse::<f64>().ok()?;
    (rate.is_finite() && rate > 0.0).then_some(rate)
}

fn probe_frame_info(path: &std::path::Path) -> Result<VideoFrameInfo, String> {
    let output = std::process::Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=avg_frame_rate,r_frame_rate:format=duration", "-of", "json"])
        .arg(path).output().map_err(|_| "找不到 ffprobe，请确认已安装 ffmpeg 并在 PATH 中".to_string())?;
    if !output.status.success() {
        return Err(format!("ffprobe 读取视频失败：{}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).map_err(|e| format!("ffprobe 输出无法解析：{e}"))?;
    let duration_secs = value["format"]["duration"].as_str().and_then(|v| v.parse().ok())
        .filter(|v: &f64| v.is_finite() && *v > 0.0).ok_or("视频没有有效时长")?;
    let stream = value["streams"].as_array().and_then(|v| v.first()).ok_or("视频没有画面流")?;
    let fps = stream["avg_frame_rate"].as_str().and_then(parse_rate)
        .or_else(|| stream["r_frame_rate"].as_str().and_then(parse_rate));
    Ok(VideoFrameInfo { duration_secs, fps })
}

fn completed_candidate_path(candidate: &schema::models::VideoCandidate) -> Result<&std::path::Path, String> {
    if candidate.status != "completed" { return Err("只有已完成的视频候选可以抽帧".into()); }
    let path = std::path::Path::new(candidate.file_path.as_deref().ok_or("视频候选没有本地文件")?);
    if !path.is_file() { return Err(format!("视频文件不存在：{}", path.display())); }
    Ok(path)
}

pub async fn video_frame_info(state: &AppState, candidate_id: &str) -> Result<VideoFrameInfo, String> {
    let candidate = state.db.get_candidate(candidate_id).await.map_err(|e| e.to_string())?;
    probe_frame_info(completed_candidate_path(&candidate)?)
}

/// 抽取原始分辨率 PNG，落成未选定、未用于视频的画面候选。
pub async fn extract_video_frame(
    state: &AppState, candidate_id: &str, time_secs: f64, target: &str, moment: &str,
) -> Result<SceneImage, String> {
    if !time_secs.is_finite() || time_secs < 0.0 { return Err("抽帧时间必须是非负有限数字".into()); }
    let target = StoryboardTarget::parse(target).ok_or("未知分镜画面用途")?;
    let moment = target.normalize_moment(moment)?;
    let candidate = state.db.get_candidate(candidate_id).await.map_err(|e| e.to_string())?;
    let source = completed_candidate_path(&candidate)?;
    let info = probe_frame_info(source)?;
    if time_secs > info.duration_secs { return Err(format!("抽帧时间 {:.3}s 超过视频时长 {:.3}s", time_secs, info.duration_secs)); }
    let scene = state.db.get_scene(&candidate.scene_id).await.map_err(|e| e.to_string())?;
    let project = state.db.get_project(&scene.project_id).await.map_err(|e| e.to_string())?;
    let dir = state.data_dir.join("projects").join(&project.id).join("images");
    std::fs::create_dir_all(&dir).map_err(|e| format!("建目录失败 {}：{e}", dir.display()))?;
    let id = new_id();
    let dest = dir.join(format!("{id}.png"));
    let output = std::process::Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-ss", &format!("{time_secs:.9}"), "-i"]).arg(source)
        .args(["-frames:v", "1", "-c:v", "png"]).arg(&dest).output()
        .map_err(|_| "找不到 ffmpeg，请确认已安装并在 PATH 中".to_string())?;
    if !output.status.success() || !dest.is_file() {
        let _ = std::fs::remove_file(&dest);
        return Err(format!("ffmpeg 抽帧失败：{}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    let bytes = std::fs::read(&dest).map_err(|e| format!("读取抽帧结果失败：{e}"))?;
    let sniffed = match manju_core::image::sniff(&bytes) {
        Ok(v) if v.ext == "png" => v,
        Ok(_) => { let _ = std::fs::remove_file(&dest); return Err("ffmpeg 抽帧结果不是 PNG".into()); }
        Err(e) => { let _ = std::fs::remove_file(&dest); return Err(e); }
    };
    match state.db.import_image(&id, &candidate.scene_id, "video_frame", &dest.to_string_lossy(), target.as_str(), &moment, sniffed.width, sniffed.height, &now_iso()).await {
        Ok(row) => Ok(row),
        Err(e) => { let _ = std::fs::remove_file(&dest); Err(e.to_string()) }
    }
}

/// AI 重新设计分镜画面提示词（旧仓库 `redesignQwenSceneImagePrompt`，无参考图分支），写回 `scenes.image_prompt`。
///
/// 静止首帧规则拒绝时带着原因重写一次，两次都不合格报错（旧仓库同）。
pub async fn redesign_scene_image_prompt(state: &AppState, scene_id: &str) -> Result<String, String> {
    let scene = state.db.get_scene(scene_id).await.map_err(|e| e.to_string())?;
    redesign_scene_image_prompt_for_target(state, scene_id, &scene.storyboard_target, &scene.storyboard_moment).await
}

/// 按指定目标瞬间重新设计画面提示词。目标参数在任何模型调用前严格校验。
pub async fn redesign_scene_image_prompt_for_target(
    state: &AppState,
    scene_id: &str,
    target: &str,
    moment: &str,
) -> Result<String, String> {
    let target = StoryboardTarget::parse(target).ok_or_else(|| "无效的分镜目标，只能是 start、keyframe 或 end".to_string())?;
    let moment = target.normalize_moment(moment)?;
    let scene = state.db.get_scene(scene_id).await.map_err(|e| e.to_string())?;
    let settings = state.settings_snapshot().await;
    if settings.text_api_key.trim().is_empty() {
        return Err("还没填文本模型 API Key：AI 设计画面提示词要用它".into());
    }
    let project = state.db.get_project(&scene.project_id).await.map_err(|e| e.to_string())?;
    let plan = state.db.get_plan(&scene.project_id).await.map_err(|e| e.to_string())?;
    let genre = plan
        .as_ref()
        .and_then(|p| serde_json::from_str::<PlanInput>(&p.input_json).ok())
        .map(|i| i.genre)
        .unwrap_or_default();
    let plan_props = plan
        .as_ref()
        .and_then(|p| serde_json::from_str::<ms::Plan>(&p.plan_json).ok())
        .map(|p| p.props)
        .unwrap_or_default();
    let style = visual_style(state, &scene.project_id).await;
    let props: Vec<String> = serde_json::from_str(&scene.props_json).unwrap_or_default();

    // 旧仓库 `sceneMatchedAssets`：本镜地点在前，道具在后
    let mut assets = Vec::new();
    let location = scene.location.trim();
    if !location.is_empty() {
        if let Some(l) = state.db.list_locations(&scene.project_id).await.map_err(|e| e.to_string())?.into_iter().find(|l| l.name == location) {
            assets.push(("场景".to_string(), l.name, l.description));
        }
    }
    for name in &props {
        if let Some(p) = plan_props.iter().find(|p| p.name.trim() == name.trim()) {
            assets.push(("道具".to_string(), p.name.trim().to_string(), p.description.clone()));
        }
    }
    let has_characters = state
        .db
        .list_scene_characters(scene_id)
        .await
        .map_err(|e| e.to_string())?
        .iter()
        .any(|c| c.kind == "visible");

    let input = manju_core::keyframe::KeyframeScene {
        genre: &genre,
        style: &style,
        location,
        props: &props,
        content: &scene.prompt_zh,
        has_characters,
        aspect_ratio: &project.aspect_ratio,
        assets: &assets,
    };
    let (system, user) = manju_core::keyframe::target_prompts(&input, target.as_str(), &moment)?;
    let client = text_client(&settings)?;
    let mut attempt_user = user.clone();
    let mut last = String::new();
    for _ in 0..2 {
        let raw = ask(&client, &settings.text_model, "画面提示词设计", &system, attempt_user).await?;
        match manju_core::keyframe::finish(&raw) {
            Ok(prompt) => {
                state
                    .db
                    .update_scene_image_prompt(scene_id, &prompt, target.as_str(), &moment, &now_iso())
                    .await
                    .map_err(|e| e.to_string())?;
                return Ok(prompt);
            }
            Err(issue) => {
                tracing::warn!("画面提示词被静止首帧规则拒绝：{issue}");
                attempt_user = manju_core::keyframe::retry_prompt(&user, &issue);
                last = issue;
            }
        }
    }
    Err(format!("画面提示词不符合静止首帧规则：{last}"))
}
