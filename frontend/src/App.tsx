import { useState } from "react";
import ProjectsPage from "./pages/ProjectsPage";
import ProjectPage from "./pages/ProjectPage";
import SettingsPage from "./pages/SettingsPage";

type View =
  | { name: "projects" }
  | { name: "project"; id: string }
  | { name: "settings" };

export default function App() {
  const [view, setView] = useState<View>({ name: "projects" });

  return (
    <div className="flex h-full flex-col">
      <header className="flex items-center gap-4 border-b border-ink-600 bg-ink-800 px-5 py-3">
        <div className="text-base font-semibold tracking-wide text-slate-100">
          漫剧工作台
          <span className="ml-2 text-xs font-normal text-slate-500">云算力 · 栖枢视频</span>
        </div>
        <nav className="ml-6 flex gap-1 text-sm">
          <button
            className={`rounded px-3 py-1.5 ${view.name !== "settings" ? "bg-ink-600 text-slate-100" : "text-slate-400 hover:text-slate-200"}`}
            onClick={() => setView({ name: "projects" })}
          >
            项目
          </button>
          <button
            className={`rounded px-3 py-1.5 ${view.name === "settings" ? "bg-ink-600 text-slate-100" : "text-slate-400 hover:text-slate-200"}`}
            onClick={() => setView({ name: "settings" })}
          >
            设置
          </button>
        </nav>
        {view.name === "project" && (
          <button
            className="ml-auto text-sm text-slate-400 hover:text-slate-200"
            onClick={() => setView({ name: "projects" })}
          >
            ← 返回项目列表
          </button>
        )}
      </header>

      <main className="min-h-0 flex-1 overflow-hidden">
        {view.name === "projects" && <ProjectsPage onOpen={(id) => setView({ name: "project", id })} />}
        {view.name === "project" && <ProjectPage projectId={view.id} />}
        {view.name === "settings" && <SettingsPage />}
      </main>
    </div>
  );
}
