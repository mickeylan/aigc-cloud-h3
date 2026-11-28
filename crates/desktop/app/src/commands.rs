//! Tauri 命令：前端能调的都在这里。

use manju_service::state::{AppState, Settings};
use manju_service::utils::{new_id, now_iso};
use manju_service::worker;
use schema::models::{Project, Scene, SceneImage, SceneReference, Task, VideoCandidate};
use serde::{Deserialize, Serialize};
use tauri::State;

/// 给前端看的设置（Key 打码）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SettingsView {
    pub qishu_base_url: String,
    pub qishu_api_key_masked: String,
    pub video_resolution: String,
    pub video_generate_audio: bool,
    pub video_concurrency: i64,
    pub poll_interval_secs: i64,
    pub image_quality: String,
}

impl SettingsView {
    fn from_settings(s: &Settings) -> Self {
        Self {
            qishu_base_url: s.qishu_base_url.clone(),
            qishu_api_key_masked: s.masked_key(),
            video_resolution: s.video_resolution.clone(),
            video_generate_audio: s.video_generate_audio,
            video_concurrency: s.video_concurrency,
            poll_interval_secs: s.poll_interval_secs,
            image_quality: s.image_quality.clone(),
        }
    }
}

/// 前端保存设置时传的（Key 传空表示不改，传带 **** 的也按不改处理）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SettingsInput {
    pub qishu_base_url: String,
    pub qishu_api_key: String,
    pub video_resolution: String,
    pub video_generate_audio: bool,
    pub video_concurrency: i64,
    pub poll_interval_secs: i64,
    pub image_quality: String,
}

#[tauri::command]
pub async fn get_settings(state: State<'_, AppState>) -> Result<SettingsView, String> {
    Ok(SettingsView::from_settings(&state.settings_snapshot().await))
}

#[tauri::command]
pub async fn save_settings(
    state: State<'_, AppState>,
    settings: SettingsInput,
) -> Result<SettingsView, String> {
    let mut current = state.settings_snapshot().await;

    let base_url = settings.qishu_base_url.trim();
    current.qishu_base_url = if base_url.is_empty() {
        qishu_client::DEFAULT_BASE_URL.to_string()
    } else {
        base_url.trim_end_matches('/').to_string()
    };

    let new_key = settings.qishu_api_key.trim();
    if !new_key.is_empty() && !new_key.contains("****") {
        current.qishu_api_key = new_key.to_string();
    }

    if !settings.video_resolution.is_empty() {
        current.video_resolution = settings.video_resolution.clone();
    }
    current.video_generate_audio = settings.video_generate_audio;
    current.video_concurrency = settings.video_concurrency.clamp(1, 8);
    current.poll_interval_secs = settings.poll_interval_secs.clamp(1, 60);
    // 画质写错就沿用旧的，不要静默改成非法值
    if qishu_client::IMAGE_QUALITIES.contains(&settings.image_quality.as_str()) {
        current.image_quality = settings.image_quality.clone();
    }

    // 落库（Key 只在本机数据库里）
    state
        .db
        .set_setting("qishu_base_url", &current.qishu_base_url)
        .await
        .map_err(|e| e.to_string())?;
    state
        .db
        .set_setting("qishu_api_key", &current.qishu_api_key)
        .await
        .map_err(|e| e.to_string())?;
    state
        .db
        .set_setting("video_resolution", &current.video_resolution)
        .await
        .map_err(|e| e.to_string())?;
    state
        .db
        .set_setting("video_generate_audio", &current.video_generate_audio.to_string())
        .await
        .map_err(|e| e.to_string())?;
    state
        .db
        .set_setting("video_concurrency", &current.video_concurrency.to_string())
        .await
        .map_err(|e| e.to_string())?;
    state
        .db
        .set_setting("poll_interval_secs", &current.poll_interval_secs.to_string())
        .await
        .map_err(|e| e.to_string())?;
    state
        .db
        .set_setting("image_quality", &current.image_quality)
        .await
        .map_err(|e| e.to_string())?;

    *state.settings.write().await = current.clone();
    Ok(SettingsView::from_settings(&current))
}

// ---------- 项目 ----------

#[tauri::command]
pub async fn list_projects(state: State<'_, AppState>) -> Result<Vec<Project>, String> {
    state.db.list_projects().await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn create_project(
    state: State<'_, AppState>,
    title: String,
    aspect_ratio: String,
) -> Result<Project, String> {
    let ratio = if aspect_ratio.is_empty() { "9:16".to_string() } else { aspect_ratio };
    if !qishu_client::request::ASPECT_RATIOS.contains(&ratio.as_str()) {
        return Err(format!(
            "画幅必须是 {} 之一",
            qishu_client::request::ASPECT_RATIOS.join(" / ")
        ));
    }
    let id = new_id();
    state
        .db
        .create_project(&id, &title, &ratio, &now_iso())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn delete_project(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.db.delete_project(&id).await.map_err(|e| e.to_string())
}

// ---------- 分镜 ----------

#[tauri::command]
pub async fn list_scenes(state: State<'_, AppState>, project_id: String) -> Result<Vec<Scene>, String> {
    state.db.list_scenes(&project_id).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn create_scene(
    state: State<'_, AppState>,
    project_id: String,
    title: String,
    prompt_zh: String,
    duration_secs: i64,
) -> Result<Scene, String> {
    let existing = state.db.list_scenes(&project_id).await.map_err(|e| e.to_string())?;
    let ord = existing.len() as i64;
    let id = new_id();
    state
        .db
        .create_scene(
            &id,
            &project_id,
            1,
            ord,
            &title,
            &prompt_zh,
            duration_secs.clamp(4, 15),
            &now_iso(),
        )
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn update_scene(
    state: State<'_, AppState>,
    id: String,
    prompt_zh: String,
    prompt_en: String,
    duration_secs: i64,
) -> Result<Scene, String> {
    state
        .db
        .update_scene_prompts(
            &id,
            &prompt_zh,
            &prompt_en,
            duration_secs.clamp(4, 15),
            &now_iso(),
        )
        .await
        .map_err(|e| e.to_string())?;
    state.db.get_scene(&id).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn delete_scene(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.db.delete_scene(&id).await.map_err(|e| e.to_string())
}

// ---------- 参考图 ----------

#[tauri::command]
pub async fn list_references(
    state: State<'_, AppState>,
    scene_id: String,
) -> Result<Vec<SceneReference>, String> {
    state.db.list_references(&scene_id).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn add_reference(
    state: State<'_, AppState>,
    scene_id: String,
    role: String,
    file_path: String,
    label: String,
) -> Result<SceneReference, String> {
    let path = std::path::Path::new(&file_path);
    if !path.exists() {
        return Err(format!("文件不存在：{file_path}"));
    }
    // 角色认不出来要报错，不能静默当成 subject —— 那会让 `<Picture N>` 编号错位
    let role = schema::models::ReferenceRole::parse(&role).ok_or_else(|| {
        "参考图角色必须是 subject / scene / style / start_frame 之一".to_string()
    })?;
    let id = new_id();
    state
        .db
        .add_reference(
            &id,
            &scene_id,
            role.as_str(),
            &file_path,
            &label,
            &now_iso(),
        )
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn remove_reference(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.db.remove_reference(&id).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn reorder_references(
    state: State<'_, AppState>,
    scene_id: String,
    ids: Vec<String>,
) -> Result<Vec<SceneReference>, String> {
    state
        .db
        .reorder_references(&scene_id, &ids)
        .await
        .map_err(|e| e.to_string())?;
    state.db.list_references(&scene_id).await.map_err(|e| e.to_string())
}

// ---------- 生成 ----------

/// 提交生成后返回的东西。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GenerateResult {
    pub candidate_id: String,
    pub prompt_sent: String,
    /// 客户端预估的等待时间（分钟），栖枢实测 5–10 分钟。
    pub estimated_minutes: u32,
}

#[tauri::command]
pub async fn generate_scene_video(
    state: State<'_, AppState>,
    scene_id: String,
) -> Result<GenerateResult, String> {
    let settings = state.settings_snapshot().await;
    if settings.qishu_api_key.trim().is_empty() {
        return Err("还没填栖枢 API Key，先去设置里填".into());
    }
    let (request, prompt) = worker::build_request(&state, &scene_id).await?;
    request.validate().map_err(|e| e.to_string())?;

    let candidate_id = worker::create_pending_candidate(&state, &scene_id, &prompt).await?;
    Ok(GenerateResult {
        candidate_id,
        prompt_sent: prompt,
        estimated_minutes: 10,
    })
}

#[tauri::command]
pub async fn list_candidates(
    state: State<'_, AppState>,
    scene_id: String,
) -> Result<Vec<VideoCandidate>, String> {
    state.db.list_candidates(&scene_id).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn select_candidate(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.db.select_candidate(&id, &now_iso()).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn cancel_candidate(state: State<'_, AppState>, id: String) -> Result<(), String> {
    worker::cancel_candidate(&state, &id).await
}

#[tauri::command]
pub async fn list_tasks(state: State<'_, AppState>) -> Result<Vec<Task>, String> {
    state.db.list_tasks(50).await.map_err(|e| e.to_string())
}

// ---------- 分镜画面（生图） ----------

/// 提交生图后返回的东西。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GenerateImageResult {
    pub image_id: String,
    pub prompt_sent: String,
    pub size: String,
    pub quality: String,
    /// 客户端预估的等待时间（分钟）。实测 1024x1024 low 约 2.5 分钟。
    pub estimated_minutes: u32,
}

#[tauri::command]
pub async fn generate_scene_image(
    state: State<'_, AppState>,
    scene_id: String,
) -> Result<GenerateImageResult, String> {
    let settings = state.settings_snapshot().await;
    if settings.qishu_api_key.trim().is_empty() {
        return Err("还没填栖枢 API Key，先去设置里填".into());
    }
    let (request, prompt) = worker::build_image_request(&state, &scene_id).await?;
    request.validate().map_err(|e| e.to_string())?;

    let image_id = worker::create_pending_image(
        &state,
        &scene_id,
        &prompt,
        &request.size,
        &request.quality,
    )
    .await?;
    Ok(GenerateImageResult {
        image_id,
        prompt_sent: prompt,
        size: request.size,
        quality: request.quality,
        estimated_minutes: 3,
    })
}

#[tauri::command]
pub async fn list_scene_images(
    state: State<'_, AppState>,
    scene_id: String,
) -> Result<Vec<SceneImage>, String> {
    state.db.list_images(&scene_id).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn select_scene_image(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.db.select_image(&id, &now_iso()).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn cancel_scene_image(state: State<'_, AppState>, id: String) -> Result<(), String> {
    worker::cancel_image(&state, &id).await
}

/// 把选定的画面加成该分镜的参考图（这样它就能喂给视频生成）。
#[tauri::command]
pub async fn use_scene_image_as_reference(
    state: State<'_, AppState>,
    id: String,
) -> Result<SceneReference, String> {
    worker::use_image_as_reference(&state, &id).await
}

// ---------- 合成 ----------

#[tauri::command]
pub async fn merge_project(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<String, String> {
    let project = state.db.get_project(&project_id).await.map_err(|e| e.to_string())?;
    let scenes = state.db.list_scenes(&project_id).await.map_err(|e| e.to_string())?;

    let mut clips = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    for scene in scenes {
        let Some(candidate_id) = scene.selected_candidate_id.clone() else {
            missing.push(scene.title.clone());
            continue;
        };
        let candidate = state
            .db
            .get_candidate(&candidate_id)
            .await
            .map_err(|e| e.to_string())?;
        let Some(path) = candidate.file_path.clone() else {
            missing.push(scene.title.clone());
            continue;
        };
        let info = manju_core::probe(std::path::Path::new(&path)).map_err(|e| e.to_string())?;
        clips.push(info);
    }
    if !missing.is_empty() {
        return Err(format!(
            "这些分镜还没有选定的成片：{}",
            missing.join("、")
        ));
    }
    if clips.is_empty() {
        return Err("项目里没有分镜".into());
    }

    let dir = state
        .data_dir
        .join("projects")
        .join(&project.id)
        .join("final");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let out = dir.join(format!("{}.mp4", project.title.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_")));
    let info = manju_core::merge(&clips, &out).map_err(|e| e.to_string())?;
    Ok(format!(
        "{}（{} 秒）",
        info.path.to_string_lossy(),
        info.duration.round()
    ))
}

/// 在文件管理器里打开某个路径。
#[tauri::command]
pub async fn reveal_path(app: tauri::AppHandle, path: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let p = std::path::PathBuf::from(&path);
    if !p.exists() {
        return Err(format!("路径不存在：{path}"));
    }
    app.opener()
        .reveal_item_in_dir(&p)
        .map_err(|e| e.to_string())
}
