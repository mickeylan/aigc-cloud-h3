//! 建表语句。SQLite，客户端本地单文件。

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
