import { useEffect, useRef, useState } from "react";
import { api, fileSrc, type StoryboardTarget, type VideoCandidate } from "../api";

export default function VideoFramePicker({ candidate, onSaved, onError }: {
  candidate: VideoCandidate; onSaved: () => Promise<void>; onError: (message: string) => void;
}) {
  const video = useRef<HTMLVideoElement>(null);
  const [time, setTime] = useState(0);
  const [fps, setFps] = useState<number | null>(null);
  const [duration, setDuration] = useState(0);
  const [target, setTarget] = useState<StoryboardTarget>("start");
  const [moment, setMoment] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    let active = true;
    api.videoFrameInfo(candidate.id).then(info => {
      if (active) { setFps(info.fps); setDuration(info.duration_secs); }
    }).catch(e => { if (active) onError(String(e)); });
    return () => { active = false; };
  }, [candidate.id]);
  const seek = (value: number) => {
    const v = video.current;
    if (!v) return;
    v.pause();
    const next = Math.max(0, Math.min(value, Math.max(0, duration - (fps ? 1 / fps : 0.001))));
    v.currentTime = next; setTime(next);
  };
  const save = async () => {
    const v = video.current;
    if (!v || v.seeking) return;
    setBusy(true); v.pause();
    try {
      await api.extractVideoFrame(candidate.id, v.currentTime, target, target === "keyframe" ? moment : "");
      await onSaved();
    } catch (e) { onError(String(e)); }
    finally { setBusy(false); }
  };
  return <div className="space-y-2">
    <video ref={video} src={fileSrc(candidate.file_path)} controls preload="metadata" className="w-full rounded"
      onTimeUpdate={e => setTime(e.currentTarget.currentTime)}
      onLoadedMetadata={e => setDuration(e.currentTarget.duration)} />
    <div className="flex flex-wrap items-center gap-2 text-xs">
      <button disabled={!fps || busy} onClick={() => seek(time - 1 / fps!)}>上一帧</button>
      <button disabled={!fps || busy} onClick={() => seek(time + 1 / fps!)}>下一帧</button>
      <span>{time.toFixed(3)}s / {duration.toFixed(3)}s · {fps ? `${fps.toFixed(3)} fps（变帧率仅近似步进）` : "帧率未知"}</span>
      <input aria-label="抽帧时间（秒）" type="number" min="0" max={duration} step={fps ? 1 / fps : 0.001}
        value={time} onChange={e => seek(Number(e.target.value))} className="w-24 rounded bg-slate-900 p-1" />
      <select aria-label="抽帧用途" value={target} onChange={e => setTarget(e.target.value as StoryboardTarget)} className="rounded bg-slate-900 p-1">
        <option value="start">首帧</option><option value="keyframe">关键帧</option><option value="end">尾帧</option>
      </select>
      {target === "keyframe" && <input aria-label="关键帧瞬间" placeholder="说明此刻的动作/状态" value={moment}
        onChange={e => setMoment(e.target.value)} className="rounded bg-slate-900 p-1" />}
      <button disabled={busy || (target === "keyframe" && !moment.trim())} onClick={save}>
        {busy ? "抽帧中…" : "保存当前帧为画面候选"}
      </button>
    </div>
    <p className="text-xs text-slate-400">后端以原视频分辨率提取PNG，不自动选定或用于视频。请在画面候选中预览确认。</p>
  </div>;
}
