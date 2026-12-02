//! 建表语句。SQLite，客户端本地单文件。
//!
//! 两段：
//! - [`MIGRATIONS`]：v1/v2，每次启动全量重跑，靠 `IF NOT EXISTS` 幂等。
//! - [`VERSIONED_MIGRATIONS`]：v3 起，含 `ALTER TABLE ADD COLUMN`（重跑会报错），
//!   按 `PRAGMA user_version` 只跑一次。老库 `user_version = 0`，首次启动补上。

pub const MIGRATIONS: &[&str] = &[
    // v1
    r#"
    CREATE TABLE IF NOT EXISTS projects (
        id           TEXT PRIMARY KEY,
        title        TEXT NOT NULL,
        aspect_ratio TEXT NOT NULL DEFAULT '9:16',
        created_at   TEXT NOT NULL,
        updated_at   TEXT NOT NULL
    );
    "#,
    r#"
    CREATE TABLE IF NOT EXISTS scenes (
        id                    TEXT PRIMARY KEY,
        project_id            TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
        episode               INTEGER NOT NULL DEFAULT 1,
        ord                   INTEGER NOT NULL,
        title                 TEXT NOT NULL DEFAULT '',
        prompt_zh             TEXT NOT NULL DEFAULT '',
        prompt_en             TEXT NOT NULL DEFAULT '',
        duration_secs         INTEGER NOT NULL DEFAULT 5,
        status                TEXT NOT NULL DEFAULT 'draft',
        selected_candidate_id TEXT,
        created_at            TEXT NOT NULL,
        updated_at            TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_scenes_project ON scenes(project_id, episode, ord);
    "#,
    r#"
    CREATE TABLE IF NOT EXISTS scene_references (
        id         TEXT PRIMARY KEY,
        scene_id   TEXT NOT NULL REFERENCES scenes(id) ON DELETE CASCADE,
        ord        INTEGER NOT NULL,
        role       TEXT NOT NULL,
        file_path  TEXT NOT NULL,
        label      TEXT NOT NULL DEFAULT '',
        created_at TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_refs_scene ON scene_references(scene_id, ord);
    "#,
    r#"
    CREATE TABLE IF NOT EXISTS video_candidates (
        id              TEXT PRIMARY KEY,
        scene_id        TEXT NOT NULL REFERENCES scenes(id) ON DELETE CASCADE,
        provider        TEXT NOT NULL DEFAULT 'qishu',
        provider_job_id TEXT,
        file_path       TEXT,
        status          TEXT NOT NULL DEFAULT 'pending',
        error           TEXT,
        prompt_sent     TEXT,
        duration_secs   REAL,
        has_audio       INTEGER,
        width           INTEGER,
        height          INTEGER,
        selected        INTEGER NOT NULL DEFAULT 0,
        created_at      TEXT NOT NULL,
        updated_at      TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_candidates_scene ON video_candidates(scene_id, created_at);
    "#,
    r#"
    CREATE TABLE IF NOT EXISTS tasks (
        id              TEXT PRIMARY KEY,
        kind            TEXT NOT NULL,
        provider        TEXT NOT NULL,
        provider_job_id TEXT,
        status          TEXT NOT NULL DEFAULT 'queued',
        scene_id        TEXT,
        candidate_id    TEXT,
        request_summary TEXT,
        error           TEXT,
        created_at      TEXT NOT NULL,
        updated_at      TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_tasks_status ON tasks(status, created_at);
    "#,
    r#"
    CREATE TABLE IF NOT EXISTS settings (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
    "#,
    // v2：分镜画面（生图候选）
    r#"
    CREATE TABLE IF NOT EXISTS scene_images (
        id              TEXT PRIMARY KEY,
        scene_id        TEXT NOT NULL REFERENCES scenes(id) ON DELETE CASCADE,
        provider        TEXT NOT NULL DEFAULT 'qishu',
        provider_job_id TEXT,
        image_url       TEXT,
        file_path       TEXT,
        status          TEXT NOT NULL DEFAULT 'pending',
        error           TEXT,
        prompt_sent     TEXT,
        size            TEXT,
        quality         TEXT,
        width           INTEGER,
        height          INTEGER,
        selected        INTEGER NOT NULL DEFAULT 0,
        created_at      TEXT NOT NULL,
        updated_at      TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_images_scene ON scene_images(scene_id, created_at);
    "#,
];

/// 版本化迁移：`(目标 user_version, 语句)`，按版本号升序。
pub const VERSIONED_MIGRATIONS: &[(i64, &str)] = &[
    // v3：剧本 + 角色标准像
    (
        3,
        r#"
    CREATE TABLE IF NOT EXISTS project_plans (
        project_id TEXT PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
        input_json TEXT NOT NULL DEFAULT '{}',
        plan_json  TEXT NOT NULL DEFAULT '',
        status     TEXT NOT NULL DEFAULT 'empty',
        error      TEXT,
        updated_at TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS episodes (
        id              TEXT PRIMARY KEY,
        project_id      TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
        n               INTEGER NOT NULL,
        title           TEXT NOT NULL DEFAULT '',
        brief           TEXT NOT NULL DEFAULT '',
        hook            TEXT NOT NULL DEFAULT '',
        target_duration INTEGER NOT NULL DEFAULT 180,
        target_scenes   INTEGER NOT NULL DEFAULT 25,
        script_text     TEXT NOT NULL DEFAULT '',
        visual_bible    TEXT NOT NULL DEFAULT '',
        status          TEXT NOT NULL DEFAULT 'empty',
        error           TEXT,
        created_at      TEXT NOT NULL,
        updated_at      TEXT NOT NULL,
        UNIQUE (project_id, n)
    );
    CREATE TABLE IF NOT EXISTS characters (
        id                TEXT PRIMARY KEY,
        project_id        TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
        name              TEXT NOT NULL,
        role              TEXT NOT NULL DEFAULT '',
        gender            TEXT NOT NULL DEFAULT '',
        appearance        TEXT NOT NULL DEFAULT '',
        personality       TEXT NOT NULL DEFAULT '',
        background        TEXT NOT NULL DEFAULT '',
        relationships     TEXT NOT NULL DEFAULT '',
        emotions          TEXT NOT NULL DEFAULT '',
        habits            TEXT NOT NULL DEFAULT '',
        wardrobe_detail   TEXT NOT NULL DEFAULT '',
        lighting_mood     TEXT NOT NULL DEFAULT '',
        color_palette     TEXT NOT NULL DEFAULT '',
        reference_prompt  TEXT NOT NULL DEFAULT '',
        profile_status    TEXT NOT NULL DEFAULT 'draft',
        selected_image_id TEXT,
        status            TEXT NOT NULL DEFAULT 'idle',
        error             TEXT,
        created_at        TEXT NOT NULL,
        updated_at        TEXT NOT NULL,
        UNIQUE (project_id, name)
    );
    CREATE TABLE IF NOT EXISTS character_images (
        id              TEXT PRIMARY KEY,
        character_id    TEXT NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
        provider        TEXT NOT NULL DEFAULT 'qishu',
        provider_job_id TEXT,
        image_url       TEXT,
        file_path       TEXT,
        status          TEXT NOT NULL DEFAULT 'pending',
        error           TEXT,
        prompt_sent     TEXT,
        size            TEXT,
        quality         TEXT,
        width           INTEGER,
        height          INTEGER,
        selected        INTEGER NOT NULL DEFAULT 0,
        created_at      TEXT NOT NULL,
        updated_at      TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_char_images ON character_images(character_id, created_at);
    CREATE TABLE IF NOT EXISTS scene_characters (
        scene_id     TEXT NOT NULL REFERENCES scenes(id) ON DELETE CASCADE,
        character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
        kind         TEXT NOT NULL,
        ord          INTEGER NOT NULL,
        PRIMARY KEY (scene_id, character_id, kind)
    );
    CREATE INDEX IF NOT EXISTS idx_scene_chars_char ON scene_characters(character_id);
    ALTER TABLE scenes ADD COLUMN image_prompt TEXT NOT NULL DEFAULT '';
    ALTER TABLE scenes ADD COLUMN location TEXT NOT NULL DEFAULT '';
    ALTER TABLE scenes ADD COLUMN props_json TEXT NOT NULL DEFAULT '[]';
    ALTER TABLE scenes ADD COLUMN dialogues_json TEXT NOT NULL DEFAULT '[]';
    ALTER TABLE scene_references ADD COLUMN character_id TEXT REFERENCES characters(id) ON DELETE CASCADE;
    "#,
    ),
    // v4：场景（地点）资产 + 空镜候选。地点名与 scenes.location 严格相等即绑定（旧仓库同）
    (
        4,
        r#"
    CREATE TABLE IF NOT EXISTS locations (
        id                TEXT PRIMARY KEY,
        project_id        TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
        name              TEXT NOT NULL,
        description       TEXT NOT NULL DEFAULT '',
        selected_image_id TEXT,
        created_at        TEXT NOT NULL,
        updated_at        TEXT NOT NULL,
        UNIQUE (project_id, name)
    );
    CREATE TABLE IF NOT EXISTS location_images (
        id              TEXT PRIMARY KEY,
        location_id     TEXT NOT NULL REFERENCES locations(id) ON DELETE CASCADE,
        provider        TEXT NOT NULL DEFAULT 'qishu',
        provider_job_id TEXT,
        image_url       TEXT,
        file_path       TEXT,
        status          TEXT NOT NULL DEFAULT 'pending',
        error           TEXT,
        prompt_sent     TEXT,
        size            TEXT,
        quality         TEXT,
        width           INTEGER,
        height          INTEGER,
        selected        INTEGER NOT NULL DEFAULT 0,
        created_at      TEXT NOT NULL,
        updated_at      TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_location_images ON location_images(location_id, created_at);
    ALTER TABLE scene_references ADD COLUMN location_id TEXT REFERENCES locations(id) ON DELETE CASCADE;
    "#,
    ),
    // v5：分镜图的目标瞬间（首帧 / 关键帧 / 结束状态）。
    // 旧数据全是静止首帧链，所以既有画面与提示词一律回填 start；新行必须显式写明用途。
    (
        5,
        r#"
    ALTER TABLE scenes ADD COLUMN storyboard_target TEXT NOT NULL DEFAULT 'start';
    ALTER TABLE scenes ADD COLUMN storyboard_moment TEXT NOT NULL DEFAULT '';
    ALTER TABLE scenes ADD COLUMN image_prompt_target TEXT NOT NULL DEFAULT 'start';
    ALTER TABLE scenes ADD COLUMN image_prompt_moment TEXT NOT NULL DEFAULT '';
    ALTER TABLE scene_images ADD COLUMN target TEXT NOT NULL DEFAULT '';
    ALTER TABLE scene_images ADD COLUMN moment TEXT NOT NULL DEFAULT '';
    ALTER TABLE scene_references ADD COLUMN storyboard_target TEXT NOT NULL DEFAULT '';
    ALTER TABLE scene_references ADD COLUMN moment TEXT NOT NULL DEFAULT '';
    UPDATE scene_images SET target = 'start' WHERE target = '';
    "#,
    ),
];
