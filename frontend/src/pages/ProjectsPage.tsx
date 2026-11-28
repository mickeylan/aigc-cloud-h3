import { useEffect, useState } from "react";
import { api, type Project } from "../api";

const ASPECT_RATIOS = ["9:16", "16:9", "4:3", "3:4", "21:9", "1:1"];

export default function ProjectsPage({ onOpen }: { onOpen: (id: string) => void }) {
  const [projects, setProjects] = useState<Project[]>([]);
  const [title, setTitle] = useState("");
  const [ratio, setRatio] = useState("9:16");
  const [error, setError] = useState<string | null>(null);

  const reload = async () => {
    try {
      setProjects(await api.listProjects());
    } catch (e) {
      setError(String(e));
    }
  };

  useEffect(() => {
    void reload();
  }, []);

  const create = async () => {
    if (!title.trim()) return;
    setError(null);
    try {
      const p = await api.createProject(title.trim(), ratio);
      setTitle("");
      await reload();
      onOpen(p.id);
    } catch (e) {
      setError(String(e));
    }
  };

  const remove = async (id: string) => {
    if (!confirm("删除项目会连同分镜、候选一起删除，确定？")) return;
    setError(null);
    try {
      await api.deleteProject(id);
      await reload();
    } catch (e) {
      setError(String(e));
    }
  };

  return (
    <div className="h-full overflow-auto p-6">
      <div className="mx-auto max-w-4xl">
        <h1 className="mb-4 text-lg font-semibold text-slate-100">项目</h1>

        {error && (
          <div className="mb-4 rounded border border-rose-800 bg-rose-950/40 px-3 py-2 text-sm text-rose-300">
            {error}
          </div>
        )}

        <div className="card mb-5 flex items-end gap-3">
          <div className="flex-1">
            <label className="label">项目名</label>
            <input
              className="field"
              value={title}
              placeholder="例如：夜班公交"
              onChange={(e) => setTitle(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && void create()}
            />
          </div>
          <div className="w-32">
            <label className="label">画幅</label>
            <select className="field" value={ratio} onChange={(e) => setRatio(e.target.value)}>
              {ASPECT_RATIOS.map((r) => (
                <option key={r} value={r}>
                  {r}
                </option>
              ))}
            </select>
          </div>
          <button className="btn btn-primary" onClick={() => void create()}>
            新建项目
          </button>
        </div>

        {projects.length === 0 ? (
          <div className="card text-sm text-slate-400">还没有项目。先建一个，再往里加分镜。</div>
        ) : (
          <div className="grid gap-3">
            {projects.map((p) => (
              <div key={p.id} className="card flex items-center gap-4">
                <button
                  className="flex-1 text-left"
                  onClick={() => onOpen(p.id)}
                >
                  <div className="font-medium text-slate-100">{p.title}</div>
                  <div className="mt-0.5 text-xs text-slate-500">
                    画幅 {p.aspect_ratio} · 创建于 {p.created_at.slice(0, 16).replace("T", " ")}
                  </div>
                </button>
                <button className="btn btn-danger" onClick={() => void remove(p.id)}>
                  删除
                </button>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
