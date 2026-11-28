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
use manju_core::script::{self as ms, PlanEpisode, PlanInput, ProfileResult, ScriptError};
use schema::models::{Character, SceneDraft};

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
    let mut drafts = Vec::with_capacity(script.scenes.len());
    for s in &script.scenes {
        let mut cast = Vec::new();
        for (name, kind) in ms::scene_cast(s) {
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
            // 台词逐字拼进视频提示词，靠视频自带音轨出声
            prompt_zh: ms::video_prompt(&s.content, &s.dialogues),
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
    Ok(())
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
        ms::reference_prompt(&updated.gender, &updated.appearance, &updated.wardrobe_detail, &style).unwrap_or_default();
    state.db.update_character_profile(&updated, &now_iso()).await.map_err(|e| e.to_string())
}

/// 全片画风：取第一份非空的 visual_bible。
async fn visual_style(state: &AppState, project_id: &str) -> String {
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
    ms::reference_prompt(&c.gender, &c.appearance, &c.wardrobe_detail, &style).map_err(|e| e.to_string())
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
    let id = new_id();
    state
        .db
        .create_character_image(&id, character_id, "qishu", &prompt, ms::PORTRAIT_SIZE, &quality, &now_iso())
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
        .sync_character_references(character_id, path.as_deref(), &format!("{} 标准像", c.name), &now_iso())
        .await
        .map_err(|e| e.to_string())
}
