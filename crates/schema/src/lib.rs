//! 数据层：连接、建表、仓储函数。

pub mod migrations;
pub mod models;

use std::path::Path;

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;

use crate::migrations::{MIGRATIONS, VERSIONED_MIGRATIONS};
use crate::models::{
    Character, CharacterImage, Episode, Location, LocationImage, Project, ProjectPlan, Scene, SceneCharacter,
    SceneDraft, SceneImage, SceneReference, Task, VideoCandidate,
};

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
            .connect_with(opts.clone())
            .await?;
        let db = Self { pool };
        db.migrate().await?;
        // ALTER TABLE 后丢弃旧连接的 schema/列元数据缓存；多版本老库升级时
        // SQLite 自动重编译 SELECT *，sqlx 仍可能持有旧列数量而发生越界。
        db.pool.close().await;
        let pool = SqlitePoolOptions::new().max_connections(8).connect_with(opts).await?;
        Ok(Self { pool })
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
        // 版本化迁移：每个版本一个事务，语句和 user_version 一起提交，中途失败不会半升级
        let current: i64 = sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&self.pool)
            .await?;
        for (version, sql) in VERSIONED_MIGRATIONS {
            if *version <= current {
                continue;
            }
            let mut tx = self.pool.begin().await?;
            sqlx::query(sql).execute(&mut *tx).await?;
            // PRAGMA 不支持绑定参数；version 是编译期常量，直接拼
            sqlx::query(&format!("PRAGMA user_version = {version}"))
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
        }
        Ok(())
    }

    /// 当前库的 `user_version`（测试用）。
    pub async fn schema_version(&self) -> Result<i64, DbError> {
        Ok(sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&self.pool)
            .await?)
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

    /// 写回画面提示词，同时记下它是按哪个目标瞬间写的。
    /// 设计提示词就等于确认了当前目标，所以两处一起写。
    pub async fn update_scene_image_prompt(
        &self,
        id: &str,
        image_prompt: &str,
        target: &str,
        moment: &str,
        now: &str,
    ) -> Result<(), DbError> {
        sqlx::query(
            "UPDATE scenes SET image_prompt = ?, image_prompt_target = ?, image_prompt_moment = ?,
                    storyboard_target = ?, storyboard_moment = ?, updated_at = ? WHERE id = ?",
        )
        .bind(image_prompt)
        .bind(target)
        .bind(moment)
        .bind(target)
        .bind(moment)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 切换目标瞬间。旧画面提示词原样保留（留着对账），但它的 `image_prompt_target`
    /// 会和新目标对不上，生图时会被拒绝，直到用户按新目标重新设计。
    pub async fn set_scene_storyboard_target(
        &self,
        id: &str,
        target: &str,
        moment: &str,
        now: &str,
    ) -> Result<(), DbError> {
        sqlx::query(
            "UPDATE scenes SET storyboard_target = ?, storyboard_moment = ?, updated_at = ? WHERE id = ?",
        )
        .bind(target)
        .bind(moment)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 目标瞬间变了以后，旧选图和它派生的视频参考图都不再对应当前目标：
    /// 全部撤掉，等用户重新选。返回是否真的清掉过东西。
    pub async fn reset_storyboard_links(&self, scene_id: &str, now: &str) -> Result<bool, DbError> {
        let mut tx = self.pool.begin().await?;
        let had_selected: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM scene_images WHERE scene_id = ? AND selected = 1",
        )
        .bind(scene_id)
        .fetch_one(&mut *tx)
        .await?;
        let had_ref: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM scene_references WHERE scene_id = ? AND storyboard_target != ''",
        )
        .bind(scene_id)
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query("UPDATE scene_images SET selected = 0, updated_at = ? WHERE scene_id = ?")
            .bind(now)
            .bind(scene_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM scene_references WHERE scene_id = ? AND storyboard_target != ''")
            .bind(scene_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(had_selected > 0 || had_ref > 0)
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
            character_id: None,
            location_id: None,
            storyboard_target: String::new(),
            moment: String::new(),
        })
    }

    /// 挂分镜图派生的参考图。**同一镜只保留一张**：先删旧的分镜图参考，再插新的。
    ///
    /// `storyboard_target` 决定视频里怎么用（首帧 → `frames.start`；关键帧/结束状态 → `references[]`），
    /// 不再靠标签文字猜。
    #[allow(clippy::too_many_arguments)]
    pub async fn set_storyboard_reference(
        &self,
        id: &str,
        scene_id: &str,
        role: &str,
        file_path: &str,
        label: &str,
        target: &str,
        moment: &str,
        now: &str,
    ) -> Result<SceneReference, DbError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM scene_references WHERE scene_id = ? AND storyboard_target != ''")
            .bind(scene_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO scene_references (id, scene_id, ord, role, file_path, label, created_at, storyboard_target, moment)
             VALUES (?, ?, 1000000, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(scene_id)
        .bind(role)
        .bind(file_path)
        .bind(label)
        .bind(now)
        .bind(target)
        .bind(moment)
        .execute(&mut *tx)
        .await?;
        reorder_references(&mut tx, scene_id).await?;
        let ord: i64 = sqlx::query_scalar("SELECT ord FROM scene_references WHERE id = ?")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(SceneReference {
            id: id.into(),
            scene_id: scene_id.into(),
            ord,
            role: role.into(),
            file_path: file_path.into(),
            label: label.into(),
            created_at: now.into(),
            character_id: None,
            location_id: None,
            storyboard_target: target.into(),
            moment: moment.into(),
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
        target: &str,
        moment: &str,
        size: &str,
        quality: &str,
        now: &str,
    ) -> Result<SceneImage, DbError> {
        sqlx::query(
            "INSERT INTO scene_images (id, scene_id, provider, status, prompt_sent, target, moment, size, quality, selected, created_at, updated_at)
             VALUES (?, ?, ?, 'pending', ?, ?, ?, ?, ?, 0, ?, ?)",
        )
        .bind(id)
        .bind(scene_id)
        .bind(provider)
        .bind(prompt_sent)
        .bind(target)
        .bind(moment)
        .bind(size)
        .bind(quality)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await?;
        self.get_image(id).await
    }

    /// 导入一张本地图片（拷贝由调用方完成），直接落成 `completed`。
    ///
    /// 不能复用 [`Db::create_image`] + [`Db::complete_image`]：`pending` 会被
    /// `list_active_images` 当成「还没提交」，worker 下一轮就会调栖枢生图；
    /// 导入行没有云端任务，绝不能出现在那个状态里。
    #[allow(clippy::too_many_arguments)]
    pub async fn import_image(
        &self,
        id: &str,
        scene_id: &str,
        provider: &str,
        file_path: &str,
        target: &str,
        moment: &str,
        width: i64,
        height: i64,
        now: &str,
    ) -> Result<SceneImage, DbError> {
        sqlx::query(
            "INSERT INTO scene_images (id, scene_id, provider, file_path, target, moment, status, width, height, selected, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, 'completed', ?, ?, 0, ?, ?)",
        )
        .bind(id)
        .bind(scene_id)
        .bind(provider)
        .bind(file_path)
        .bind(target)
        .bind(moment)
        .bind(width)
        .bind(height)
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

    // ---------- 创作方案 ----------

    pub async fn get_plan(&self, project_id: &str) -> Result<Option<ProjectPlan>, DbError> {
        Ok(sqlx::query_as::<_, ProjectPlan>("SELECT * FROM project_plans WHERE project_id = ?")
            .bind(project_id)
            .fetch_optional(&self.pool)
            .await?)
    }

    /// 写选题输入（没有方案行就建一行）。
    pub async fn set_plan_input(
        &self,
        project_id: &str,
        input_json: &str,
        now: &str,
    ) -> Result<(), DbError> {
        sqlx::query(
            "INSERT INTO project_plans (project_id, input_json, updated_at) VALUES (?, ?, ?)
             ON CONFLICT(project_id) DO UPDATE SET input_json = excluded.input_json, updated_at = excluded.updated_at",
        )
        .bind(project_id)
        .bind(input_json)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn set_plan_status(
        &self,
        project_id: &str,
        status: &str,
        error: Option<&str>,
        now: &str,
    ) -> Result<(), DbError> {
        sqlx::query(
            "INSERT INTO project_plans (project_id, status, error, updated_at) VALUES (?, ?, ?, ?)
             ON CONFLICT(project_id) DO UPDATE SET status = excluded.status, error = excluded.error, updated_at = excluded.updated_at",
        )
        .bind(project_id)
        .bind(status)
        .bind(error)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 写方案正文，状态置 `ready`。
    pub async fn set_plan_json(&self, project_id: &str, plan_json: &str, now: &str) -> Result<(), DbError> {
        sqlx::query(
            "INSERT INTO project_plans (project_id, plan_json, status, updated_at) VALUES (?, ?, 'ready', ?)
             ON CONFLICT(project_id) DO UPDATE SET plan_json = excluded.plan_json, status = 'ready', error = NULL, updated_at = excluded.updated_at",
        )
        .bind(project_id)
        .bind(plan_json)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    // ---------- 分集 ----------

    pub async fn list_episodes(&self, project_id: &str) -> Result<Vec<Episode>, DbError> {
        Ok(sqlx::query_as::<_, Episode>("SELECT * FROM episodes WHERE project_id = ? ORDER BY n")
            .bind(project_id)
            .fetch_all(&self.pool)
            .await?)
    }

    pub async fn get_episode(&self, id: &str) -> Result<Episode, DbError> {
        sqlx::query_as::<_, Episode>("SELECT * FROM episodes WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| DbError::NotFound(format!("分集 {id}")))
    }

    /// 按 `(project_id, n)` 写分集梗概；已有的只更新梗概字段，剧本正文保留。返回该集 id。
    #[allow(clippy::too_many_arguments)]
    pub async fn upsert_episode(
        &self,
        id: &str,
        project_id: &str,
        n: i64,
        title: &str,
        brief: &str,
        hook: &str,
        target_duration: i64,
        target_scenes: i64,
        now: &str,
    ) -> Result<String, DbError> {
        sqlx::query(
            "INSERT INTO episodes (id, project_id, n, title, brief, hook, target_duration, target_scenes, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(project_id, n) DO UPDATE SET title = excluded.title, brief = excluded.brief, hook = excluded.hook,
                 target_duration = excluded.target_duration, target_scenes = excluded.target_scenes, updated_at = excluded.updated_at",
        )
        .bind(id)
        .bind(project_id)
        .bind(n)
        .bind(title)
        .bind(brief)
        .bind(hook)
        .bind(target_duration)
        .bind(target_scenes)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(sqlx::query_scalar("SELECT id FROM episodes WHERE project_id = ? AND n = ?")
            .bind(project_id)
            .bind(n)
            .fetch_one(&self.pool)
            .await?)
    }

    /// 方案集数变少时，删掉多出来的分集（分镜不动，只删分集元数据）。
    pub async fn delete_episodes_after(&self, project_id: &str, max_n: i64) -> Result<(), DbError> {
        sqlx::query("DELETE FROM episodes WHERE project_id = ? AND n > ?")
            .bind(project_id)
            .bind(max_n)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn set_episode_status(
        &self,
        id: &str,
        status: &str,
        error: Option<&str>,
        now: &str,
    ) -> Result<(), DbError> {
        sqlx::query("UPDATE episodes SET status = ?, error = ?, updated_at = ? WHERE id = ?")
            .bind(status)
            .bind(error)
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// 应用重启时，把残留的 `generating` 标成失败（后台调用已随进程中断）。
    pub async fn fail_interrupted_generations(&self, now: &str) -> Result<(), DbError> {
        let msg = "应用重启，生成已中断，请重试";
        for table in ["project_plans", "episodes", "characters"] {
            sqlx::query(&format!(
                "UPDATE {table} SET status = 'failed', error = ?, updated_at = ? WHERE status = 'generating'"
            ))
            .bind(msg)
            .bind(now)
            .execute(&self.pool)
            .await?;
        }
        Ok(())
    }

    /// 整集替换分镜：删掉该集旧分镜（候选/画面/参考图随级联删除），写入新分镜与出场角色。
    ///
    /// 同时写入剧本正文并把该集状态置 `ready`。全部在一个事务里，失败不会留下半集。
    pub async fn replace_episode_scenes(
        &self,
        episode_id: &str,
        script_text: &str,
        visual_bible: &str,
        scenes: &[SceneDraft],
        now: &str,
    ) -> Result<(), DbError> {
        let episode = self.get_episode(episode_id).await?;
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM scenes WHERE project_id = ? AND episode = ?")
            .bind(&episode.project_id)
            .bind(episode.n)
            .execute(&mut *tx)
            .await?;
        for (ord, s) in scenes.iter().enumerate() {
            sqlx::query(
                "INSERT INTO scenes (id, project_id, episode, ord, title, prompt_zh, prompt_en, duration_secs, status,
                                     image_prompt, location, props_json, dialogues_json, created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, '', ?, 'draft', ?, ?, ?, ?, ?, ?)",
            )
            .bind(&s.id)
            .bind(&episode.project_id)
            .bind(episode.n)
            .bind(ord as i64)
            .bind(&s.title)
            .bind(&s.prompt_zh)
            .bind(s.duration_secs)
            .bind(&s.image_prompt)
            .bind(&s.location)
            .bind(&s.props_json)
            .bind(&s.dialogues_json)
            .bind(now)
            .bind(now)
            .execute(&mut *tx)
            .await?;
            for (i, (character_id, kind)) in s.cast.iter().enumerate() {
                sqlx::query(
                    "INSERT OR IGNORE INTO scene_characters (scene_id, character_id, kind, ord) VALUES (?, ?, ?, ?)",
                )
                .bind(&s.id)
                .bind(character_id)
                .bind(kind)
                .bind(i as i64)
                .execute(&mut *tx)
                .await?;
            }
        }
        sqlx::query(
            "UPDATE episodes SET script_text = ?, visual_bible = ?, status = 'ready', error = NULL, updated_at = ? WHERE id = ?",
        )
        .bind(script_text)
        .bind(visual_bible)
        .bind(now)
        .bind(episode_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    // ---------- 角色 ----------

    pub async fn list_characters(&self, project_id: &str) -> Result<Vec<Character>, DbError> {
        Ok(sqlx::query_as::<_, Character>(
            "SELECT * FROM characters WHERE project_id = ? ORDER BY created_at, name",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?)
    }

    pub async fn get_character(&self, id: &str) -> Result<Character, DbError> {
        sqlx::query_as::<_, Character>("SELECT * FROM characters WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| DbError::NotFound(format!("角色 {id}")))
    }

    pub async fn find_character_by_name(
        &self,
        project_id: &str,
        name: &str,
    ) -> Result<Option<Character>, DbError> {
        Ok(sqlx::query_as::<_, Character>(
            "SELECT * FROM characters WHERE project_id = ? AND name = ?",
        )
        .bind(project_id)
        .bind(name)
        .fetch_optional(&self.pool)
        .await?)
    }

    /// 新建角色。`c.id` / `c.project_id` / `c.name` 必填，其余档案字段可空。
    pub async fn create_character(&self, c: &Character, now: &str) -> Result<Character, DbError> {
        if c.name.trim().is_empty() {
            return Err(DbError::Invalid("角色名不能为空".into()));
        }
        sqlx::query(
            "INSERT INTO characters (id, project_id, name, created_at, updated_at) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&c.id)
        .bind(&c.project_id)
        .bind(c.name.trim())
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await?;
        self.update_character_profile(c, now).await?;
        self.get_character(&c.id).await
    }

    /// 写档案字段（含标准像提示词与审核状态）。不动名字、选定图和生成状态。
    pub async fn update_character_profile(&self, c: &Character, now: &str) -> Result<(), DbError> {
        let profile_status = if c.profile_status == "approved" { "approved" } else { "draft" };
        sqlx::query(
            "UPDATE characters SET role = ?, gender = ?, appearance = ?, personality = ?, background = ?,
                 relationships = ?, emotions = ?, habits = ?, wardrobe_detail = ?, lighting_mood = ?,
                 color_palette = ?, reference_prompt = ?, profile_status = ?, updated_at = ?
             WHERE id = ?",
        )
        .bind(&c.role)
        .bind(&c.gender)
        .bind(&c.appearance)
        .bind(&c.personality)
        .bind(&c.background)
        .bind(&c.relationships)
        .bind(&c.emotions)
        .bind(&c.habits)
        .bind(&c.wardrobe_detail)
        .bind(&c.lighting_mood)
        .bind(&c.color_palette)
        .bind(&c.reference_prompt)
        .bind(profile_status)
        .bind(now)
        .bind(&c.id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn set_character_status(
        &self,
        id: &str,
        status: &str,
        error: Option<&str>,
        now: &str,
    ) -> Result<(), DbError> {
        sqlx::query("UPDATE characters SET status = ?, error = ?, updated_at = ? WHERE id = ?")
            .bind(status)
            .bind(error)
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// 删除角色。它的标准像、出场记录和自动挂上的参考图随级联删除。
    pub async fn delete_character(&self, id: &str) -> Result<(), DbError> {
        sqlx::query("DELETE FROM characters WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    // ---------- 角色标准像 ----------

    pub async fn list_character_images(&self, character_id: &str) -> Result<Vec<CharacterImage>, DbError> {
        Ok(sqlx::query_as::<_, CharacterImage>(
            "SELECT * FROM character_images WHERE character_id = ? ORDER BY created_at",
        )
        .bind(character_id)
        .fetch_all(&self.pool)
        .await?)
    }

    pub async fn get_character_image(&self, id: &str) -> Result<CharacterImage, DbError> {
        sqlx::query_as::<_, CharacterImage>("SELECT * FROM character_images WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| DbError::NotFound(format!("标准像 {id}")))
    }

    pub async fn create_character_image(
        &self,
        id: &str,
        character_id: &str,
        provider: &str,
        prompt_sent: &str,
        size: &str,
        quality: &str,
        now: &str,
    ) -> Result<CharacterImage, DbError> {
        sqlx::query(
            "INSERT INTO character_images (id, character_id, provider, status, prompt_sent, size, quality, selected, created_at, updated_at)
             VALUES (?, ?, ?, 'pending', ?, ?, ?, 0, ?, ?)",
        )
        .bind(id)
        .bind(character_id)
        .bind(provider)
        .bind(prompt_sent)
        .bind(size)
        .bind(quality)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await?;
        self.get_character_image(id).await
    }

    pub async fn update_character_image_job(
        &self,
        id: &str,
        provider_job_id: &str,
        image_url: Option<&str>,
        now: &str,
    ) -> Result<(), DbError> {
        sqlx::query(
            "UPDATE character_images SET provider_job_id = ?, image_url = ?, status = 'running', updated_at = ? WHERE id = ?",
        )
        .bind(provider_job_id)
        .bind(image_url)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn complete_character_image(
        &self,
        id: &str,
        file_path: &str,
        width: i64,
        height: i64,
        now: &str,
    ) -> Result<(), DbError> {
        sqlx::query(
            "UPDATE character_images SET status = 'completed', file_path = ?, width = ?, height = ?, error = NULL, updated_at = ?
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

    pub async fn fail_character_image(&self, id: &str, error: &str, now: &str) -> Result<(), DbError> {
        sqlx::query("UPDATE character_images SET status = 'failed', error = ?, updated_at = ? WHERE id = ?")
            .bind(error)
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn cancel_character_image(&self, id: &str, now: &str) -> Result<(), DbError> {
        sqlx::query("UPDATE character_images SET status = 'cancelled', updated_at = ? WHERE id = ?")
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// 选定一张标准像：同一角色只允许一个 `selected = 1`，并写回 `characters.selected_image_id`。
    pub async fn select_character_image(&self, id: &str, now: &str) -> Result<(), DbError> {
        let image = self.get_character_image(id).await?;
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE character_images SET selected = 0, updated_at = ? WHERE character_id = ?")
            .bind(now)
            .bind(&image.character_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE character_images SET selected = 1, updated_at = ? WHERE id = ?")
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE characters SET selected_image_id = ?, updated_at = ? WHERE id = ?")
            .bind(id)
            .bind(now)
            .bind(&image.character_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn list_active_character_images(&self) -> Result<Vec<CharacterImage>, DbError> {
        Ok(sqlx::query_as::<_, CharacterImage>(
            "SELECT * FROM character_images WHERE status IN ('pending','running') ORDER BY created_at",
        )
        .fetch_all(&self.pool)
        .await?)
    }

    // ---------- 出场角色与自动参考图 ----------

    pub async fn list_scene_characters(&self, scene_id: &str) -> Result<Vec<SceneCharacter>, DbError> {
        Ok(sqlx::query_as::<_, SceneCharacter>(
            "SELECT * FROM scene_characters WHERE scene_id = ? ORDER BY kind, ord",
        )
        .bind(scene_id)
        .fetch_all(&self.pool)
        .await?)
    }

    /// 把角色标准像同步到它**可见**的每一镜。
    ///
    /// 1. 删掉这个角色所有自动挂上的参考图；
    /// 2. `file_path` 有值时，给每个 `visible` 镜插一张 `subject`；
    /// 3. 受影响的每一镜重排：自动标准像按出场顺序排最前，手动参考图保持原相对顺序跟在后面。
    ///
    /// 返回受影响的分镜 id。整个过程一个事务。
    pub async fn sync_character_references(
        &self,
        character_id: &str,
        file_path: Option<&str>,
        label: &str,
        now: &str,
    ) -> Result<Vec<String>, DbError> {
        let mut tx = self.pool.begin().await?;
        let mut affected: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT scene_id FROM scene_references WHERE character_id = ?",
        )
        .bind(character_id)
        .fetch_all(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM scene_references WHERE character_id = ?")
            .bind(character_id)
            .execute(&mut *tx)
            .await?;

        if let Some(path) = file_path {
            let visible: Vec<String> = sqlx::query_scalar(
                "SELECT scene_id FROM scene_characters WHERE character_id = ? AND kind = 'visible'",
            )
            .bind(character_id)
            .fetch_all(&mut *tx)
            .await?;
            for scene_id in visible {
                // ord 先给个大数，下面统一重排
                sqlx::query(
                    "INSERT INTO scene_references (id, scene_id, ord, role, file_path, label, created_at, character_id)
                     VALUES (?, ?, 1000000, 'subject', ?, ?, ?, ?)",
                )
                .bind(uuid::Uuid::new_v4().to_string())
                .bind(&scene_id)
                .bind(path)
                .bind(label)
                .bind(now)
                .bind(character_id)
                .execute(&mut *tx)
                .await?;
                if !affected.contains(&scene_id) {
                    affected.push(scene_id);
                }
            }
        }

        for scene_id in &affected {
            reorder_references(&mut tx, scene_id).await?;
        }
        tx.commit().await?;
        Ok(affected)
    }

    // ---------- 场景（地点）资产与空镜 ----------

    /// 按名字建地点；已有同名的只在描述为空时补描述（不覆盖人工改过的）。
    pub async fn upsert_location(&self, project_id: &str, name: &str, description: &str, now: &str) -> Result<Location, DbError> {
        sqlx::query(
            "INSERT INTO locations (id, project_id, name, description, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(project_id, name) DO UPDATE SET
               description = CASE WHEN locations.description = '' THEN excluded.description ELSE locations.description END",
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(project_id)
        .bind(name)
        .bind(description)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(sqlx::query_as::<_, Location>("SELECT * FROM locations WHERE project_id = ? AND name = ?")
            .bind(project_id)
            .bind(name)
            .fetch_one(&self.pool)
            .await?)
    }

    pub async fn list_locations(&self, project_id: &str) -> Result<Vec<Location>, DbError> {
        Ok(sqlx::query_as::<_, Location>("SELECT * FROM locations WHERE project_id = ? ORDER BY created_at, name")
            .bind(project_id)
            .fetch_all(&self.pool)
            .await?)
    }

    pub async fn get_location(&self, id: &str) -> Result<Location, DbError> {
        sqlx::query_as::<_, Location>("SELECT * FROM locations WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| DbError::NotFound(format!("场景 {id}")))
    }

    pub async fn update_location_description(&self, id: &str, description: &str, now: &str) -> Result<(), DbError> {
        sqlx::query("UPDATE locations SET description = ?, updated_at = ? WHERE id = ?")
            .bind(description)
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn list_location_images(&self, location_id: &str) -> Result<Vec<LocationImage>, DbError> {
        Ok(sqlx::query_as::<_, LocationImage>("SELECT * FROM location_images WHERE location_id = ? ORDER BY created_at")
            .bind(location_id)
            .fetch_all(&self.pool)
            .await?)
    }

    pub async fn get_location_image(&self, id: &str) -> Result<LocationImage, DbError> {
        sqlx::query_as::<_, LocationImage>("SELECT * FROM location_images WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| DbError::NotFound(format!("场景空镜 {id}")))
    }

    pub async fn create_location_image(
        &self,
        id: &str,
        location_id: &str,
        provider: &str,
        prompt_sent: &str,
        size: &str,
        quality: &str,
        now: &str,
    ) -> Result<LocationImage, DbError> {
        sqlx::query(
            "INSERT INTO location_images (id, location_id, provider, status, prompt_sent, size, quality, selected, created_at, updated_at)
             VALUES (?, ?, ?, 'pending', ?, ?, ?, 0, ?, ?)",
        )
        .bind(id)
        .bind(location_id)
        .bind(provider)
        .bind(prompt_sent)
        .bind(size)
        .bind(quality)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await?;
        self.get_location_image(id).await
    }

    pub async fn update_location_image_job(&self, id: &str, provider_job_id: &str, image_url: Option<&str>, now: &str) -> Result<(), DbError> {
        sqlx::query("UPDATE location_images SET provider_job_id = ?, image_url = ?, status = 'running', updated_at = ? WHERE id = ?")
            .bind(provider_job_id)
            .bind(image_url)
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn complete_location_image(&self, id: &str, file_path: &str, width: i64, height: i64, now: &str) -> Result<(), DbError> {
        sqlx::query(
            "UPDATE location_images SET status = 'completed', file_path = ?, width = ?, height = ?, error = NULL, updated_at = ? WHERE id = ?",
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

    pub async fn fail_location_image(&self, id: &str, error: &str, now: &str) -> Result<(), DbError> {
        sqlx::query("UPDATE location_images SET status = 'failed', error = ?, updated_at = ? WHERE id = ?")
            .bind(error)
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn cancel_location_image(&self, id: &str, now: &str) -> Result<(), DbError> {
        sqlx::query("UPDATE location_images SET status = 'cancelled', updated_at = ? WHERE id = ?")
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// 选定一张空镜：同一地点只允许一个 `selected = 1`，并写回 `locations.selected_image_id`。
    pub async fn select_location_image(&self, id: &str, now: &str) -> Result<(), DbError> {
        let image = self.get_location_image(id).await?;
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE location_images SET selected = (id = ?), updated_at = ? WHERE location_id = ?")
            .bind(id)
            .bind(now)
            .bind(&image.location_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE locations SET selected_image_id = ?, updated_at = ? WHERE id = ?")
            .bind(id)
            .bind(now)
            .bind(&image.location_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn list_active_location_images(&self) -> Result<Vec<LocationImage>, DbError> {
        Ok(sqlx::query_as::<_, LocationImage>(
            "SELECT * FROM location_images WHERE status IN ('pending','running') ORDER BY created_at",
        )
        .fetch_all(&self.pool)
        .await?)
    }

    /// 把选定的空镜挂到地点名严格相等的每一镜（`scene` 角色，标签就是地点名）。
    /// 先删这个地点所有自动挂的，再按「角色标准像 → 场景空镜 → 手动」重排。返回受影响的分镜 id。
    pub async fn sync_location_references(
        &self,
        location_id: &str,
        file_path: Option<&str>,
        now: &str,
    ) -> Result<Vec<String>, DbError> {
        let location = self.get_location(location_id).await?;
        let mut tx = self.pool.begin().await?;
        let mut affected: Vec<String> =
            sqlx::query_scalar("SELECT DISTINCT scene_id FROM scene_references WHERE location_id = ?")
                .bind(location_id)
                .fetch_all(&mut *tx)
                .await?;
        sqlx::query("DELETE FROM scene_references WHERE location_id = ?")
            .bind(location_id)
            .execute(&mut *tx)
            .await?;
        if let Some(path) = file_path {
            let scenes: Vec<String> = sqlx::query_scalar("SELECT id FROM scenes WHERE project_id = ? AND location = ?")
                .bind(&location.project_id)
                .bind(&location.name)
                .fetch_all(&mut *tx)
                .await?;
            for scene_id in scenes {
                sqlx::query(
                    "INSERT INTO scene_references (id, scene_id, ord, role, file_path, label, created_at, location_id)
                     VALUES (?, ?, 1000000, 'scene', ?, ?, ?, ?)",
                )
                .bind(uuid::Uuid::new_v4().to_string())
                .bind(&scene_id)
                .bind(path)
                .bind(&location.name)
                .bind(now)
                .bind(location_id)
                .execute(&mut *tx)
                .await?;
                if !affected.contains(&scene_id) {
                    affected.push(scene_id);
                }
            }
        }
        for scene_id in &affected {
            reorder_references(&mut tx, scene_id).await?;
        }
        tx.commit().await?;
        Ok(affected)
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

/// 一镜的参考图重排：自动标准像按出场顺序最前，场景空镜其次，手动参考图保持原相对顺序在后。
async fn reorder_references(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>, scene_id: &str) -> Result<(), DbError> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT r.id FROM scene_references r
         LEFT JOIN scene_characters sc
           ON sc.scene_id = r.scene_id AND sc.character_id = r.character_id AND sc.kind = 'visible'
         WHERE r.scene_id = ?
         ORDER BY (r.character_id IS NULL), (r.location_id IS NULL), sc.ord, r.ord",
    )
    .bind(scene_id)
    .fetch_all(&mut **tx)
    .await?;
    for (idx, id) in ids.iter().enumerate() {
        sqlx::query("UPDATE scene_references SET ord = ? WHERE id = ?")
            .bind(idx as i64)
            .bind(id)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}
