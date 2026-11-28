//! 数据层：连接、建表、仓储函数。

pub mod migrations;
pub mod models;

use std::path::Path;

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;

use crate::migrations::MIGRATIONS;
use crate::models::{Project, Scene, SceneImage, SceneReference, Task, VideoCandidate};

/// 数据层错误。
#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("数据库操作失败：{0}")]
    Sqlx(#[from] sqlx::Error),
    #[error("找不到：{0}")]
    NotFound(String),
    #[error("参数不合法：{0}")]
    Invalid(String),
    /// 数据目录读写失败。
    #[error("文件操作失败：{0}")]
    Io(#[from] std::io::Error),
}

/// 数据库句柄。
#[derive(Clone, Debug)]
pub struct Db {
    pool: SqlitePool,
}

impl Db {
    /// 打开（或创建）数据库文件，并跑一遍建表语句。
    pub async fn open(path: &Path) -> Result<Self, DbError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let opts = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(8)
            .connect_with(opts)
            .await?;
        let db = Self { pool };
        db.migrate().await?;
        Ok(db)
    }

    /// 内存库，给测试用。
    pub async fn open_in_memory() -> Result<Self, DbError> {
        let opts = SqliteConnectOptions::new().in_memory(true).foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(opts)
            .await?;
        let db = Self { pool };
        db.migrate().await?;
        Ok(db)
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    async fn migrate(&self) -> Result<(), DbError> {
        for sql in MIGRATIONS {
            sqlx::query(sql).execute(&self.pool).await?;
        }
        Ok(())
    }

    // ---------- 项目 ----------

    pub async fn list_projects(&self) -> Result<Vec<Project>, DbError> {
        Ok(sqlx::query_as::<_, Project>(
            "SELECT * FROM projects ORDER BY updated_at DESC",
        )
        .fetch_all(&self.pool)
        .await?)
    }

    pub async fn get_project(&self, id: &str) -> Result<Project, DbError> {
        sqlx::query_as::<_, Project>("SELECT * FROM projects WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| DbError::NotFound(format!("项目 {id}")))
    }

    pub async fn create_project(
        &self,
        id: &str,
        title: &str,
        aspect_ratio: &str,
        now: &str,
    ) -> Result<Project, DbError> {
        sqlx::query("INSERT INTO projects (id, title, aspect_ratio, created_at, updated_at) VALUES (?, ?, ?, ?, ?)")
            .bind(id)
            .bind(title)
            .bind(aspect_ratio)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await?;
        self.get_project(id).await
    }

    pub async fn delete_project(&self, id: &str) -> Result<(), DbError> {
        sqlx::query("DELETE FROM projects WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn update_project_aspect_ratio(
        &self,
        id: &str,
        aspect_ratio: &str,
        now: &str,
    ) -> Result<(), DbError> {
        sqlx::query("UPDATE projects SET aspect_ratio = ?, updated_at = ? WHERE id = ?")
            .bind(aspect_ratio)
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    // ---------- 分镜 ----------

    pub async fn list_scenes(&self, project_id: &str) -> Result<Vec<Scene>, DbError> {
        Ok(sqlx::query_as::<_, Scene>(
            "SELECT * FROM scenes WHERE project_id = ? ORDER BY episode, ord",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?)
    }

    pub async fn get_scene(&self, id: &str) -> Result<Scene, DbError> {
        sqlx::query_as::<_, Scene>("SELECT * FROM scenes WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| DbError::NotFound(format!("分镜 {id}")))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_scene(
        &self,
        id: &str,
        project_id: &str,
        episode: i64,
        ord: i64,
        title: &str,
        prompt_zh: &str,
        duration_secs: i64,
        now: &str,
    ) -> Result<Scene, DbError> {
        sqlx::query(
            "INSERT INTO scenes (id, project_id, episode, ord, title, prompt_zh, prompt_en, duration_secs, status, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, '', ?, 'draft', ?, ?)",
        )
        .bind(id)
        .bind(project_id)
        .bind(episode)
        .bind(ord)
        .bind(title)
        .bind(prompt_zh)
        .bind(duration_secs)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await?;
        self.get_scene(id).await
    }

    pub async fn update_scene_prompts(
        &self,
        id: &str,
        prompt_zh: &str,
        prompt_en: &str,
        duration_secs: i64,
        now: &str,
    ) -> Result<(), DbError> {
        sqlx::query(
            "UPDATE scenes SET prompt_zh = ?, prompt_en = ?, duration_secs = ?, updated_at = ? WHERE id = ?",
        )
        .bind(prompt_zh)
        .bind(prompt_en)
        .bind(duration_secs)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn update_scene_title(&self, id: &str, title: &str, now: &str) -> Result<(), DbError> {
        sqlx::query("UPDATE scenes SET title = ?, updated_at = ? WHERE id = ?")
            .bind(title)
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn update_scene_status(&self, id: &str, status: &str, now: &str) -> Result<(), DbError> {
        sqlx::query("UPDATE scenes SET status = ?, updated_at = ? WHERE id = ?")
            .bind(status)
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn set_scene_selected_candidate(
        &self,
        scene_id: &str,
        candidate_id: Option<&str>,
        now: &str,
    ) -> Result<(), DbError> {
        sqlx::query("UPDATE scenes SET selected_candidate_id = ?, updated_at = ? WHERE id = ?")
            .bind(candidate_id)
            .bind(now)
            .bind(scene_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn delete_scene(&self, id: &str) -> Result<(), DbError> {
        sqlx::query("DELETE FROM scenes WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    // ---------- 参考图 ----------

    pub async fn list_references(&self, scene_id: &str) -> Result<Vec<SceneReference>, DbError> {
        Ok(sqlx::query_as::<_, SceneReference>(
            "SELECT * FROM scene_references WHERE scene_id = ? ORDER BY ord",
        )
        .bind(scene_id)
        .fetch_all(&self.pool)
        .await?)
    }

    pub async fn add_reference(
        &self,
        id: &str,
        scene_id: &str,
        role: &str,
        file_path: &str,
        label: &str,
        now: &str,
    ) -> Result<SceneReference, DbError> {
        // 新参考图排到最后
        let next: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(ord), -1) + 1 FROM scene_references WHERE scene_id = ?",
        )
        .bind(scene_id)
        .fetch_one(&self.pool)
        .await?;
        sqlx::query(
            "INSERT INTO scene_references (id, scene_id, ord, role, file_path, label, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(scene_id)
        .bind(next)
        .bind(role)
        .bind(file_path)
        .bind(label)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(SceneReference {
            id: id.into(),
            scene_id: scene_id.into(),
            ord: next,
            role: role.into(),
            file_path: file_path.into(),
            label: label.into(),
            created_at: now.into(),
        })
    }

    pub async fn remove_reference(&self, id: &str) -> Result<(), DbError> {
        sqlx::query("DELETE FROM scene_references WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// 把参考图重排成给定顺序（按 id 顺序写回 ord）。**这个顺序就是 `<Picture N>` 的编号。**
    pub async fn reorder_references(
        &self,
        scene_id: &str,
        ids_in_order: &[String],
    ) -> Result<(), DbError> {
        let mut tx = self.pool.begin().await?;
        for (idx, id) in ids_in_order.iter().enumerate() {
            sqlx::query("UPDATE scene_references SET ord = ? WHERE id = ? AND scene_id = ?")
                .bind(idx as i64)
                .bind(id)
                .bind(scene_id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    // ---------- 候选 ----------

    pub async fn list_candidates(&self, scene_id: &str) -> Result<Vec<VideoCandidate>, DbError> {
        Ok(sqlx::query_as::<_, VideoCandidate>(
            "SELECT * FROM video_candidates WHERE scene_id = ? ORDER BY created_at",
        )
        .bind(scene_id)
        .fetch_all(&self.pool)
        .await?)
    }

    pub async fn get_candidate(&self, id: &str) -> Result<VideoCandidate, DbError> {
        sqlx::query_as::<_, VideoCandidate>("SELECT * FROM video_candidates WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| DbError::NotFound(format!("候选 {id}")))
    }

    pub async fn create_candidate(
        &self,
        id: &str,
        scene_id: &str,
        provider: &str,
        provider_job_id: Option<&str>,
        prompt_sent: &str,
        now: &str,
    ) -> Result<VideoCandidate, DbError> {
        sqlx::query(
            "INSERT INTO video_candidates (id, scene_id, provider, provider_job_id, status, prompt_sent, selected, created_at, updated_at)
             VALUES (?, ?, ?, ?, 'pending', ?, 0, ?, ?)",
        )
        .bind(id)
        .bind(scene_id)
        .bind(provider)
        .bind(provider_job_id)
        .bind(prompt_sent)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await?;
        self.get_candidate(id).await
    }

    pub async fn update_candidate_job(
        &self,
        id: &str,
        provider_job_id: &str,
        now: &str,
    ) -> Result<(), DbError> {
        sqlx::query(
            "UPDATE video_candidates SET provider_job_id = ?, status = 'running', updated_at = ? WHERE id = ?",
        )
        .bind(provider_job_id)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn complete_candidate(
        &self,
        id: &str,
        file_path: &str,
        duration_secs: f64,
        has_audio: bool,
        width: i64,
        height: i64,
        now: &str,
    ) -> Result<(), DbError> {
        sqlx::query(
            "UPDATE video_candidates SET status = 'completed', file_path = ?, duration_secs = ?, has_audio = ?, width = ?, height = ?, error = NULL, updated_at = ?
             WHERE id = ?",
        )
        .bind(file_path)
        .bind(duration_secs)
        .bind(has_audio as i64)
        .bind(width)
        .bind(height)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn fail_candidate(&self, id: &str, error: &str, now: &str) -> Result<(), DbError> {
        sqlx::query("UPDATE video_candidates SET status = 'failed', error = ?, updated_at = ? WHERE id = ?")
            .bind(error)
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// 选定一个候选：同一个分镜下只允许一个 `selected = 1`。
    pub async fn select_candidate(&self, id: &str, now: &str) -> Result<(), DbError> {
        let candidate = self.get_candidate(id).await?;
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE video_candidates SET selected = 0, updated_at = ? WHERE scene_id = ?")
            .bind(now)
            .bind(&candidate.scene_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE video_candidates SET selected = 1, updated_at = ? WHERE id = ?")
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        sqlx::query("UPDATE scenes SET selected_candidate_id = ?, updated_at = ? WHERE id = ?")
            .bind(id)
            .bind(now)
            .bind(&candidate.scene_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn cancel_candidate(&self, id: &str, now: &str) -> Result<(), DbError> {
        sqlx::query("UPDATE video_candidates SET status = 'cancelled', updated_at = ? WHERE id = ?")
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// 所有还在跑或排队的候选（重启后恢复轮询用）。
    pub async fn list_active_candidates(&self) -> Result<Vec<VideoCandidate>, DbError> {
        Ok(sqlx::query_as::<_, VideoCandidate>(
            "SELECT * FROM video_candidates WHERE status IN ('pending','running') ORDER BY created_at",
        )
        .fetch_all(&self.pool)
        .await?)
    }

    // ---------- 分镜画面（生图） ----------

    pub async fn list_images(&self, scene_id: &str) -> Result<Vec<SceneImage>, DbError> {
        Ok(sqlx::query_as::<_, SceneImage>(
            "SELECT * FROM scene_images WHERE scene_id = ? ORDER BY created_at",
        )
        .bind(scene_id)
        .fetch_all(&self.pool)
        .await?)
    }

    pub async fn get_image(&self, id: &str) -> Result<SceneImage, DbError> {
        sqlx::query_as::<_, SceneImage>("SELECT * FROM scene_images WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| DbError::NotFound(format!("画面 {id}")))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_image(
        &self,
        id: &str,
        scene_id: &str,
        provider: &str,
        prompt_sent: &str,
        size: &str,
        quality: &str,
        now: &str,
    ) -> Result<SceneImage, DbError> {
        sqlx::query(
            "INSERT INTO scene_images (id, scene_id, provider, status, prompt_sent, size, quality, selected, created_at, updated_at)
             VALUES (?, ?, ?, 'pending', ?, ?, ?, 0, ?, ?)",
        )
        .bind(id)
        .bind(scene_id)
        .bind(provider)
        .bind(prompt_sent)
        .bind(size)
        .bind(quality)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await?;
        self.get_image(id).await
    }

    /// 提交成功后：记下 job id 和图片地址。
    pub async fn update_image_job(
        &self,
        id: &str,
        provider_job_id: &str,
        image_url: Option<&str>,
        now: &str,
    ) -> Result<(), DbError> {
        sqlx::query(
            "UPDATE scene_images SET provider_job_id = ?, image_url = ?, status = 'running', updated_at = ? WHERE id = ?",
        )
        .bind(provider_job_id)
        .bind(image_url)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 图片下载完成后：记下本地路径和尺寸。
    pub async fn complete_image(
        &self,
        id: &str,
        file_path: &str,
        width: i64,
        height: i64,
        now: &str,
    ) -> Result<(), DbError> {
        sqlx::query(
            "UPDATE scene_images SET status = 'completed', file_path = ?, width = ?, height = ?, error = NULL, updated_at = ?
             WHERE id = ?",
        )
        .bind(file_path)
        .bind(width)
        .bind(height)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn fail_image(&self, id: &str, error: &str, now: &str) -> Result<(), DbError> {
        sqlx::query("UPDATE scene_images SET status = 'failed', error = ?, updated_at = ? WHERE id = ?")
            .bind(error)
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// 选定一张画面。同一个分镜下只允许一个 `selected = 1`。
    pub async fn select_image(&self, id: &str, now: &str) -> Result<(), DbError> {
        let image = self.get_image(id).await?;
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE scene_images SET selected = 0, updated_at = ? WHERE scene_id = ?")
            .bind(now)
            .bind(&image.scene_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE scene_images SET selected = 1, updated_at = ? WHERE id = ?")
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn cancel_image(&self, id: &str, now: &str) -> Result<(), DbError> {
        sqlx::query("UPDATE scene_images SET status = 'cancelled', updated_at = ? WHERE id = ?")
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// 所有还在跑或排队的画面（重启后恢复轮询用）。
    pub async fn list_active_images(&self) -> Result<Vec<SceneImage>, DbError> {
        Ok(sqlx::query_as::<_, SceneImage>(
            "SELECT * FROM scene_images WHERE status IN ('pending','running') ORDER BY created_at",
        )
        .fetch_all(&self.pool)
        .await?)
    }

    // ---------- 任务 ----------

    pub async fn create_task(
        &self,
        id: &str,
        kind: &str,
        provider: &str,
        scene_id: Option<&str>,
        candidate_id: Option<&str>,
        request_summary: &str,
        now: &str,
    ) -> Result<Task, DbError> {
        sqlx::query(
            "INSERT INTO tasks (id, kind, provider, status, scene_id, candidate_id, request_summary, created_at, updated_at)
             VALUES (?, ?, ?, 'queued', ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(kind)
        .bind(provider)
        .bind(scene_id)
        .bind(candidate_id)
        .bind(request_summary)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(Task {
            id: id.into(),
            kind: kind.into(),
            provider: provider.into(),
            provider_job_id: None,
            status: "queued".into(),
            scene_id: scene_id.map(|s| s.to_string()),
            candidate_id: candidate_id.map(|s| s.to_string()),
            request_summary: Some(request_summary.into()),
            error: None,
            created_at: now.into(),
            updated_at: now.into(),
        })
    }

    pub async fn list_tasks(&self, limit: i64) -> Result<Vec<Task>, DbError> {
        Ok(sqlx::query_as::<_, Task>(
            "SELECT * FROM tasks ORDER BY created_at DESC LIMIT ?",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await?)
    }

    pub async fn update_task_job(&self, id: &str, provider_job_id: &str, now: &str) -> Result<(), DbError> {
        sqlx::query(
            "UPDATE tasks SET provider_job_id = ?, status = 'running', updated_at = ? WHERE id = ?",
        )
        .bind(provider_job_id)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn update_task_status(
        &self,
        id: &str,
        status: &str,
        error: Option<&str>,
        now: &str,
    ) -> Result<(), DbError> {
        sqlx::query("UPDATE tasks SET status = ?, error = ?, updated_at = ? WHERE id = ?")
            .bind(status)
            .bind(error)
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn get_task(&self, id: &str) -> Result<Task, DbError> {
        sqlx::query_as::<_, Task>("SELECT * FROM tasks WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| DbError::NotFound(format!("任务 {id}")))
    }

    // ---------- 设置 ----------

    pub async fn get_setting(&self, key: &str) -> Result<Option<String>, DbError> {
        Ok(sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
            .bind(key)
            .fetch_optional(&self.pool)
            .await?)
    }

    pub async fn set_setting(&self, key: &str, value: &str) -> Result<(), DbError> {
        sqlx::query(
            "INSERT INTO settings (key, value) VALUES (?, ?)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .bind(key)
        .bind(value)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn all_settings(&self) -> Result<Vec<(String, String)>, DbError> {
        Ok(sqlx::query_as::<_, (String, String)>("SELECT key, value FROM settings")
            .fetch_all(&self.pool)
            .await?)
    }
}
