//! 后台任务 worker：提交云端任务、轮询、下载落盘。
//!
//! 栖枢一条视频要跑 5–10 分钟，所以这里是一个常驻循环：
//!
//! 1. 没有 `provider_job_id` 的候选（刚提交的）：用幂等键提交，拿到 job id。
//! 2. 有 `provider_job_id` 的候选：轮询；完成就下载成片并落盘；失败就记原因。
//!
//! 重启后同一个循环会接着跑（候选表里状态还是 pending/running）。

use std::path::PathBuf;

use qishu_client::{JobState, QishuClient};
use schema::models::CandidateStatus;

use crate::state::AppState;
use crate::utils::{file_to_data_uri, new_id, now_iso};
use crate::EventSink;

/// 轮询有进展时通知前端的事件名。
pub const EVENT_TASK_UPDATE: &str = "task-update";

/// 跑一次 worker 循环。返回本轮处理的动作描述（测试用）。
pub async fn tick(state: &AppState, sink: Option<&dyn EventSink>) -> Vec<String> {
    let mut actions = Vec::new();
    let settings = state.settings_snapshot().await;
    if settings.qishu_api_key.trim().is_empty() {
        return actions;
    }
    let client = match QishuClient::new(&settings.qishu_base_url, &settings.qishu_api_key) {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("创建栖枢客户端失败：{e}");
            return actions;
        }
    };

    let candidates = match state.db.list_active_candidates().await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("读候选失败：{e}");
            return actions;
        }
    };

    for candidate in candidates {
        let Some(job_id) = candidate.provider_job_id.clone() else {
            // 还没提交成功：重试提交（幂等键用候选 id，不会重复建任务）
            match submit_candidate(state, &client, &candidate.id, &candidate.scene_id, candidate.prompt_sent.as_deref())
                .await
            {
                Ok(msg) => actions.push(msg),
                Err(e) => {
                    actions.push(format!("提交失败：{e}"));
                    let _ = state
                        .db
                        .fail_candidate(&candidate.id, &e.to_string(), &now_iso())
                        .await;
                }
            }
            continue;
        };

        match client.poll(&job_id).await {
            Ok(job) => match job.state() {
                JobState::Completed => {
                    let Some(url) = job.output_url().map(|s| s.to_string()) else {
                        actions.push(format!("任务 {job_id} 完成但没有成片地址"));
                        continue;
                    };
                    match download_candidate(state, &client, &candidate.id, &candidate.scene_id, &url)
                        .await
                    {
                        Ok(msg) => actions.push(msg),
                        Err(e) => {
                            actions.push(format!("下载失败：{e}"));
                            let _ = state
                                .db
                                .fail_candidate(&candidate.id, &e.to_string(), &now_iso())
                                .await;
                        }
                    }
                }
                JobState::Failed => {
                    let msg = "云端生成失败";
                    let _ = state.db.fail_candidate(&candidate.id, msg, &now_iso()).await;
                    actions.push(format!("任务 {job_id} 失败"));
                }
                JobState::Cancelled => {
                    let _ = state.db.cancel_candidate(&candidate.id, &now_iso()).await;
                    actions.push(format!("任务 {job_id} 已取消"));
                }
                _ => {
                    // 还在跑
                }
            },
            Err(e) => {
                tracing::warn!("轮询任务 {job_id} 失败：{e}");
                // 轮询失败先不判死，下次再试
            }
        }

        if let Some(sink) = sink {
            sink.emit(
                EVENT_TASK_UPDATE,
                serde_json::json!({ "scene_id": candidate.scene_id }),
            );
        }
    }

    // 分镜画面（生图）走同一套「提交 → 轮询 → 下载」流程
    let images = match state.db.list_active_images().await {
        Ok(i) => i,
        Err(e) => {
            tracing::warn!("读画面列表失败：{e}");
            Vec::new()
        }
    };
    for image in images {
        match tick_image(state, &client, &image.id, &image.scene_id).await {
            Ok(Some(msg)) => actions.push(msg),
            Ok(None) => {}
            Err(e) => {
                actions.push(format!("画面处理失败：{e}"));
                let _ = state.db.fail_image(&image.id, &e.to_string(), &now_iso()).await;
            }
        }
        if let Some(sink) = sink {
            sink.emit(
                EVENT_TASK_UPDATE,
                serde_json::json!({ "scene_id": image.scene_id }),
            );
        }
    }

    // 角色标准像：同一套流程，提示词和尺寸在建记录时就定了
    let portraits = match state.db.list_active_character_images().await {
        Ok(i) => i,
        Err(e) => {
            tracing::warn!("读标准像列表失败：{e}");
            Vec::new()
        }
    };
    for image in portraits {
        match tick_portrait(state, &client, &image).await {
            Ok(Some(msg)) => actions.push(msg),
            Ok(None) => {}
            Err(e) => {
                actions.push(format!("标准像处理失败：{e}"));
                let _ = state.db.fail_character_image(&image.id, &e, &now_iso()).await;
            }
        }
        if let Some(sink) = sink {
            sink.emit(
                EVENT_TASK_UPDATE,
                serde_json::json!({ "character_id": image.character_id }),
            );
        }
    }

    // 场景空镜：同一套流程
    let locations = match state.db.list_active_location_images().await {
        Ok(i) => i,
        Err(e) => {
            tracing::warn!("读场景空镜列表失败：{e}");
            Vec::new()
        }
    };
    for image in locations {
        match tick_location_image(state, &client, &image).await {
            Ok(Some(msg)) => actions.push(msg),
            Ok(None) => {}
            Err(e) => {
                actions.push(format!("场景空镜处理失败：{e}"));
                let _ = state.db.fail_location_image(&image.id, &e, &now_iso()).await;
            }
        }
        if let Some(sink) = sink {
            sink.emit(EVENT_TASK_UPDATE, serde_json::json!({ "location_id": image.location_id }));
        }
    }

    actions
}

/// 推进一张场景空镜。返回 `Ok(None)` 表示还在跑。
async fn tick_location_image(
    state: &AppState,
    client: &QishuClient,
    image: &schema::models::LocationImage,
) -> Result<Option<String>, String> {
    let Some(job_id) = image.provider_job_id.clone() else {
        let request = qishu_client::ImageRequest {
            model: qishu_client::IMAGE_MODEL.to_string(),
            prompt: image.prompt_sent.clone().unwrap_or_default(),
            size: image.size.clone().unwrap_or_else(|| "1344x768".to_string()),
            quality: image.quality.clone().unwrap_or_else(|| "medium".to_string()),
            seed: None,
        };
        if request.prompt.trim().is_empty() {
            return Err("场景空镜提示词为空".into());
        }
        let submission = client.submit_image(&request, Some(&image.id)).await.map_err(|e| e.to_string())?;
        let job_id = submission.job_id().ok_or_else(|| "栖枢没有返回任务 id".to_string())?.to_string();
        state
            .db
            .update_location_image_job(&image.id, &job_id, submission.image_url(), &now_iso())
            .await
            .map_err(|e| e.to_string())?;
        return Ok(Some(format!("场景空镜已提交 {job_id}")));
    };

    let job = client.poll(&job_id).await.map_err(|e| e.to_string())?;
    match job.state() {
        JobState::Completed => {
            let url = image
                .image_url
                .clone()
                .or_else(|| job.output_url().map(|s| s.to_string()))
                .ok_or_else(|| format!("任务 {job_id} 完成但没有图片地址"))?;
            let l = state.db.get_location(&image.location_id).await.map_err(|e| e.to_string())?;
            let path: PathBuf = state
                .data_dir
                .join("projects")
                .join(&l.project_id)
                .join("locations")
                .join(format!("{}.png", image.id));
            if let Err(e) = client.download_image(&url, &path).await {
                if matches!(e, qishu_client::QishuError::ImageNotReady) {
                    return Ok(None);
                }
                return Err(e.to_string());
            }
            let (w, h) = image_size(&path);
            state
                .db
                .complete_location_image(&image.id, &path.to_string_lossy(), w, h, &now_iso())
                .await
                .map_err(|e| e.to_string())?;
            Ok(Some(format!("场景空镜已落盘 {}", path.display())))
        }
        JobState::Failed => Err("云端生成失败".into()),
        JobState::Cancelled => {
            let _ = state.db.cancel_location_image(&image.id, &now_iso()).await;
            Ok(Some(format!("场景空镜任务 {job_id} 已取消")))
        }
        _ => Ok(None),
    }
}

/// 取消一张场景空镜对应的云端任务。
pub async fn cancel_location_image(state: &AppState, image_id: &str) -> Result<(), String> {
    let image = state.db.get_location_image(image_id).await.map_err(|e| e.to_string())?;
    if let Some(job_id) = image.provider_job_id {
        let settings = state.settings_snapshot().await;
        if let Ok(client) = QishuClient::new(&settings.qishu_base_url, &settings.qishu_api_key) {
            let _ = client.cancel(&job_id).await;
        }
    }
    state.db.cancel_location_image(image_id, &now_iso()).await.map_err(|e| e.to_string())
}

/// 推进一张画面：没提交就提交，提交了就轮询，完成了就下载落盘。
///
/// 返回 `Ok(None)` 表示「还在跑，等下一轮」。
async fn tick_image(
    state: &AppState,
    client: &QishuClient,
    image_id: &str,
    scene_id: &str,
) -> Result<Option<String>, String> {
    let image = state.db.get_image(image_id).await.map_err(|e| e.to_string())?;

    let Some(job_id) = image.provider_job_id.clone() else {
        let job_id = submit_image(state, client, image_id, scene_id).await?;
        return Ok(Some(format!("画面已提交 {job_id}")));
    };

    let job = client.poll(&job_id).await.map_err(|e| e.to_string())?;
    match job.state() {
        JobState::Completed => {
            let url = image
                .image_url
                .clone()
                .or_else(|| job.output_url().map(|s| s.to_string()))
                .ok_or_else(|| format!("任务 {job_id} 完成但没有图片地址"))?;
            let msg = download_image(state, client, image_id, scene_id, &url).await?;
            Ok(Some(msg))
        }
        JobState::Failed => {
            state
                .db
                .fail_image(image_id, "云端生成失败", &now_iso())
                .await
                .map_err(|e| e.to_string())?;
            Ok(Some(format!("画面任务 {job_id} 失败")))
        }
        JobState::Cancelled => {
            state
                .db
                .cancel_image(image_id, &now_iso())
                .await
                .map_err(|e| e.to_string())?;
            Ok(Some(format!("画面任务 {job_id} 已取消")))
        }
        _ => Ok(None),
    }
}

/// 推进一张角色标准像。返回 `Ok(None)` 表示还在跑。
async fn tick_portrait(
    state: &AppState,
    client: &QishuClient,
    image: &schema::models::CharacterImage,
) -> Result<Option<String>, String> {
    let Some(job_id) = image.provider_job_id.clone() else {
        let request = qishu_client::ImageRequest {
            model: qishu_client::IMAGE_MODEL.to_string(),
            prompt: image.prompt_sent.clone().unwrap_or_default(),
            size: image.size.clone().unwrap_or_else(|| manju_core::script::PORTRAIT_SIZE.to_string()),
            quality: image.quality.clone().unwrap_or_else(|| "medium".to_string()),
            seed: None,
        };
        if request.prompt.trim().is_empty() {
            return Err("标准像提示词为空".into());
        }
        let submission = client
            .submit_image(&request, Some(&image.id))
            .await
            .map_err(|e| e.to_string())?;
        let job_id = submission
            .job_id()
            .ok_or_else(|| "栖枢没有返回任务 id".to_string())?
            .to_string();
        state
            .db
            .update_character_image_job(&image.id, &job_id, submission.image_url(), &now_iso())
            .await
            .map_err(|e| e.to_string())?;
        return Ok(Some(format!("标准像已提交 {job_id}")));
    };

    let job = client.poll(&job_id).await.map_err(|e| e.to_string())?;
    match job.state() {
        JobState::Completed => {
            let url = image
                .image_url
                .clone()
                .or_else(|| job.output_url().map(|s| s.to_string()))
                .ok_or_else(|| format!("任务 {job_id} 完成但没有图片地址"))?;
            let c = state.db.get_character(&image.character_id).await.map_err(|e| e.to_string())?;
            let path: PathBuf = state
                .data_dir
                .join("projects")
                .join(&c.project_id)
                .join("characters")
                .join(format!("{}.png", image.id));
            // 409（还没好）不判死：下一轮再试
            if let Err(e) = client.download_image(&url, &path).await {
                if matches!(e, qishu_client::QishuError::ImageNotReady) {
                    return Ok(None);
                }
                return Err(e.to_string());
            }
            let (w, h) = image_size(&path);
            state
                .db
                .complete_character_image(&image.id, &path.to_string_lossy(), w, h, &now_iso())
                .await
                .map_err(|e| e.to_string())?;
            Ok(Some(format!("标准像已落盘 {}", path.display())))
        }
        JobState::Failed => Err("云端生成失败".into()),
        JobState::Cancelled => {
            let _ = state.db.cancel_character_image(&image.id, &now_iso()).await;
            Ok(Some(format!("标准像任务 {job_id} 已取消")))
        }
        _ => Ok(None),
    }
}

/// 取消一张标准像对应的云端任务。
pub async fn cancel_portrait(state: &AppState, image_id: &str) -> Result<(), String> {
    let image = state.db.get_character_image(image_id).await.map_err(|e| e.to_string())?;
    if let Some(job_id) = image.provider_job_id {
        let settings = state.settings_snapshot().await;
        if let Ok(client) = QishuClient::new(&settings.qishu_base_url, &settings.qishu_api_key) {
            let _ = client.cancel(&job_id).await;
        }
    }
    state
        .db
        .cancel_character_image(image_id, &now_iso())
        .await
        .map_err(|e| e.to_string())
}

/// 组装栖枢请求；`prompt` 给了就原样用（候选里存的那份），不给就现写。
async fn request_with_prompt(
    state: &AppState,
    scene_id: &str,
    prompt: Option<&str>,
) -> Result<(qishu_client::VideoRequest, String), String> {
    let scene = state.db.get_scene(scene_id).await.map_err(|e| e.to_string())?;
    let refs = state.db.list_references(scene_id).await.map_err(|e| e.to_string())?;
    let project = state
        .db
        .get_project(&scene.project_id)
        .await
        .map_err(|e| e.to_string())?;
    let settings = state.settings_snapshot().await;

    // 组装参考图
    let mut inputs = Vec::new();
    for r in &refs {
        let role = r.role();
        if role == schema::models::ReferenceRole::StartFrame {
            continue; // 首帧走 frames.start
        }
        let data_uri = file_to_data_uri(std::path::Path::new(&r.file_path))?;
        let mut input = manju_core::RefInput::new(role, r.label.clone(), data_uri);
        if let Some(target) = schema::models::StoryboardTarget::parse(&r.storyboard_target) {
            input = input.with_storyboard(target, r.moment.clone());
        }
        // 自动挂的标准像带角色名：正文里的名字会换成 <Subject N>
        if let Some(cid) = &r.character_id {
            if let Ok(c) = state.db.get_character(cid).await {
                input = input.with_name(c.name);
            }
        }
        inputs.push(input);
    }
    // 首帧单独处理（栖枢会把它收成 role: start_frame）
    for r in &refs {
        if r.role() == schema::models::ReferenceRole::StartFrame {
            let data_uri = file_to_data_uri(std::path::Path::new(&r.file_path))?;
            let mut input = manju_core::RefInput::new(
                schema::models::ReferenceRole::StartFrame,
                r.label.clone(),
                data_uri,
            );
            if let Some(target) = schema::models::StoryboardTarget::parse(&r.storyboard_target) {
                input = input.with_storyboard(target, r.moment.clone());
            }
            inputs.push(input);
        }
    }

    let mut prepared = match prompt {
        Some(p) => {
            let (references, _) = manju_core::number_references(&inputs).map_err(|e| e.to_string())?;
            manju_core::PreparedVideo { prompt: p.to_string(), references, start_frame: None }
        }
        // 手写了英文执行稿：逐字提交（只补参考图引用块），不再过 H3 编写器
        None if !scene.prompt_en.trim().is_empty() => {
            manju_core::prepare_video(&scene.prompt_en, &inputs).map_err(|e| e.to_string())?
        }
        None => {
            let (references, _) = manju_core::number_references(&inputs).map_err(|e| e.to_string())?;
            let prompt = write_h3_prompt(state, &scene, &references).await?;
            manju_core::PreparedVideo { prompt, references, start_frame: None }
        }
    };
    prepared.start_frame = inputs
        .iter()
        .find(|r| r.role == schema::models::ReferenceRole::StartFrame)
        .map(|r| r.data_uri.clone());
    let request = manju_core::to_qishu_request(
        &prepared,
        &settings.video_resolution,
        &project.aspect_ratio,
        scene.duration_secs.clamp(4, 15) as u32,
        settings.video_generate_audio,
    );
    Ok((request, prepared.prompt))
}

/// 组装一个分镜的栖枢请求（不提交）。没有手写英文稿时调文本模型写 H3 提示词，返回的第二项就是它。
pub async fn build_request(
    state: &AppState,
    scene_id: &str,
) -> Result<(qishu_client::VideoRequest, String), String> {
    request_with_prompt(state, scene_id, None).await
}

/// 中文分镜 → H3 英文提示词。出镜、发声却没挂标准像的角色（比如群众）交代给编写器别写中文名。
async fn write_h3_prompt(
    state: &AppState,
    scene: &schema::models::Scene,
    references: &[manju_core::PreparedReference],
) -> Result<String, String> {
    let dialogues: Vec<manju_core::script::Dialogue> =
        serde_json::from_str(&scene.dialogues_json).unwrap_or_default();
    let has_ref = |n: &str| references.iter().any(|r| r.name.as_deref() == Some(n));
    let mut unreferenced: Vec<String> = Vec::new();
    let mut visible: Vec<String> = Vec::new();
    for sc in state.db.list_scene_characters(&scene.id).await.map_err(|e| e.to_string())? {
        if sc.kind == "mentioned" {
            continue;
        }
        if let Ok(c) = state.db.get_character(&sc.character_id).await {
            if sc.kind == "visible" {
                visible.push(c.name.clone());
            }
            unreferenced.push(c.name);
        }
    }
    unreferenced.extend(dialogues.iter().map(|d| d.character.trim().to_string()));
    let mut names: Vec<String> = Vec::new();
    for n in unreferenced {
        if !n.is_empty() && !has_ref(&n) && !manju_core::h3::is_narrator(&n) && !names.contains(&n) {
            names.push(n);
        }
    }
    let style = crate::drama::visual_style(state, &scene.project_id).await;
    let h3 = manju_core::h3::H3Scene {
        title: &scene.title,
        content: &scene.prompt_zh,
        location: &scene.location,
        duration_secs: scene.duration_secs,
        style: &style,
        dialogues: &dialogues,
        references,
        unreferenced: &names,
        visible: &visible,
        blocking: "",
    };
    crate::drama::write_video_prompt(state, &h3).await
}

/// 提交一个分镜的视频生成。
///
/// 幂等键用候选 id，所以「提交时网络断了，重试」不会重复建任务、不会重复扣费。
/// 提示词用候选落库时那份（`prompt_sent`），不重新调文本模型：重写一次结果会变，也多花一次钱。
pub async fn submit_candidate(
    state: &AppState,
    client: &QishuClient,
    candidate_id: &str,
    scene_id: &str,
    prompt_sent: Option<&str>,
) -> Result<String, String> {
    let prompt = prompt_sent.filter(|p| !p.trim().is_empty());
    let (request, _) = request_with_prompt(state, scene_id, prompt).await?;
    let job_id = client
        .submit(&request, Some(candidate_id))
        .await
        .map_err(|e| e.to_string())?;
    state
        .db
        .update_candidate_job(candidate_id, &job_id, &now_iso())
        .await
        .map_err(|e| e.to_string())?;
    state
        .db
        .update_scene_status(scene_id, "running", &now_iso())
        .await
        .map_err(|e| e.to_string())?;
    Ok(format!("已提交 {job_id}"))
}

/// 下载成片并落盘，顺带记录时长与音轨。
async fn download_candidate(
    state: &AppState,
    client: &QishuClient,
    candidate_id: &str,
    scene_id: &str,
    url: &str,
) -> Result<String, String> {
    let scene = state.db.get_scene(scene_id).await.map_err(|e| e.to_string())?;
    let project = state
        .db
        .get_project(&scene.project_id)
        .await
        .map_err(|e| e.to_string())?;
    let dir = state
        .data_dir
        .join("projects")
        .join(&project.id)
        .join("videos");
    let path: PathBuf = dir.join(format!("{candidate_id}.mp4"));
    client.download(url, &path).await.map_err(|e| e.to_string())?;

    let (duration, width, height, has_audio) = match manju_core::probe(&path) {
        Ok(info) => (info.duration, info.width as i64, info.height as i64, info.has_audio),
        Err(e) => {
            tracing::warn!("探测成片失败：{e}");
            (0.0, 0, 0, false)
        }
    };
    state
        .db
        .complete_candidate(
            candidate_id,
            &path.to_string_lossy(),
            duration,
            has_audio,
            width,
            height,
            &now_iso(),
        )
        .await
        .map_err(|e| e.to_string())?;
    state
        .db
        .update_scene_status(scene_id, "ready", &now_iso())
        .await
        .map_err(|e| e.to_string())?;
    Ok(format!("成片已落盘 {}", path.display()))
}

// ---------------- 分镜画面（生图） ----------------

/// 组装一个分镜的栖枢生图请求（不提交）。
///
/// 文生图模型是中文友好的，所以用中文提示词；英文执行稿是给视频模型用的。
pub async fn build_image_request(
    state: &AppState,
    scene_id: &str,
) -> Result<(qishu_client::ImageRequest, String), String> {
    let scene = state.db.get_scene(scene_id).await.map_err(|e| e.to_string())?;
    let project = state
        .db
        .get_project(&scene.project_id)
        .await
        .map_err(|e| e.to_string())?;
    let settings = state.settings_snapshot().await;

    // 用途变更后不能把旧首帧提示词冒充尾帧/关键帧，后端同样拦截。
    if scene.storyboard_target != scene.image_prompt_target
        || scene.storyboard_moment != scene.image_prompt_moment {
        return Err("分镜画面用途已改变，请先重新生成画面提示词".into());
    }
    // 剧本产出的静态画面提示词优先；视频提示词描述的是动作，给文生图次之
    let mut prompt = scene.image_prompt.trim().to_string();
    if prompt.is_empty() {
        prompt = scene.prompt_zh.trim().to_string();
    }
    if prompt.is_empty() {
        prompt = scene.prompt_en.trim().to_string();
    }
    if prompt.is_empty() {
        return Err("分镜还没有提示词，先填中文提示词".into());
    }

    // 旧仓库 `buildQwenSceneExecutionPrompt`：压缩到 1400 字；画面里没人时加零人物约束
    let names: Vec<String> = state
        .db
        .list_characters(&scene.project_id)
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|c| c.name)
        .collect();
    let has_visible = state
        .db
        .list_scene_characters(scene_id)
        .await
        .map_err(|e| e.to_string())?
        .iter()
        .any(|c| c.kind == "visible");
    let prompt = manju_core::keyframe::execution_prompt(&prompt, &names, has_visible);
    let mut request = manju_core::to_qishu_image_request(
        &prompt,
        &project.aspect_ratio,
        &settings.image_quality,
    );
    request.size = manju_core::keyframe::keyframe_size(&project.aspect_ratio).to_string();
    let sent = request.prompt.clone();
    Ok((request, sent))
}

/// 提交一个分镜的画面生成。幂等键用画面 id，重试不会重复建任务。
pub async fn submit_image(
    state: &AppState,
    client: &QishuClient,
    image_id: &str,
    scene_id: &str,
) -> Result<String, String> {
    let (request, _) = build_image_request(state, scene_id).await?;
    let submission = client
        .submit_image(&request, Some(image_id))
        .await
        .map_err(|e| e.to_string())?;
    let job_id = submission
        .job_id()
        .ok_or_else(|| "栖枢没有返回任务 id".to_string())?
        .to_string();
    state
        .db
        .update_image_job(
            image_id,
            &job_id,
            submission.image_url(),
            &now_iso(),
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(job_id)
}

/// 下载画面并落盘。
///
/// 实测：图片生成期间 GET 图片地址返回 409，那表示「还没好」，不是失败，
/// 所以这里直接返回错误让上层保持 running，下一轮再试。
async fn download_image(
    state: &AppState,
    client: &QishuClient,
    image_id: &str,
    scene_id: &str,
    url: &str,
) -> Result<String, String> {
    let scene = state.db.get_scene(scene_id).await.map_err(|e| e.to_string())?;
    let project = state
        .db
        .get_project(&scene.project_id)
        .await
        .map_err(|e| e.to_string())?;
    let dir = state
        .data_dir
        .join("projects")
        .join(&project.id)
        .join("images");
    let path: PathBuf = dir.join(format!("{image_id}.png"));
    client
        .download_image(url, &path)
        .await
        .map_err(|e| e.to_string())?;

    let (width, height) = image_size(&path);
    state
        .db
        .complete_image(
            image_id,
            &path.to_string_lossy(),
            width,
            height,
            &now_iso(),
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(format!("画面已落盘 {}", path.display()))
}

/// 读 PNG 尺寸。读不出来就按 0 记，不影响主流程。
fn image_size(path: &std::path::Path) -> (i64, i64) {
    let Ok(bytes) = std::fs::read(path) else {
        return (0, 0);
    };
    if bytes.len() < 24 || &bytes[1..4] != b"PNG" {
        return (0, 0);
    }
    // PNG 的 IHDR：宽高在第 16–24 字节，大端 u32
    let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    (w as i64, h as i64)
}

/// 造一个画面记录（提交前先落库，方便界面显示「排队中」）。
pub async fn create_pending_image(
    state: &AppState,
    scene_id: &str,
    prompt_sent: &str,
    size: &str,
    quality: &str,
) -> Result<String, String> {
    let scene = state.db.get_scene(scene_id).await.map_err(|e| e.to_string())?;
    let id = new_id();
    state
        .db
        .create_image(
            &id,
            scene_id,
            "qishu",
            prompt_sent,
            &scene.storyboard_target,
            &scene.storyboard_moment,
            size,
            quality,
            &now_iso(),
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(id)
}

/// 取消一张画面对应的云端任务。
pub async fn cancel_image(state: &AppState, image_id: &str) -> Result<(), String> {
    let image = state.db.get_image(image_id).await.map_err(|e| e.to_string())?;
    if let Some(job_id) = image.provider_job_id {
        let settings = state.settings_snapshot().await;
        if let Ok(client) = QishuClient::new(&settings.qishu_base_url, &settings.qishu_api_key) {
            let _ = client.cancel(&job_id).await;
        }
    }
    state
        .db
        .cancel_image(image_id, &now_iso())
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// 把一张已完成的画面加成该分镜的参考图，这样它就能喂给视频生成。
///
/// 角色是 `scene`，标签「分镜画面关键帧」，排在其它参考图后面；
/// 具体编号由 `manju_core::number_references` 在提交前统一排。
pub async fn use_image_as_reference(
    state: &AppState,
    image_id: &str,
) -> Result<schema::models::SceneReference, String> {
    let image = state.db.get_image(image_id).await.map_err(|e| e.to_string())?;
    let path = image
        .file_path
        .clone()
        .ok_or_else(|| "这张画面还没生成完".to_string())?;
    if !std::path::Path::new(&path).exists() {
        return Err(format!("画面文件不存在：{path}"));
    }
    let target = image
        .storyboard_target()
        .ok_or_else(|| "这张画面没有有效的分镜目标，不能用于视频".to_string())?;
    let moment = target.normalize_moment(&image.moment)?;
    let role = if target == schema::models::StoryboardTarget::Start { "start_frame" } else { "scene" };
    let label = format!("分镜画面{}", target.label());
    let ref_row = state
        .db
        .set_storyboard_reference(
            &crate::utils::new_id(),
            &image.scene_id,
            role,
            &path,
            &label,
            target.as_str(),
            &moment,
            &crate::utils::now_iso(),
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(ref_row)
}

/// 常驻循环。
///
/// 这是一个 async fn，**由调用方 spawn**（桌面壳用 `tauri::async_runtime::spawn`）。
/// 服务层不自己调 `tokio::spawn`：那样必须在 tokio runtime 上下文里调用，
/// 而 Tauri 的 `setup` 回调不在 runtime 里，会直接 panic。
pub async fn run_forever(state: AppState, sink: std::sync::Arc<dyn EventSink>) {
    loop {
        let interval = {
            let s = state.settings.read().await;
            s.poll_interval_secs.clamp(1, 60) as u64
        };
        tokio::time::sleep(std::time::Duration::from_secs(interval)).await;
        let _ = tick(&state, Some(sink.as_ref())).await;
    }
}

/// 取消一个候选对应的云端任务。
pub async fn cancel_candidate(state: &AppState, candidate_id: &str) -> Result<(), String> {
    let candidate = state.db.get_candidate(candidate_id).await.map_err(|e| e.to_string())?;
    if let Some(job_id) = candidate.provider_job_id {
        let settings = state.settings_snapshot().await;
        if let Ok(client) = QishuClient::new(&settings.qishu_base_url, &settings.qishu_api_key) {
            let _ = client.cancel(&job_id).await;
        }
    }
    state
        .db
        .cancel_candidate(candidate_id, &now_iso())
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// 造一个候选记录（提交前先落库，方便界面显示「排队中」）。
pub async fn create_pending_candidate(
    state: &AppState,
    scene_id: &str,
    prompt_sent: &str,
) -> Result<String, String> {
    let id = new_id();
    state
        .db
        .create_candidate(&id, scene_id, "qishu", None, prompt_sent, &now_iso())
        .await
        .map_err(|e| e.to_string())?;
    state
        .db
        .update_scene_status(scene_id, "queued", &now_iso())
        .await
        .map_err(|e| e.to_string())?;
    Ok(id)
}

/// 候选状态的中文说法，给界面用。
pub fn status_label(status: CandidateStatus) -> &'static str {
    match status {
        CandidateStatus::Pending => "排队中",
        CandidateStatus::Running => "生成中",
        CandidateStatus::Completed => "已完成",
        CandidateStatus::Failed => "失败",
        CandidateStatus::Cancelled => "已取消",
    }
}
