import { invoke, convertFileSrc } from "@tauri-apps/api/core";

/** 项目 */
export interface Project {
  id: string;
  title: string;
  aspect_ratio: string;
  created_at: string;
  updated_at: string;
}

/** 分镜 */
export interface Scene {
  id: string;
  project_id: string;
  episode: number;
  ord: number;
  title: string;
  prompt_zh: string;
  prompt_en: string;
  duration_secs: number;
  status: string;
  selected_candidate_id: string | null;
  created_at: string;
  updated_at: string;
}

/** 参考图 */
export interface SceneReference {
  id: string;
  scene_id: string;
  ord: number;
  role: string;
  file_path: string;
  label: string;
  created_at: string;
}

/** 视频候选 */
export interface VideoCandidate {
  id: string;
  scene_id: string;
  provider: string;
  provider_job_id: string | null;
  file_path: string | null;
  status: string;
  error: string | null;
  prompt_sent: string | null;
  duration_secs: number | null;
  has_audio: boolean | null;
  width: number | null;
  height: number | null;
  selected: number;
  created_at: string;
  updated_at: string;
}

export interface Task {
  id: string;
  kind: string;
  provider: string;
  provider_job_id: string | null;
  status: string;
  scene_id: string | null;
  candidate_id: string | null;
  request_summary: string | null;
  error: string | null;
  created_at: string;
  updated_at: string;
}

/** 分镜画面（生图候选） */
export interface SceneImage {
  id: string;
  scene_id: string;
  provider: string;
  provider_job_id: string | null;
  image_url: string | null;
  file_path: string | null;
  status: string;
  error: string | null;
  prompt_sent: string | null;
  size: string | null;
  quality: string | null;
  width: number | null;
  height: number | null;
  selected: number;
  created_at: string;
  updated_at: string;
}

export interface SettingsView {
  qishu_base_url: string;
  qishu_api_key_masked: string;
  video_resolution: string;
  video_generate_audio: boolean;
  video_concurrency: number;
  poll_interval_secs: number;
  image_quality: string;
}

export interface SettingsInput {
  qishu_base_url: string;
  qishu_api_key: string;
  video_resolution: string;
  video_generate_audio: boolean;
  video_concurrency: number;
  poll_interval_secs: number;
  image_quality: string;
}

export interface GenerateResult {
  candidate_id: string;
  prompt_sent: string;
  estimated_minutes: number;
}

export interface GenerateImageResult {
  image_id: string;
  prompt_sent: string;
  size: string;
  quality: string;
  estimated_minutes: number;
}

export const api = {
  getSettings: () => invoke<SettingsView>("get_settings"),
  saveSettings: (settings: SettingsInput) =>
    invoke<SettingsView>("save_settings", { settings }),

  listProjects: () => invoke<Project[]>("list_projects"),
  createProject: (title: string, aspectRatio: string) =>
    invoke<Project>("create_project", { title, aspectRatio }),
  deleteProject: (id: string) => invoke<void>("delete_project", { id }),

  listScenes: (projectId: string) => invoke<Scene[]>("list_scenes", { projectId }),
  createScene: (projectId: string, title: string, promptZh: string, durationSecs: number) =>
    invoke<Scene>("create_scene", { projectId, title, promptZh, durationSecs }),
  updateScene: (id: string, promptZh: string, promptEn: string, durationSecs: number) =>
    invoke<Scene>("update_scene", { id, promptZh, promptEn, durationSecs }),
  deleteScene: (id: string) => invoke<void>("delete_scene", { id }),

  listReferences: (sceneId: string) => invoke<SceneReference[]>("list_references", { sceneId }),
  addReference: (sceneId: string, role: string, filePath: string, label: string) =>
    invoke<SceneReference>("add_reference", { sceneId, role, filePath, label }),
  removeReference: (id: string) => invoke<void>("remove_reference", { id }),
  reorderReferences: (sceneId: string, ids: string[]) =>
    invoke<SceneReference[]>("reorder_references", { sceneId, ids }),

  generateSceneVideo: (sceneId: string) =>
    invoke<GenerateResult>("generate_scene_video", { sceneId }),
  listCandidates: (sceneId: string) => invoke<VideoCandidate[]>("list_candidates", { sceneId }),
  selectCandidate: (id: string) => invoke<void>("select_candidate", { id }),
  cancelCandidate: (id: string) => invoke<void>("cancel_candidate", { id }),

  listTasks: () => invoke<Task[]>("list_tasks"),
  mergeProject: (projectId: string) => invoke<string>("merge_project", { projectId }),
  revealPath: (path: string) => invoke<void>("reveal_path", { path }),

  generateSceneImage: (sceneId: string) =>
    invoke<GenerateImageResult>("generate_scene_image", { sceneId }),
  listSceneImages: (sceneId: string) => invoke<SceneImage[]>("list_scene_images", { sceneId }),
  selectSceneImage: (id: string) => invoke<void>("select_scene_image", { id }),
  cancelSceneImage: (id: string) => invoke<void>("cancel_scene_image", { id }),
  useSceneImageAsReference: (id: string) =>
    invoke<SceneReference>("use_scene_image_as_reference", { id }),
};

/** 本地文件路径转成能播放/显示的 URL。 */
export function fileSrc(path: string | null | undefined): string | undefined {
  if (!path) return undefined;
  try {
    return convertFileSrc(path);
  } catch {
    return undefined;
  }
}
