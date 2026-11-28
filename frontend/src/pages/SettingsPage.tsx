import { useEffect, useState } from "react";
import { api, type SettingsInput, type SettingsView } from "../api";

const RESOLUTIONS = ["480p", "720p", "1080p", "2k"];
const IMAGE_QUALITIES = ["auto", "low", "medium", "high", "standard", "hd"];

export default function SettingsPage() {
  const [view, setView] = useState<SettingsView | null>(null);
  const [form, setForm] = useState<SettingsInput>({
    qishu_base_url: "",
    qishu_api_key: "",
    video_resolution: "720p",
    video_generate_audio: true,
    video_concurrency: 2,
    poll_interval_secs: 3,
    image_quality: "medium",
    text_base_url: "",
    text_api_key: "",
    text_model: "",
  });
  const [msg, setMsg] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    api
      .getSettings()
      .then((s) => {
        setView(s);
        setForm((f) => ({
          ...f,
          qishu_base_url: s.qishu_base_url,
          video_resolution: s.video_resolution,
          video_generate_audio: s.video_generate_audio,
          video_concurrency: s.video_concurrency,
          poll_interval_secs: s.poll_interval_secs,
          image_quality: s.image_quality,
          text_base_url: s.text_base_url,
          text_model: s.text_model,
        }));
      })
      .catch((e) => setError(String(e)));
  }, []);

  const save = async () => {
    setError(null);
    setMsg(null);
    try {
      const s = await api.saveSettings(form);
      setView(s);
      setMsg("已保存");
      setForm((f) => ({ ...f, qishu_api_key: "", text_api_key: "" }));
    } catch (e) {
      setError(String(e));
    }
  };

  return (
    <div className="h-full overflow-auto p-6">
      <div className="mx-auto max-w-2xl">
        <h1 className="mb-4 text-lg font-semibold text-slate-100">设置</h1>

        {error && (
          <div className="mb-4 rounded border border-rose-800 bg-rose-950/40 px-3 py-2 text-sm text-rose-300">
            {error}
          </div>
        )}
        {msg && (
          <div className="mb-4 rounded border border-emerald-800 bg-emerald-950/30 px-3 py-2 text-sm text-emerald-300">
            {msg}
          </div>
        )}

        <div className="card space-y-4">
          <div>
            <label className="label">栖枢 API Key</label>
            <input
              className="field"
              type="password"
              value={form.qishu_api_key}
              placeholder={view?.qishu_api_key_masked || "sk-rsclaw-..."}
              onChange={(e) => setForm({ ...form, qishu_api_key: e.target.value })}
            />
            <p className="mt-1 text-xs text-slate-500">
              只存在本机数据库里，不写日志。当前：{view?.qishu_api_key_masked || "未设置"}
            </p>
          </div>

          <div>
            <label className="label">Base URL</label>
            <input
              className="field"
              value={form.qishu_base_url}
              onChange={(e) => setForm({ ...form, qishu_base_url: e.target.value })}
            />
            <p className="mt-1 text-xs text-slate-500">
              实测可用的是 https://art.qishu.chenganhd.cn/api/gen；
              官网写的 https://qishu.duoduoyun.work/api/gen 用同一把 Key 一律 401。
            </p>
          </div>

          <div className="grid grid-cols-2 gap-4">
            <div>
              <label className="label">分辨率</label>
              <select
                className="field"
                value={form.video_resolution}
                onChange={(e) => setForm({ ...form, video_resolution: e.target.value })}
              >
                {RESOLUTIONS.map((r) => (
                  <option key={r} value={r}>
                    {r}
                  </option>
                ))}
              </select>
            </div>
            <div>
              <label className="label">轮询间隔（秒）</label>
              <input
                className="field"
                type="number"
                min={1}
                max={60}
                value={form.poll_interval_secs}
                onChange={(e) =>
                  setForm({ ...form, poll_interval_secs: Number(e.target.value) })
                }
              />
            </div>
            <div>
              <label className="label">同时生成数</label>
              <input
                className="field"
                type="number"
                min={1}
                max={8}
                value={form.video_concurrency}
                onChange={(e) =>
                  setForm({ ...form, video_concurrency: Number(e.target.value) })
                }
              />
            </div>
            <div>
              <label className="label">生图画质</label>
              <select
                className="field"
                value={form.image_quality}
                onChange={(e) => setForm({ ...form, image_quality: e.target.value })}
              >
                {IMAGE_QUALITIES.map((q) => (
                  <option key={q} value={q}>
                    {q}
                  </option>
                ))}
              </select>
            </div>
            <div className="flex items-end gap-2">
              <label className="flex items-center gap-2 text-sm text-slate-300">
                <input
                  type="checkbox"
                  checked={form.video_generate_audio}
                  onChange={(e) =>
                    setForm({ ...form, video_generate_audio: e.target.checked })
                  }
                />
                成片自带音轨（台词靠它说出来）
              </label>
            </div>
          </div>

          <div className="border-t border-ink-600 pt-4">
            <p className="mb-3 text-sm font-medium text-slate-300">文本模型（创作方案 / 剧本 / 角色档案）</p>
            <div className="space-y-4">
              <div>
                <label className="label">API Key</label>
                <input
                  className="field"
                  type="password"
                  value={form.text_api_key}
                  placeholder={view?.text_api_key_masked || "MiniMax Key"}
                  onChange={(e) => setForm({ ...form, text_api_key: e.target.value })}
                />
                <p className="mt-1 text-xs text-slate-500">
                  只存在本机数据库里。当前：{view?.text_api_key_masked || "未设置"}
                </p>
              </div>
              <div className="grid grid-cols-2 gap-4">
                <div>
                  <label className="label">Base URL（OpenAI 兼容）</label>
                  <input
                    className="field"
                    value={form.text_base_url}
                    placeholder="https://api.minimax.cn/v1"
                    onChange={(e) => setForm({ ...form, text_base_url: e.target.value })}
                  />
                </div>
                <div>
                  <label className="label">模型</label>
                  <input
                    className="field"
                    value={form.text_model}
                    placeholder="MiniMax-M3.1-Flash"
                    onChange={(e) => setForm({ ...form, text_model: e.target.value })}
                  />
                </div>
              </div>
            </div>
          </div>

          <button className="btn btn-primary" onClick={() => void save()}>
            保存设置
          </button>
        </div>

        <div className="card mt-4 text-xs leading-relaxed text-slate-400">
          <p className="mb-1 font-medium text-slate-300">实测提醒（2026-11-23 / 11-28）</p>
          <p>· 一条 5 秒 480p 视频要跑 5–10 分钟，界面显示「生成中」是正常的。</p>
          <p>· 时长只能是 4–15 的整数（2K 只收 5/10/15）；分辨率大小写敏感；模型只有 rsclaw-video-v3。</p>
          <p>· 提交时关掉了提示词优化器，英文执行稿逐字送上去。</p>
          <p>· 取消任务能不能免扣费未知，栖枢没有账单接口，只能去后台看。</p>
          <p>· 生图走 rsclaw-image-v3，1024x1024 low 实测约 2.5 分钟出图；尺寸任意「宽x高」都收。</p>
        </div>
      </div>
    </div>
  );
}
