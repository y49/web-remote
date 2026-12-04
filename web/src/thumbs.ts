// Last picture of each device, kept in this browser only (localStorage) for the device cards.
const key = (id: string) => `wr.thumb.${id}`;
const lastKey = (id: string) => `wr.last.${id}`;

export function saveSnapshot(id: string, video: HTMLVideoElement) {
  if (!video.videoWidth || !video.videoHeight) return;
  const w = 640, h = Math.round((video.videoHeight / video.videoWidth) * w);
  const canvas = document.createElement("canvas");
  canvas.width = w; canvas.height = h;
  try {
    canvas.getContext("2d")!.drawImage(video, 0, 0, w, h);
    localStorage.setItem(key(id), canvas.toDataURL("image/jpeg", 0.72));
  } catch { /* storage full or unavailable: keep the old one */ }
  markConnected(id);
}
export function markConnected(id: string) { try { localStorage.setItem(lastKey(id), String(Date.now())); } catch { /* ignore */ } }
export function snapshot(id: string): string | null { try { return localStorage.getItem(key(id)); } catch { return null; } }
export function lastConnected(id: string): number | null { try { const v = Number(localStorage.getItem(lastKey(id))); return v || null; } catch { return null; } }

export function ago(t: number): string {
  const s = Math.max(0, (Date.now() - t) / 1000);
  if (s < 60) return "刚刚";
  if (s < 3600) return `${Math.floor(s / 60)} 分钟前`;
  if (s < 86400) return `${Math.floor(s / 3600)} 小时前`;
  return `${Math.floor(s / 86400)} 天前`;
}
