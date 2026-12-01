import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  api,
  fileSrc,
  type Character,
  type Scene,
  type SceneCharacter,
  type SceneImage,
  type SceneReference,
  type VideoCandidate,
} from "../api";
import DramaPage from "./DramaPage";

const ROLES: { value: string; label: string; hint: string }[] = [
  { value: "subject", label: "角色", hint: "角色标准像，提示词里用 <Subject N> 指代" },
  { value: "scene", label: "场景", hint: "环境参考图" },
  { value: "style", label: "画风", hint: "画风参考图" },
  { value: "start_frame", label: "首帧", hint: "上一镜尾帧。只带首帧时约束第 0 帧；同时带角色/场景/画风参考图时第 0 帧改跟参考图走（2026-11-28 复测），只能尽力而为" },
];

const STATUS_LABEL: Record<string, string> = {
  draft: "草稿",
  queued: "排队中",
  running: "生成中",
  ready: "已有成片",
  failed: "失败",
};

function fmtDuration(v: number | null | undefined) {
  if (v == null) return "—";
  return `${v.toFixed(2)} 秒`;
}

export default function ProjectPage({ projectId }: { projectId: string }) {
  const [scenes, setScenes] = useState<Scene[]>([]);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [merged, setMerged] = useState<string | null>(null);
  const [tab, setTab] = useState<"drama" | "scenes">("scenes");

  const reload = useCallback(async () => {
    try {
      const list = await api.listScenes(projectId);
      setScenes(list);
      setActiveId((prev) => (prev && list.some((s) => s.id === prev) ? prev : (list[0]?.id ?? null)));
    } catch (e) {
      setError(String(e));
    }
  }, [projectId]);

  useEffect(() => {
    void reload();
  }, [reload]);

  // 后台轮询有进展就刷新
  useEffect(() => {
    const un = listen("task-update", () => {
      void reload();
    });
    return () => {
      void un.then((f) => f());
    };
  }, [reload]);

  const active = scenes.find((s) => s.id === activeId) ?? null;

  const addScene = async () => {
    setError(null);
    try {
      const s = await api.createScene(projectId, `第 ${scenes.length + 1} 镜`, "", 5);
      await reload();
      setActiveId(s.id);
    } catch (e) {
      setError(String(e));
    }
  };

  const merge = async () => {
    setError(null);
    setMerged(null);
    try {
      const path = await api.mergeProject(projectId);
      setMerged(path);
    } catch (e) {
      setError(String(e));
    }
  };

  const sceneCountByEpisode: Record<number, number> = {};
  for (const s of scenes) sceneCountByEpisode[s.episode] = (sceneCountByEpisode[s.episode] ?? 0) + 1;

  const tabs = (
    <div className="flex gap-1 border-b border-ink-600 bg-ink-800 px-3 py-1.5 text-sm">
      {([
        ["drama", "创作 · 角色"],
        ["scenes", "分镜"],
      ] as const).map(([k, label]) => (
        <button
          key={k}
          className={`rounded px-3 py-1 ${tab === k ? "bg-ink-600 text-slate-100" : "text-slate-400 hover:text-slate-200"}`}
          onClick={() => setTab(k)}
        >
          {label}
        </button>
      ))}
    </div>
  );

  if (tab === "drama") {
    return (
      <div className="flex h-full flex-col">
        {tabs}
        <div className="min-h-0 flex-1">
          <DramaPage projectId={projectId} sceneCountByEpisode={sceneCountByEpisode} onScenesChanged={reload} />
        </div>
      </div>
    );
  }

  return (
    <div className="flex h-full flex-col">
    {tabs}
    <div className="flex min-h-0 flex-1">
      {/* 左：分镜列表 */}
      <aside className="flex w-64 shrink-0 flex-col border-r border-ink-600 bg-ink-800">
        <div className="flex items-center justify-between border-b border-ink-600 px-3 py-2">
          <span className="text-sm font-medium text-slate-300">分镜</span>
          <button className="btn px-2 py-1 text-xs" onClick={() => void addScene()}>
            + 新增
          </button>
        </div>
        <div className="min-h-0 flex-1 overflow-auto p-2">
          {scenes.length === 0 && (
            <div className="p-3 text-xs text-slate-500">还没有分镜，点「+ 新增」建一个。</div>
          )}
          {scenes.map((s) => (
            <button
              key={s.id}
              onClick={() => setActiveId(s.id)}
              className={`mb-1 w-full rounded px-2.5 py-2 text-left text-sm transition ${
                s.id === activeId
                  ? "bg-accent-soft text-slate-100 ring-1 ring-accent/50"
                  : "text-slate-400 hover:bg-ink-700"
              }`}
            >
              <div className="flex items-center gap-2">
                <span className="truncate">
                  <span className="text-slate-500">{s.episode}-{s.ord + 1} </span>
                  {s.title || "未命名"}
                </span>
                <span
                  className={`ml-auto shrink-0 rounded px-1.5 py-0.5 text-[10px] ${
                    s.status === "ready"
                      ? "bg-emerald-950 text-emerald-300"
                      : s.status === "failed"
                        ? "bg-rose-950 text-rose-300"
                        : s.status === "draft"
                          ? "bg-ink-600 text-slate-400"
                          : "bg-amber-950 text-amber-300"
                  }`}
                >
                  {STATUS_LABEL[s.status] ?? s.status}
                </span>
              </div>
              <div className="mt-0.5 text-[11px] text-slate-500">
                {s.duration_secs} 秒 · {s.prompt_zh ? s.prompt_zh.slice(0, 14) : "还没写提示词"}
              </div>
            </button>
          ))}
        </div>
        <div className="border-t border-ink-600 p-3">
          <button className="btn btn-primary w-full" onClick={() => void merge()}>
            合并成片
          </button>
          {merged && (
            <div className="mt-2 space-y-1 text-xs">
              <div className="break-all text-emerald-300">{merged}</div>
              <button
                className="btn w-full"
                onClick={() => void api.revealPath(merged.split("（")[0])}
              >
                在文件夹中显示
              </button>
            </div>
          )}
        </div>
      </aside>

      {/* 右：分镜详情 */}
      <section className="min-w-0 flex-1 overflow-auto">
        {error && (
          <div className="m-4 rounded border border-rose-800 bg-rose-950/40 px-3 py-2 text-sm text-rose-300">
            {error}
          </div>
        )}
        {notice && (
          <div className="m-4 rounded border border-emerald-800 bg-emerald-950/30 px-3 py-2 text-sm text-emerald-300">
            {notice}
          </div>
        )}
        {!active && <div className="p-6 text-sm text-slate-400">左边选一个分镜。</div>}
        {active && <SceneScriptInfo scene={active} />}
        {active && <SceneDetail scene={active} onChanged={reload} onError={setError} onNotice={setNotice} />}
      </section>
    </div>
    </div>
  );
}

interface DialogueLine {
  character: string;
  speech_type: string;
  text: string;
}

const CAST_KIND: Record<string, string> = { visible: "出镜", voice: "只发声", mentioned: "被提及" };

/** 剧本产出的只读信息：出场角色、画面提示词、地点道具、对白。手建的分镜没有这些，不显示。 */
function SceneScriptInfo({ scene }: { scene: Scene }) {
  const [cast, setCast] = useState<SceneCharacter[]>([]);
  const [names, setNames] = useState<Record<string, Character>>({});

  useEffect(() => {
    let alive = true;
    void (async () => {
      try {
        const [c, d] = await Promise.all([api.listSceneCharacters(scene.id), api.getDrama(scene.project_id)]);
        if (!alive) return;
        setCast(c);
        setNames(Object.fromEntries(d.characters.map((x) => [x.id, x])));
      } catch {
        /* 只读信息，读不到就不显示 */
      }
    })();
    return () => {
      alive = false;
    };
  }, [scene.id, scene.project_id]);

  let dialogues: DialogueLine[] = [];
  let props: string[] = [];
  try {
    dialogues = JSON.parse(scene.dialogues_json || "[]");
    props = JSON.parse(scene.props_json || "[]");
  } catch {
    /* 破损就当没有 */
  }
  if (!scene.image_prompt && cast.length === 0 && dialogues.length === 0 && !scene.location) return null;

  return (
    <div className="card m-4 mb-0 space-y-2 text-xs text-slate-300">
      <div className="text-sm font-medium text-slate-200">剧本信息（只读）</div>
      {cast.length > 0 && (
        <div className="flex flex-wrap gap-1.5">
          {cast.map((c) => {
            const ch = names[c.character_id];
            return (
              <span key={c.character_id + c.kind} className="rounded bg-ink-700 px-1.5 py-0.5">
                {ch?.name ?? "？"} · {CAST_KIND[c.kind] ?? c.kind}
                {c.kind === "visible" && (ch?.selected_image_id ? " · 已挂标准像" : " · 无标准像")}
              </span>
            );
          })}
        </div>
      )}
      {(scene.location || props.length > 0) && (
        <div className="text-slate-400">
          {scene.location && <>地点：{scene.location}　</>}
          {props.length > 0 && <>道具：{props.join("、")}</>}
        </div>
      )}
      {scene.image_prompt && (
        <div>
          <span className="text-slate-500">画面提示词（生图优先用）：</span>
          {scene.image_prompt}
        </div>
      )}
      {dialogues.length > 0 && (
        <div className="space-y-0.5">
          {dialogues.map((d, i) => (
            <div key={i}>
              <span className="text-slate-500">{d.character}：</span>
              {d.text}
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

function SceneDetail({
  scene,
  onChanged,
  onError,
  onNotice,
}: {
  scene: Scene;
  onChanged: () => Promise<void>;
  onError: (e: string) => void;
  onNotice: (s: string) => void;
}) {
  const [promptZh, setPromptZh] = useState(scene.prompt_zh);
  const [promptEn, setPromptEn] = useState(scene.prompt_en);
  const [duration, setDuration] = useState(scene.duration_secs);
  const [refs, setRefs] = useState<SceneReference[]>([]);
  const [candidates, setCandidates] = useState<VideoCandidate[]>([]);
  const [images, setImages] = useState<SceneImage[]>([]);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    setPromptZh(scene.prompt_zh);
    setPromptEn(scene.prompt_en);
    setDuration(scene.duration_secs);
  }, [scene.id, scene.prompt_zh, scene.prompt_en, scene.duration_secs]);

  const loadRefs = useCallback(async () => {
    try {
      setRefs(await api.listReferences(scene.id));
    } catch (e) {
      onError(String(e));
    }
  }, [scene.id, onError]);

  const loadCandidates = useCallback(async () => {
    try {
      setCandidates(await api.listCandidates(scene.id));
    } catch (e) {
      onError(String(e));
    }
  }, [scene.id, onError]);

  const loadImages = useCallback(async () => {
    try {
      setImages(await api.listSceneImages(scene.id));
    } catch (e) {
      onError(String(e));
    }
  }, [scene.id, onError]);

  useEffect(() => {
    void loadRefs();
    void loadCandidates();
    void loadImages();
  }, [loadRefs, loadCandidates, loadImages]);

  // 生成中就定时刷候选
  const polling = useRef<number | null>(null);
  useEffect(() => {
    const running =
      candidates.some((c) => c.status === "pending" || c.status === "running") ||
      images.some((i) => i.status === "pending" || i.status === "running");
    if (running && polling.current == null) {
      polling.current = window.setInterval(() => {
        void loadCandidates();
        void loadImages();
        void onChanged();
      }, 4000);
    } else if (!running && polling.current != null) {
      window.clearInterval(polling.current);
      polling.current = null;
    }
    return () => {
      if (polling.current != null) {
        window.clearInterval(polling.current);
        polling.current = null;
      }
    };
  }, [candidates, images, loadCandidates, loadImages, onChanged]);

  const save = async () => {
    setBusy(true);
    try {
      await api.updateScene(scene.id, promptZh, promptEn, duration);
      await onChanged();
      onNotice("已保存");
    } catch (e) {
      onError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const pickImage = async (role: string) => {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const picked = await open({
      multiple: false,
      filters: [{ name: "图片", extensions: ["png", "jpg", "jpeg", "webp"] }],
    });
    if (typeof picked !== "string") return;
    const name = picked.split(/[\\/]/).pop() ?? picked;
    try {
      await api.addReference(scene.id, role, picked, name);
      await loadRefs();
    } catch (e) {
      onError(String(e));
    }
  };

  const move = async (index: number, delta: number) => {
    const ids = refs.map((r) => r.id);
    const target = index + delta;
    if (target < 0 || target >= ids.length) return;
    [ids[index], ids[target]] = [ids[target], ids[index]];
    try {
      setRefs(await api.reorderReferences(scene.id, ids));
    } catch (e) {
      onError(String(e));
    }
  };

  const removeRef = async (id: string) => {
    try {
      await api.removeReference(id);
      await loadRefs();
    } catch (e) {
      onError(String(e));
    }
  };

  const generate = async () => {
    setBusy(true);
    onNotice("");
    try {
      const r = await api.generateSceneVideo(scene.id);
      await loadCandidates();
      await onChanged();
      onNotice(
        `已提交。栖枢一条 5 秒视频要跑 5–10 分钟，完成后这里会自动出现候选。` +
          `\n实际提交的提示词：\n${r.prompt_sent}`,
      );
    } catch (e) {
      onError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const generateImage = async () => {
    setBusy(true);
    onNotice("");
    try {
      const r = await api.generateSceneImage(scene.id);
      await loadImages();
      onNotice(
        `已提交生图（${r.size} / ${r.quality}），栖枢大约 2–3 分钟出图。
` +
          `实际提交的提示词：
${r.prompt_sent}`,
      );
    } catch (e) {
      onError(String(e));
    } finally {
      setBusy(false);
    }
  };

  // 旧仓库「AI 重新设计」：按静止首帧规则重写画面提示词，写回分镜
  const redesignImagePrompt = async () => {
    setBusy(true);
    onNotice("");
    try {
      const p = await api.redesignSceneImagePrompt(scene.id);
      await onChanged();
      onNotice(`画面提示词已重新设计，点「生成画面」用它出图：\n${p}`);
    } catch (e) {
      onError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const selectImage = async (id: string) => {
    try {
      await api.selectSceneImage(id);
      await loadImages();
    } catch (e) {
      onError(String(e));
    }
  };

  const useImageAsRef = async (id: string) => {
    try {
      await api.useSceneImageAsReference(id);
      await loadRefs();
      onNotice("已把这张画面加成分镜图关键帧参考（视频里编号排最后）。");
    } catch (e) {
      onError(String(e));
    }
  };

  const cancelImage = async (id: string) => {
    try {
      await api.cancelSceneImage(id);
      await loadImages();
    } catch (e) {
      onError(String(e));
    }
  };

  const select = async (id: string) => {
    try {
      await api.selectCandidate(id);
      await loadCandidates();
      await onChanged();
    } catch (e) {
      onError(String(e));
    }
  };

  const cancel = async (id: string) => {
    try {
      await api.cancelCandidate(id);
      await loadCandidates();
    } catch (e) {
      onError(String(e));
    }
  };

  return (
    <div className="space-y-4 p-5">
      <div className="flex items-center gap-3">
        <h2 className="text-base font-semibold text-slate-100">{scene.title || "未命名分镜"}</h2>
        <span className="rounded bg-ink-600 px-2 py-0.5 text-xs text-slate-400">
          {STATUS_LABEL[scene.status] ?? scene.status}
        </span>
      </div>

      {/* 提示词 */}
      <div className="card space-y-3">
        <div>
          <label className="label">中文提示词（给人看 / 兜底提交）</label>
          <textarea
            className="field h-20 resize-y"
            value={promptZh}
            placeholder="例如：林小满推开门，站在雨里的公交站台"
            onChange={(e) => setPromptZh(e.target.value)}
          />
        </div>
        <div>
          <label className="label">英文执行稿（逐字提交给栖枢）</label>
          <textarea
            className="field h-28 resize-y font-mono text-xs"
            value={promptEn}
            placeholder={"[Shot 1] The girl in <Picture 1> pushes the door open and stands under the rain."}
            onChange={(e) => setPromptEn(e.target.value)}
          />
          <p className="mt-1 text-xs text-slate-500">
            留空则用中文提示词。写了「参考图2」「图 2」这类会自动转成 &lt;Picture 2&gt;。
          </p>
        </div>
        <div className="flex items-end gap-3">
          <div className="w-28">
            <label className="label">时长（秒）</label>
            <input
              className="field"
              type="number"
              min={4}
              max={15}
              value={duration}
              onChange={(e) => setDuration(Number(e.target.value))}
            />
          </div>
          <button className="btn" disabled={busy} onClick={() => void save()}>
            保存
          </button>
          <button className="btn" disabled={busy} onClick={() => void redesignImagePrompt()}>
            AI 重新设计画面
          </button>
          <button className="btn" disabled={busy} onClick={() => void generateImage()}>
            {images.length > 0 ? "重新生成画面" : "生成画面"}
          </button>
          <button className="btn btn-primary" disabled={busy} onClick={() => void generate()}>
            生成视频
          </button>
        </div>
        <p className="text-xs text-slate-500">
          栖枢时长只收 4–15 的整数（2K 只收 5/10/15）；提示词优化器已关掉，英文执行稿会一字不差送上去。
          生图优先用画面提示词（「AI 重新设计画面」按旧仓库静止首帧规则写），模型 rsclaw-image-v3 纯文生图，全高清尺寸。
        </p>
      </div>

      {/* 参考图 */}
      <div className="card">
        <div className="mb-2 flex items-center">
          <span className="text-sm font-medium text-slate-200">参考图</span>
          <span className="ml-2 text-xs text-slate-500">
            顺序就是 &lt;Picture N&gt; 的编号，角色图排在最前
          </span>
        </div>
        {refs.length === 0 ? (
          <div className="mb-2 text-xs text-slate-500">还没有参考图。</div>
        ) : (
          <ul className="mb-3 space-y-1">
            {refs.map((r, i) => (
              <li key={r.id} className="flex items-center gap-2 text-sm">
                <span className="w-20 shrink-0 whitespace-nowrap font-mono text-xs text-accent">
                  &lt;Picture {i + 1}&gt;
                </span>
                <span className="w-16 shrink-0 text-xs text-slate-400">
                  {ROLES.find((x) => x.value === r.role)?.label ?? r.role}
                </span>
                <span className="truncate text-slate-300">{r.label}</span>
                <span className="ml-auto flex shrink-0 gap-1">
                  <button className="btn px-2 py-0.5 text-xs" onClick={() => void move(i, -1)}>
                    ↑
                  </button>
                  <button className="btn px-2 py-0.5 text-xs" onClick={() => void move(i, 1)}>
                    ↓
                  </button>
                  <button
                    className="btn btn-danger px-2 py-0.5 text-xs"
                    onClick={() => void removeRef(r.id)}
                  >
                    删
                  </button>
                </span>
              </li>
            ))}
          </ul>
        )}
        <div className="flex flex-wrap gap-2">
          {ROLES.map((r) => (
            <button
              key={r.value}
              className="btn"
              title={r.hint}
              onClick={() => void pickImage(r.value)}
            >
              + {r.label}
            </button>
          ))}
        </div>
      </div>

      {/* 分镜画面（生图） */}
      <div className="card">
        <div className="mb-2 flex items-center">
          <span className="text-sm font-medium text-slate-200">分镜画面</span>
          <span className="ml-2 text-xs text-slate-500">
            栖枢文生图出的静止首帧；「分镜图用于视频」后作为关键帧参考喂给视频
          </span>
        </div>
        {images.length === 0 ? (
          <div className="text-xs text-slate-500">
            等待生成画面。可先点「AI 重新设计画面」，再点「生成画面」。
          </div>
        ) : (
          <ul className="space-y-2">
            {images.map((im) => (
              <li
                key={im.id}
                className="flex items-start gap-3 rounded border border-ink-600 p-2"
              >
                <div className="w-28 shrink-0">
                  {im.file_path ? (
                    <img
                      src={fileSrc(im.file_path)}
                      alt="分镜画面"
                      className="w-full rounded bg-ink-700"
                    />
                  ) : (
                    <div className="flex h-16 items-center justify-center rounded bg-ink-700 text-[10px] text-slate-500">
                      {im.status === "failed" ? "失败" : "生成中…"}
                    </div>
                  )}
                </div>
                <div className="min-w-0 flex-1 text-xs text-slate-400">
                  <div className="flex items-center gap-2">
                    <span
                      className={`rounded px-1.5 py-0.5 ${
                        im.status === "completed"
                          ? "bg-emerald-950 text-emerald-300"
                          : im.status === "failed"
                            ? "bg-rose-950 text-rose-300"
                            : "bg-amber-950 text-amber-300"
                      }`}
                    >
                      {im.status}
                    </span>
                    {im.selected === 1 && (
                      <span className="rounded bg-accent-soft px-1.5 py-0.5 text-accent">
                        已选定
                      </span>
                    )}
                  </div>
                  <div className="mt-1">
                    {im.size ?? "—"} · {im.quality ?? "—"}
                    {im.width ? ` · ${im.width}×${im.height}` : ""}
                  </div>
                  {im.prompt_sent && (
                    <div className="mt-0.5 line-clamp-2 text-slate-500">{im.prompt_sent}</div>
                  )}
                  {im.provider_job_id && (
                    <div className="mt-0.5 break-all font-mono text-[10px] text-slate-600">
                      {im.provider_job_id}
                    </div>
                  )}
                  {im.error && <div className="mt-1 text-rose-300">{im.error}</div>}
                </div>
                <div className="flex shrink-0 flex-col gap-1">
                  {im.status === "completed" && im.selected !== 1 && (
                    <button
                      className="btn px-2 py-0.5 text-xs"
                      onClick={() => void selectImage(im.id)}
                    >
                      选它
                    </button>
                  )}
                  {im.status === "completed" && (
                    <button
                      className="btn px-2 py-0.5 text-xs"
                      onClick={() => void useImageAsRef(im.id)}
                    >
                      分镜图用于视频
                    </button>
                  )}
                  {(im.status === "pending" || im.status === "running") && (
                    <button
                      className="btn btn-danger px-2 py-0.0.5 text-xs"
                      onClick={() => void cancelImage(im.id)}
                    >
                      取消
                    </button>
                  )}
                </div>
              </li>
            ))}
          </ul>
        )}
      </div>

      {/* 候选 */}
      <div className="card">
        <div className="mb-2 flex items-center">
          <span className="text-sm font-medium text-slate-200">候选</span>
          <span className="ml-2 text-xs text-slate-500">选定的那条会参与合并成片</span>
        </div>
        {candidates.length === 0 ? (
          <div className="text-xs text-slate-500">还没有候选，点上面的「生成视频」。</div>
        ) : (
          <ul className="space-y-2">
            {candidates.map((c) => (
              <li key={c.id} className="flex items-start gap-3 rounded border border-ink-600 p-2">
                <div className="w-28 shrink-0">
                  {c.file_path ? (
                    <video
                      src={fileSrc(c.file_path)}
                      className="w-full rounded bg-black"
                      controls
                      preload="metadata"
                    />
                  ) : (
                    <div className="flex h-16 items-center justify-center rounded bg-ink-700 text-[10px] text-slate-500">
                      {c.status === "failed" ? "失败" : "生成中…"}
                    </div>
                  )}
                </div>
                <div className="min-w-0 flex-1 text-xs text-slate-400">
                  <div className="flex items-center gap-2">
                    <span
                      className={`rounded px-1.5 py-0.5 ${
                        c.status === "completed"
                          ? "bg-emerald-950 text-emerald-300"
                          : c.status === "failed"
                            ? "bg-rose-950 text-rose-300"
                            : "bg-amber-950 text-amber-300"
                      }`}
                    >
                      {c.status}
                    </span>
                    {c.selected === 1 && (
                      <span className="rounded bg-accent-soft px-1.5 py-0.5 text-accent">已选定</span>
                    )}
                  </div>
                  <div className="mt-1">
                    {fmtDuration(c.duration_secs)}
                    {c.width ? ` · ${c.width}×${c.height}` : ""}
                    {c.has_audio === false ? " · 无音轨" : ""}
                  </div>
                  {c.provider_job_id && (
                    <div className="mt-0.5 break-all font-mono text-[10px] text-slate-600">
                      {c.provider_job_id}
                    </div>
                  )}
                  {c.error && <div className="mt-1 text-rose-300">{c.error}</div>}
                </div>
                <div className="flex shrink-0 flex-col gap-1">
                  {c.status === "completed" && c.selected !== 1 && (
                    <button className="btn px-2 py-0.5 text-xs" onClick={() => void select(c.id)}>
                      选它
                    </button>
                  )}
                  {(c.status === "pending" || c.status === "running") && (
                    <button className="btn btn-danger px-2 py-0.5 text-xs" onClick={() => void cancel(c.id)}>
                      取消
                    </button>
                  )}
                </div>
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  );
}
