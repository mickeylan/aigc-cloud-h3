import { useCallback, useEffect, useRef, useState } from 'react';

type ExportKind = 'composite' | 'mask';
type Props = { onClose: () => void; width?: number; height?: number; onExport?: (blob: Blob, kind: ExportKind) => Promise<void> };
type Layer = { id: string; name: string; url: string; image: HTMLImageElement; x: number; y: number; width: number; height: number };
type Tool = 'move' | 'pen' | 'mask' | 'erase';

const MAX_FILES = 20;
const MAX_BYTES = 20 * 1024 * 1024;
const clamp = (n: number, min: number, max: number) => Math.min(max, Math.max(min, n));

function canvasBlob(canvas: HTMLCanvasElement): Promise<Blob> {
  return new Promise((resolve, reject) => canvas.toBlob((blob) => blob ? resolve(blob) : reject(new Error('无法生成 PNG')), 'image/png'));
}

export default function ReferenceCanvas({ onClose, onExport, width = 1344, height = 768 }: Props) {
  const W = Math.max(1, Math.min(4096, Math.round(width)));
  const H = Math.max(1, Math.min(4096, Math.round(height)));
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const annotationRef = useRef<HTMLCanvasElement>();
  const maskRef = useRef<HTMLCanvasElement>();
  const layersRef = useRef<Layer[]>([]);
  const dragRef = useRef<{ x: number; y: number; layerX: number; layerY: number }>();
  const drawingRef = useRef(false);
  const [layers, setLayers] = useState<Layer[]>([]);
  const [selectedId, setSelectedId] = useState<string>();
  const [tool, setTool] = useState<Tool>('move');
  const [brushSize, setBrushSize] = useState(12);
  const [crop, setCrop] = useState({ x: 0, y: 0, w: W, h: H });
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const selected = layers.find((item) => item.id === selectedId);

  useEffect(() => {
    const annotation = document.createElement('canvas');
    const mask = document.createElement('canvas');
    annotation.width = mask.width = W;
    annotation.height = mask.height = H;
    annotationRef.current = annotation;
    maskRef.current = mask;
  }, []);

  const redraw = useCallback(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.clearRect(0, 0, W, H);
    ctx.fillStyle = '#f3f4f6';
    ctx.fillRect(0, 0, W, H);
    for (const layer of layersRef.current) ctx.drawImage(layer.image, layer.x, layer.y, layer.width, layer.height);
    if (annotationRef.current) ctx.drawImage(annotationRef.current, 0, 0);
    if (maskRef.current) { ctx.save(); ctx.globalAlpha = 0.45; ctx.drawImage(maskRef.current, 0, 0); ctx.restore(); }
    const current = layersRef.current.find((item) => item.id === selectedId);
    if (current) {
      ctx.strokeStyle = '#2563eb';
      ctx.lineWidth = 2;
      ctx.setLineDash([6, 4]);
      ctx.strokeRect(current.x, current.y, current.width, current.height);
      ctx.setLineDash([]);
    }
  }, [selectedId]);

  useEffect(() => { layersRef.current = layers; redraw(); }, [layers, redraw]);
  useEffect(() => { redraw(); }, [redraw]);
  useEffect(() => () => { for (const layer of layersRef.current) URL.revokeObjectURL(layer.url); }, []);

  const importFiles = async (files: FileList | null) => {
    if (!files) return;
    setError('');
    if (layers.length + files.length > MAX_FILES) { setError(`最多导入 ${MAX_FILES} 个图层`); return; }
    const incoming: Layer[] = [];
    for (const file of Array.from(files)) {
      if (!file.type.startsWith('image/')) { setError(`${file.name} 不是图片`); continue; }
      if (file.size > MAX_BYTES) { setError(`${file.name} 超过 20 MB`); continue; }
      const url = URL.createObjectURL(file);
      try {
        const image = new Image();
        await new Promise<void>((resolve, reject) => { image.onload = () => resolve(); image.onerror = () => reject(new Error('图片解码失败')); image.src = url; });
        if (!image.naturalWidth || image.naturalWidth > 16384 || image.naturalHeight > 16384) throw new Error('图片尺寸无效或过大');
        const scale = Math.min(1, W / image.naturalWidth, H / image.naturalHeight);
        const width = Math.max(1, Math.round(image.naturalWidth * scale));
        const height = Math.max(1, Math.round(image.naturalHeight * scale));
        incoming.push({ id: crypto.randomUUID(), name: file.name, url, image, x: Math.round((W - width) / 2), y: Math.round((H - height) / 2), width, height });
      } catch (reason) {
        URL.revokeObjectURL(url);
        setError(`${file.name}: ${reason instanceof Error ? reason.message : '导入失败'}`);
      }
    }
    if (incoming.length) { setLayers((old) => [...old, ...incoming]); setSelectedId(incoming[incoming.length - 1].id); }
  };

  const updateSelected = (patch: Partial<Pick<Layer, 'x' | 'y' | 'width' | 'height'>>) => {
    setLayers((old) => old.map((item) => item.id === selectedId ? { ...item, ...patch } : item));
  };
  const canvasPoint = (event: React.PointerEvent<HTMLCanvasElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    return { x: (event.clientX - rect.left) * W / rect.width, y: (event.clientY - rect.top) * H / rect.height };
  };
  const drawPoint = (from: { x: number; y: number }, to: { x: number; y: number }) => {
    const target = tool === 'pen' ? annotationRef.current : maskRef.current;
    const ctx = target?.getContext('2d');
    if (!ctx) return;
    ctx.save();
    ctx.lineCap = 'round'; ctx.lineJoin = 'round'; ctx.lineWidth = brushSize;
    ctx.globalCompositeOperation = tool === 'erase' ? 'destination-out' : 'source-over';
    ctx.strokeStyle = tool === 'pen' ? '#ef4444' : '#fff';
    ctx.beginPath();
    if (Math.hypot(to.x - from.x, to.y - from.y) < 1) {
      ctx.fillStyle = ctx.strokeStyle;
      ctx.arc(from.x, from.y, brushSize / 2, 0, Math.PI * 2); ctx.fill();
    } else { ctx.moveTo(from.x, from.y); ctx.lineTo(to.x, to.y); ctx.stroke(); }
    ctx.restore();
    redraw();
  };
  const lastRef = useRef({ x: 0, y: 0 });
  const pointerDown = (event: React.PointerEvent<HTMLCanvasElement>) => {
    event.currentTarget.setPointerCapture(event.pointerId);
    const point = canvasPoint(event); lastRef.current = point;
    if (tool === 'move' && selected) dragRef.current = { ...point, layerX: selected.x, layerY: selected.y };
    else if (tool !== 'move') { drawingRef.current = true; drawPoint(point, { x: point.x + 0.01, y: point.y + 0.01 }); }
  };
  const pointerMove = (event: React.PointerEvent<HTMLCanvasElement>) => {
    const point = canvasPoint(event);
    if (tool === 'move' && dragRef.current && selected) updateSelected({ x: Math.round(dragRef.current.layerX + point.x - dragRef.current.x), y: Math.round(dragRef.current.layerY + point.y - dragRef.current.y) });
    else if (drawingRef.current) drawPoint(lastRef.current, point);
    lastRef.current = point;
  };
  const pointerUp = () => { dragRef.current = undefined; drawingRef.current = false; };

  const reorder = (delta: number) => {
    const index = layers.findIndex((item) => item.id === selectedId);
    const next = index + delta;
    if (index < 0 || next < 0 || next >= layers.length) return;
    const copy = [...layers]; [copy[index], copy[next]] = [copy[next], copy[index]]; setLayers(copy);
  };
  const remove = () => {
    if (!selected) return;
    URL.revokeObjectURL(selected.url);
    setLayers((old) => old.filter((item) => item.id !== selected.id)); setSelectedId(undefined);
  };
  const exportImage = async (kind: ExportKind) => {
    setError('');
    const x = Math.round(crop.x), y = Math.round(crop.y), w = Math.round(crop.w), h = Math.round(crop.h);
    if (![x, y, w, h].every(Number.isFinite) || x < 0 || y < 0 || w < 1 || h < 1 || x + w > W || y + h > H || w > 8192 || h > 8192) { setError(`裁剪区域须在 0–${W} × 0–${H} 内且宽高为正数`); return; }
    setBusy(true);
    try {
      const output = document.createElement('canvas'); output.width = w; output.height = h;
      const ctx = output.getContext('2d'); if (!ctx) throw new Error('浏览器不支持 Canvas2D');
      if (kind === 'composite') {
        ctx.fillStyle = '#f3f4f6'; ctx.fillRect(0, 0, w, h);
        for (const layer of layersRef.current) ctx.drawImage(layer.image, layer.x - x, layer.y - y, layer.width, layer.height);
        if (annotationRef.current) ctx.drawImage(annotationRef.current, x, y, w, h, 0, 0, w, h);
      } else {
        ctx.fillStyle = '#000'; ctx.fillRect(0, 0, w, h);
        if (maskRef.current) ctx.drawImage(maskRef.current, x, y, w, h, 0, 0, w, h);
      }
      const blob = await canvasBlob(output);
      if (onExport) await onExport(blob, kind);
      else { const url = URL.createObjectURL(blob); const a = document.createElement('a'); a.href = url; a.download = kind === 'mask' ? 'mask.png' : 'composite.png'; a.click(); setTimeout(() => URL.revokeObjectURL(url), 1000); }
    } catch (reason) { setError(reason instanceof Error ? reason.message : '导出失败'); }
    finally { setBusy(false); }
  };

  const buttonStyle = (active = false): React.CSSProperties => ({ padding: '6px 10px', border: '1px solid #9ca3af', borderRadius: 4, background: active ? '#dbeafe' : '#fff', cursor: 'pointer' });
  return <section aria-label="参考画布编辑器" style={{ color: '#111827', background: '#fff', padding: 16, maxWidth: 1120 }}>
    <header style={{ display: 'flex', justifyContent: 'space-between', marginBottom: 12 }}><strong>参考画布</strong><button type="button" onClick={onClose} aria-label="关闭参考画布">关闭</button></header>
    {error && <div role="alert" style={{ color: '#b91c1c', marginBottom: 8 }}>{error}</div>}
    <div style={{ display: 'flex', gap: 16, alignItems: 'flex-start' }}>
      <div style={{ flex: 1, minWidth: 0 }}>
        <div role="toolbar" aria-label="画布工具" style={{ display: 'flex', gap: 6, flexWrap: 'wrap', marginBottom: 8 }}>
          <label style={buttonStyle()}>导入图片<input aria-label="选择本地图片（可多选）" type="file" accept="image/*" multiple onChange={(e) => { void importFiles(e.target.files); e.target.value = ''; }} style={{ display: 'none' }} /></label>
          {([['move', '移动图层'], ['pen', '标注笔'], ['mask', '蒙版画笔'], ['erase', '擦除蒙版']] as const).map(([value, label]) => <button key={value} type="button" style={buttonStyle(tool === value)} aria-pressed={tool === value} onClick={() => setTool(value)}>{label}</button>)}
          <label>笔刷大小 <input aria-label="笔刷大小" type="range" min="1" max="80" value={brushSize} onChange={(e) => setBrushSize(Number(e.target.value))} /> {brushSize}</label>
        </div>
        <canvas ref={canvasRef} width={W} height={H} aria-label="参考图像编辑画布" onPointerDown={pointerDown} onPointerMove={pointerMove} onPointerUp={pointerUp} onPointerCancel={pointerUp} style={{ width: '100%', maxWidth: W, aspectRatio: `${W} / ${H}`, border: '1px solid #6b7280', touchAction: 'none', display: 'block' }} />
      </div>
      <aside aria-label="图层和导出设置" style={{ width: 260 }}>
        <h3>图层（列表越靠后越在画面上层）</h3>
        <ol style={{ paddingLeft: 24, maxHeight: 180, overflow: 'auto' }}>{layers.map((layer) => <li key={layer.id}><button type="button" aria-label={`选择图层 ${layer.name}`} aria-pressed={selectedId === layer.id} onClick={() => setSelectedId(layer.id)} style={{ ...buttonStyle(selectedId === layer.id), maxWidth: 210, overflow: 'hidden', textOverflow: 'ellipsis' }}>{layer.name}</button></li>)}</ol>
        <div style={{ display: 'flex', gap: 4 }}><button type="button" onClick={() => reorder(1)} disabled={!selected}>上移</button><button type="button" onClick={() => reorder(-1)} disabled={!selected}>下移</button><button type="button" onClick={remove} disabled={!selected}>删除图层</button></div>
        <fieldset disabled={!selected} style={{ marginTop: 10 }}><legend>选中图层位置和缩放</legend>
          {(['x', 'y', 'width', 'height'] as const).map((key) => <label key={key} style={{ display: 'block' }}>{({ x: 'X', y: 'Y', width: '宽度', height: '高度' })[key]} <input aria-label={`图层${({ x: 'X坐标', y: 'Y坐标', width: '宽度', height: '高度' })[key]}`} type="number" min={key === 'width' || key === 'height' ? 1 : -8192} max={8192} value={selected?.[key] ?? 0} onChange={(e) => updateSelected({ [key]: clamp(Number(e.target.value) || 0, key === 'width' || key === 'height' ? 1 : -8192, 8192) })} style={{ width: 90 }} /></label>)}
        </fieldset>
        <fieldset style={{ marginTop: 10 }}><legend>裁剪区域</legend>{(['x', 'y', 'w', 'h'] as const).map((key) => <label key={key} style={{ display: 'block' }}>{key.toUpperCase()} <input aria-label={`裁剪${key}`} type="number" value={crop[key]} onChange={(e) => setCrop((old) => ({ ...old, [key]: Number(e.target.value) }))} style={{ width: 100 }} /></label>)}</fieldset>
        <button type="button" onClick={() => { annotationRef.current?.getContext('2d')?.clearRect(0, 0, W, H); redraw(); }}>清空标注</button>
        <button type="button" onClick={() => { maskRef.current?.getContext('2d')?.clearRect(0, 0, W, H); redraw(); }}>清空蒙版</button>
        <p style={{ fontSize: 12 }}>白色蒙版表示待处理区域；只导出蒙版，未接入AI局部重绘。</p>
        <div style={{ display: 'grid', gap: 6, marginTop: 10 }}><button type="button" disabled={busy} onClick={() => void exportImage('composite')}>导出合成 PNG</button><button type="button" disabled={busy} onClick={() => void exportImage('mask')}>导出黑白蒙版 PNG</button></div>
      </aside>
    </div>
  </section>;
}
