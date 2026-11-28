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
            match submit_candidate(state, &client, &candidate.id, &candidate.scene_id).await {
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

    actions
}

/// 组装一个分镜的栖枢请求（不提交）。
pub async fn build_request(
    state: &AppState,
    scene_id: &str,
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
        inputs.push(manju_core::RefInput::new(role, r.label.clone(), data_uri));
    }
    // 首帧单独处理（栖枢会把它收成 role: start_frame）
    for r in &refs {
        if r.role() == schema::models::ReferenceRole::StartFrame {
            let data_uri = file_to_data_uri(std::path::Path::new(&r.file_path))?;
            inputs.push(manju_core::RefInput::new(
                schema::models::ReferenceRole::StartFrame,
                r.label.clone(),
                data_uri,
            ));
        }
    }

    let draft = if scene.prompt_en.trim().is_empty() {
        scene.prompt_zh.clone()
    } else {
        scene.prompt_en.clone()
    };
    let prepared = manju_core::prepare_video(&draft, &inputs).map_err(|e| e.to_string())?;
    let request = manju_core::to_qishu_request(
        &prepared,
        &settings.video_resolution,
        &project.aspect_ratio,
        scene.duration_secs.clamp(4, 15) as u32,
        settings.video_generate_audio,
    );
    Ok((request, prepared.prompt))
}

/// 提交一个分镜的视频生成。
///
/// 幂等键用候选 id，所以「提交时网络断了，重试」不会重复建任务、不会重复扣费。
pub async fn submit_candidate(
    state: &AppState,
    client: &QishuClient,
    candidate_id: &str,
    scene_id: &str,
) -> Result<String, String> {
    let (request, _) = build_request(state, scene_id).await?;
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
