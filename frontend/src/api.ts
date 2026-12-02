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
  /** 剧本产出的静态画面提示词；非空时生图优先用它 */
  image_prompt: string;
  storyboard_target: StoryboardTarget;
  storyboard_moment: string | null;
  image_prompt_target: StoryboardTarget | null;
  image_prompt_moment: string | null;
  location: string;
  props_json: string;
  dialogues_json: string;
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
  /** 自动挂上的角色标准像才有 */
  character_id: string | null;
  /** 自动挂上的场景空镜才有 */
  location_id: string | null;
}

/** 场景（地点）资产：名称与分镜「地点」严格相等即绑定 */
export interface Location {
  id: string;
  project_id: string;
  name: string;
  description: string;
  selected_image_id: string | null;
  created_at: string;
  updated_at: string;
}

/** 场景空镜候选（同标准像候选） */
export type LocationImage = Omit<SceneImage, "scene_id"> & { location_id: string };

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

export type StoryboardTarget = "start" | "end" | "keyframe";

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
  target: StoryboardTarget;
  moment: string | null;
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
  text_base_url: string;
  text_api_key_masked: string;
  text_model: string;
}

export interface SettingsInput {
  qishu_base_url: string;
  qishu_api_key: string;
  video_resolution: string;
  video_generate_audio: boolean;
  video_concurrency: number;
  poll_interval_secs: number;
  image_quality: string;
  text_base_url: string;
  text_api_key: string;
  text_model: string;
}

/** 选题输入 */
export interface PlanInput {
  idea: string;
  genre: string;
  episodes: number;
  episode_seconds: number;
}

/** 生成状态：empty / generating / ready / failed（角色档案是 idle / generating / failed） */
export interface ProjectPlan {
  project_id: string;
  input_json: string;
  plan_json: string;
  status: string;
  error: string | null;
  updated_at: string;
}

export interface Episode {
  id: string;
  project_id: string;
  n: number;
  title: string;
  brief: string;
  hook: string;
  target_duration: number;
  target_scenes: number;
  script_text: string;
  visual_bible: string;
  status: string;
  error: string | null;
  created_at: string;
  updated_at: string;
}

export interface Character {
  id: string;
  project_id: string;
  name: string;
  role: string;
  gender: string;
  appearance: string;
  personality: string;
  background: string;
  relationships: string;
  emotions: string;
  habits: string;
  wardrobe_detail: string;
  lighting_mood: string;
  color_palette: string;
  reference_prompt: string;
  /** draft / approved；只有 approved 才能生标准像 */
  profile_status: string;
  selected_image_id: string | null;
  status: string;
  error: string | null;
  created_at: string;
  updated_at: string;
}

/** 角色标准像，与 SceneImage 同构 */
export type CharacterImage = Omit<SceneImage, "scene_id"> & { character_id: string };

export interface SceneCharacter {
  scene_id: string;
  character_id: string;
  /** visible / voice / mentioned；只有 visible 自动挂标准像 */
  kind: string;
  ord: number;
}

export interface DramaView {
  plan: ProjectPlan | null;
  episodes: Episode[];
  characters: Character[];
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
  videoFrameInfo: (candidateId: string) =>
    invoke<{ duration_secs: number; fps: number | null }>("video_frame_info", { candidateId }),
  extractVideoFrame: (candidateId: string, timeSecs: number, target: StoryboardTarget, moment: string) =>
    invoke<SceneImage>("extract_video_frame", { candidateId, timeSecs, target, moment }),

  listTasks: () => invoke<Task[]>("list_tasks"),
  mergeProject: (projectId: string) => invoke<string>("merge_project", { projectId }),
  revealPath: (path: string) => invoke<void>("reveal_path", { path }),

  setSceneStoryboardTarget: (sceneId: string, target: StoryboardTarget, moment: string | null) =>
    invoke<void>("set_scene_storyboard_target", { sceneId, target, moment: moment ?? "" }),
  generateSceneImage: (sceneId: string) =>
    invoke<GenerateImageResult>("generate_scene_image", { sceneId }),
  /** 上传本地图片：拷贝进项目资产目录，成为一张 completed 候选 */
  importSceneImage: (sceneId: string, filePath: string) =>
    invoke<SceneImage>("import_scene_image", { sceneId, filePath }),
  importSceneImageBytes: async (sceneId: string, blob: Blob) => {
    if (blob.size > 32 * 1024 * 1024) throw new Error("图片超过32MB");
    return invoke<SceneImage>("import_scene_image_bytes", { sceneId, bytes: Array.from(new Uint8Array(await blob.arrayBuffer())) });
  },
  listSceneImages: (sceneId: string) => invoke<SceneImage[]>("list_scene_images", { sceneId }),
  selectSceneImage: (id: string) => invoke<void>("select_scene_image", { id }),
  cancelSceneImage: (id: string) => invoke<void>("cancel_scene_image", { id }),
  useSceneImageAsReference: (id: string) =>
    invoke<SceneReference>("use_scene_image_as_reference", { id }),

  getDrama: (projectId: string) => invoke<DramaView>("get_drama", { projectId }),
  generatePlan: (projectId: string, input: PlanInput) =>
    invoke<void>("generate_plan", { projectId, input }),
  savePlanJson: (projectId: string, planJson: string) =>
    invoke<void>("save_plan_json", { projectId, planJson }),
  generateEpisodeScript: (episodeId: string) =>
    invoke<void>("generate_episode_script", { episodeId }),
  createCharacter: (projectId: string, name: string) =>
    invoke<Character>("create_character", { projectId, name }),
  updateCharacter: (character: Character) => invoke<Character>("update_character", { character }),
  deleteCharacter: (id: string) => invoke<void>("delete_character", { id }),
  generateCharacterProfile: (id: string) => invoke<void>("generate_character_profile", { id }),
  buildReferencePrompt: (id: string) => invoke<string>("build_reference_prompt", { id }),
  generateCharacterPortrait: (id: string) => invoke<string>("generate_character_portrait", { id }),
  listCharacterImages: (characterId: string) =>
    invoke<CharacterImage[]>("list_character_images", { characterId }),
  selectCharacterImage: (id: string) => invoke<number>("select_character_image", { id }),
  cancelCharacterImage: (id: string) => invoke<void>("cancel_character_image", { id }),
  listSceneCharacters: (sceneId: string) =>
    invoke<SceneCharacter[]>("list_scene_characters", { sceneId }),

  listLocations: (projectId: string) => invoke<Location[]>("list_locations", { projectId }),
  updateLocationDescription: (id: string, description: string) =>
    invoke<void>("update_location_description", { id, description }),
  generateLocationImage: (id: string) => invoke<string>("generate_location_image", { id }),
  listLocationImages: (locationId: string) =>
    invoke<LocationImage[]>("list_location_images", { locationId }),
  selectLocationImage: (id: string) => invoke<number>("select_location_image", { id }),
  cancelLocationImage: (id: string) => invoke<void>("cancel_location_image", { id }),
  redesignSceneImagePrompt: (sceneId: string, target: StoryboardTarget, moment: string | null) =>
    invoke<string>("redesign_scene_image_prompt", { sceneId, target, moment: moment ?? "" }),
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
