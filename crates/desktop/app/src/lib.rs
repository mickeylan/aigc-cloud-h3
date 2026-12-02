//! 漫剧桌面客户端（Tauri v2 壳）。
//!
//! 分层照着 artcraft：
//! - `qishu_client`：云端 provider，一个提供方一个 crate
//! - `schema`：SQLite 数据模型与仓储
//! - `manju_core`：漫剧业务规则（参考图编号、提示词拼装、合成）
//! - `manju_service`：生成服务层（提交/轮询/落盘），**不依赖 Tauri**，可独立测试
//! - `manju_desktop`：Tauri 壳，把上面几层暴露成命令
//!
//! 注意：`manju_service` 与 `manju_desktop` 分开是有原因的——
//! Tauri 在 Windows 上会拖进 WebView2 的动态库，测试二进制直接链接会加载失败
//! （STATUS_ENTRYPOINT_NOT_FOUND）。服务层不依赖 Tauri，端到端测试才能跑。

pub mod commands;

use std::sync::Arc;

use manju_service::state::AppState;
use serde_json::Value;
use tauri::{Emitter, Manager};

/// 把 Tauri 的事件系统包成服务层要的 `EventSink`。
struct TauriSink {
    app: tauri::AppHandle,
}

impl manju_service::EventSink for TauriSink {
    fn emit(&self, event: &str, payload: Value) {
        let _ = self.app.emit(event, payload);
    }
}

/// 应用入口。
pub fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let data_dir = AppState::resolve_data_dir();
    std::fs::create_dir_all(&data_dir).expect("创建数据目录失败");

    let db = tauri::async_runtime::block_on(schema::Db::open(&data_dir.join("manju.db")))
        .expect("打开数据库失败");
    let settings = tauri::async_runtime::block_on(AppState::load_settings(&db));
    // 上次退出时还在跑的文本生成已随进程中断，标成失败，否则会一直卡在「生成中」
    if let Err(e) =
        tauri::async_runtime::block_on(db.fail_interrupted_generations(&manju_service::now_iso()))
    {
        tracing::warn!("清理中断的生成失败：{e}");
    }
    let state = AppState {
        db,
        data_dir,
        settings: Arc::new(tokio::sync::RwLock::new(settings)),
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup({
            let state = state.clone();
            move |app| {
                // asset 协议默认只放行 $APPDATA 下的内容；
                // 数据目录被 AIGC_CLOUD_CONFIG 改过时，这里再放行一次。
                let scope = app.asset_protocol_scope();
                if let Err(e) = scope.allow_directory(state.data_dir.clone(), true) {
                    eprintln!("asset scope 放行数据目录失败: {e}");
                }

                let sink: Arc<dyn manju_service::EventSink> =
                    Arc::new(TauriSink { app: app.handle().clone() });
                tauri::async_runtime::spawn(manju_service::run_forever(state.clone(), sink));
                Ok(())
            }
        })
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            commands::get_settings,
            commands::save_settings,
            commands::list_projects,
            commands::create_project,
            commands::delete_project,
            commands::list_scenes,
            commands::create_scene,
            commands::update_scene,
            commands::delete_scene,
            commands::list_references,
            commands::add_reference,
            commands::remove_reference,
            commands::reorder_references,
            commands::generate_scene_video,
            commands::list_candidates,
            commands::select_candidate,
            commands::cancel_candidate,
            commands::video_frame_info,
            commands::extract_video_frame,
            commands::list_tasks,
            commands::merge_project,
            commands::reveal_path,
            commands::generate_scene_image,
            commands::list_scene_images,
            commands::select_scene_image,
            commands::cancel_scene_image,
            commands::use_scene_image_as_reference,
            commands::import_scene_image,
            commands::import_scene_image_bytes,
            commands::get_drama,
            commands::generate_plan,
            commands::save_plan_json,
            commands::generate_episode_script,
            commands::create_character,
            commands::update_character,
            commands::delete_character,
            commands::generate_character_profile,
            commands::build_reference_prompt,
            commands::generate_character_portrait,
            commands::list_character_images,
            commands::select_character_image,
            commands::cancel_character_image,
            commands::list_scene_characters,
            commands::list_locations,
            commands::update_location_description,
            commands::generate_location_image,
            commands::list_location_images,
            commands::select_location_image,
            commands::cancel_location_image,
            commands::redesign_scene_image_prompt,
            commands::set_scene_storyboard_target,
        ])
        .run(tauri::generate_context!())
        .expect("启动漫剧客户端失败");
}
