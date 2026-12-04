import { createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { Activity, ArrowDownToLine, ArrowUpFromLine, Check, Clipboard, GripHorizontal, Keyboard, LoaderCircle, Maximize, Minimize, MonitorSmartphone, SlidersHorizontal, Star, X } from "lucide-solid";
import { dlog, type Core } from "./core";
import { DesktopSession, type Ended, type Phase, type Screen, type Stats } from "./desktop";
import type { Open } from "./Devices";
import { Kbd, Popover, Segmented, Toggle } from "./ui";
import { markConnected, saveSnapshot } from "./thumbs";
import type { Limits } from "./entitlements";

const STEPS: { label: string; phases: Phase[] }[] = [
  { label: "加入房间", phases: ["joining"] },
  { label: "协商会话", phases: ["signaling", "negotiating"] },
  { label: "建立连接", phases: ["connecting"] },
  { label: "握手", phases: ["handshake"] },
];
/** Shortcut menu; codes name the target's physical keys (MetaLeft = Cmd / Win). */
const COMBOS = {
  mac: [
    { label: "切换应用", keys: ["⌘", "Tab"], codes: ["MetaLeft", "Tab"] },
    { label: "聚焦搜索", keys: ["⌘", "Space"], codes: ["MetaLeft", "Space"] },
    { label: "切换输入法", keys: ["⌃", "Space"], codes: ["ControlLeft", "Space"] },
    { label: "调度中心", keys: ["⌃", "↑"], codes: ["ControlLeft", "ArrowUp"] },
    { label: "截屏", keys: ["⌘", "⇧", "4"], codes: ["MetaLeft", "ShiftLeft", "Digit4"] },
    { label: "强制退出", keys: ["⌘", "⌥", "Esc"], codes: ["MetaLeft", "AltLeft", "Escape"] },
  ],
  win: [
    { label: "开始菜单", keys: ["Win"], codes: ["MetaLeft"] },
    { label: "切换窗口", keys: ["Alt", "Tab"], codes: ["AltLeft", "Tab"] },
    { label: "显示桌面", keys: ["Win", "D"], codes: ["MetaLeft", "KeyD"] },
    { label: "任务管理器", keys: ["Ctrl", "Shift", "Esc"], codes: ["ControlLeft", "ShiftLeft", "Escape"] },
    { label: "安全选项", keys: ["Ctrl", "Alt", "Del"], codes: ["ControlLeft", "AltLeft", "Delete"] },
  ],
};
// The host ties resolution to the preset (measured on an official Mac host).
const QUALITY = [{ value: 4, label: "原画" }, { value: 3, label: "超清" }, { value: 5, label: "自动" }, { value: 2, label: "高清" }];
const QUALITY_HINT: Record<number, string> = { 4: "原生分辨率", 3: "最高 1440p", 5: "最高 1080p", 2: "低码率" };
const FPS = [30, 60, 90, 144].map((v) => ({ value: v, label: String(v) }));

/** green / amber / red from round trip and packet loss. */
function health(s?: Stats) {
  if (!s || !s.rtt) return "idle";
  return s.rtt < 60 && s.lossPct < 1 ? "good" : s.rtt < 120 && s.lossPct < 5 ? "fair" : "poor";
}

export function Desktop(props: Open & { core: Core; onExit: () => void }) {
  let video!: HTMLVideoElement, stage!: HTMLDivElement, pointer!: HTMLImageElement;
  const mac = props.device.platform === 4;
  const debug = new URLSearchParams(location.search).has("debug");
  const [phase, setPhase] = createSignal<Phase>("joining");
  const [ended, setEnded] = createSignal<Ended | null>(null);
  const [countdown, setCountdown] = createSignal(0);
  const [stats, setStats] = createSignal<Stats>();
  const [showStats, setShowStats] = createSignal(localStorage.getItem("wr.stats") === "1");
  const [cursor, setCursor] = createSignal<{ url: string; width: number; height: number; hotX: number; hotY: number } | null>(null);
  const [ctrlAsCmd, setCtrlAsCmd] = createSignal(localStorage.getItem("wr.ctrlAsCmd") !== "0");
  const [viewOnly, setViewOnly] = createSignal(props.viewOnly);
  const [fps, setFps] = createSignal(60);
  const [quality, setQuality] = createSignal(4);
  const [limits, setLimits] = createSignal<Limits>({});
  const qualityOptions = () => QUALITY.map((o) => ({ ...o, disabled: limits().quality && o.value !== 5 ? "账号权益不含此画质" : undefined }));
  const fpsOptions = () => FPS.map((o) => ({ ...o, disabled: limits().fps && !limits().fps!.includes(o.value) ? "账号权益不含此帧率" : undefined }));
  const [focused, setFocused] = createSignal(false);
  const [full, setFull] = createSignal(false);
  // Connected but no decoded picture for a while (host display asleep, or a stuck stream).
  const [noPicture, setNoPicture] = createSignal(false);
  const [screens, setScreens] = createSignal<Screen[]>([]);
  const [screen, setScreen] = createSignal(0);
  let lastTracks = "", multiTried = false, restoredScreen = false;
  // ?lab=1: experiments (second video section, multi-screen track requests). Off by default.
  const lab = new URLSearchParams(location.search).has("lab");
  const [frozen, setFrozen] = createSignal<string | null>(null);
  const [elsewhere, setElsewhere] = createSignal<"busy" | "taken" | null>(null);
  let stall = 0, disposed = false, releaseLock: (() => void) | undefined;
  let readyAt = 0;
  // Toolbar: hides after 3 s without use, comes back near the top edge or with Ctrl+Alt+M.
  const [bar, setBar] = createSignal(true);
  const [pinned, setPinned] = createSignal(0);
  const [barX, setBarX] = createSignal(Number(localStorage.getItem("wr.barX") ?? 0));
  let hideTimer = 0, retryTimer = 0, snapTimer = 0;
  let session: DesktopSession | undefined;
  const active = () => phase() === "ready" && !viewOnly();

  function wake() {
    setBar(true);
    clearTimeout(hideTimer);
    hideTimer = window.setTimeout(() => { if (!pinned()) setBar(false); }, 3000);
  }
  const pin = (open: boolean) => { setPinned((n) => Math.max(0, n + (open ? 1 : -1))); wake(); };

  function connect() {
    if (debug) dlog("[connect]", { replacing: !!session });
    session?.end();
    setEnded(null); setStats(undefined); setCursor(null); setPhase("joining");
    session = new DesktopSession(props.core, props.device.id, mac, video, {
      phase: (p, detail) => {
        if (debug) dlog("[phase]", p, detail ?? "");
        setPhase(p);
        if (p === "ready") {
          readyAt = Date.now(); stall = 0; setFrozen(null);
          video.focus(); session?.controller.setCtrlAsCmd(ctrlAsCmd()); wake(); markConnected(props.device.id);
          // Card preview: a fresh picture now and then, and one more on disconnect.
          clearInterval(snapTimer);
          setTimeout(() => saveSnapshot(props.device.id, video), 3000);
          snapTimer = window.setInterval(() => saveSnapshot(props.device.id, video), 30_000);
        }
      },
      ended: (e) => {
        if (debug) dlog("[ended]", e);
        clearInterval(snapTimer);
        setEnded(e);
        if (e.byUser || elsewhere()) return;
        if (e.retry) startCountdown();
      },
      limits: (l, cur) => { setLimits(l); setFps(cur.fps); setQuality(cur.quality); },
      screens: (list, current) => {
        if (debug) dlog("[screens]", { current, list });
        setScreens(list); setScreen(current);
        // Reopen on the screen used last time on this device.
        const remembered = Number(localStorage.getItem(`wr.screen.${props.device.id}`));
        if (!restoredScreen && list.length > 1) {
          restoredScreen = true;
          if (remembered && remembered !== current && list.some((x) => x.id === remembered)) pickScreen(remembered);
        }
        // ?multi=1 experiment: the host lists a second screen on track ≥ 1; ask for it in two candidate
        // shapes (field 1 = track, then field 2 = screen id) and watch [tracks] for decoded frames.
        const other = list.find((x) => x.track > 0);
        if (lab && other && !multiTried) {
          multiTried = true;
          // Round 2: track 1 first (verified: the host then streams that screen on section 1), then
          // track 0 again, to see whether both sections stay live at once.
          dlog("[multi] request track", other.track);
          session?.requestTrack([1, other.track]);
          setTimeout(() => { dlog("[multi] request track 0 again"); session?.requestTrack([]); }, 3000);
        }
      },
      tracks: (t) => {
        const k = JSON.stringify(t.map((x) => [x.index, x.width, x.height, x.decoded > 0]));
        if (debug && k !== lastTracks) { lastTracks = k; dlog("[tracks]", t); }
      },
      stats: (st) => {
        setStats(st);
        setNoPicture(phase() === "ready" && Date.now() - readyAt > 5000 && (!st.width || stall >= 8));
        // Watchdog: hosts send frames even for a still screen, so 0 fps while connected is a stall.
        // After 3 s ask for the track again (starts with a keyframe); after 8 s show the hint.
        if (phase() === "ready" && Date.now() - readyAt > 3000) {
          stall = st.fps === 0 ? stall + 1 : 0;
          if (stall === 3) { if (debug) dlog("[watchdog] no frames for 3 s: requesting keyframe"); session?.requestKeyframe(); }
        }
        if (debug && Date.now() % 5000 < 1000) dlog("[stats]", { ...st, video: { w: video.videoWidth, h: video.videoHeight, ready: video.readyState, paused: video.paused, tracks: (video.srcObject as MediaStream | null)?.getTracks().map((t) => `${t.kind}:${t.readyState}${t.muted ? ":muted" : ""}`) } });
      },
      cursor: setCursor,
      lastFrame: setFrozen,
      clipboard: writeLocal,
      clipboardSupport: (on) => { setHostClip(on); if (lab && on && document.hasFocus()) pushLocal(); },
    }, { forceRelay: props.forceRelay, forceJoin: props.forceJoin, lab });
    if (debug) session.debugLog = dlog;
    session.start();
  }
  function startCountdown() {
    setCountdown(3);
    clearInterval(retryTimer);
    retryTimer = window.setInterval(() => {
      setCountdown((n) => { if (n <= 1) { clearInterval(retryTimer); connect(); return 0; } return n - 1; });
    }, 1000);
  }
  const cancelRetry = () => { clearInterval(retryTimer); setCountdown(0); };
  function disconnect() { cancelRetry(); if (phase() === "ready") saveSnapshot(props.device.id, video); session?.end(); props.onExit(); }

  // ---- input (logic tuned against the official Mac host, see git history) ----
  function picture() {
    const r = video.getBoundingClientRect(), vw = video.videoWidth, vh = video.videoHeight;
    if (!vw || !vh) return null;
    const s = Math.min(r.width / vw, r.height / vh), w = vw * s, h = vh * s;
    return { x: r.left + (r.width - w) / 2, y: r.top + (r.height - h) / 2, w, h };
  }
  const BUTTON_BIT: Record<number, number> = { 0: 1, 1: 4, 2: 2 };
  let pendingMove: string | undefined, frame = 0;
  const send = (json?: string) => session?.sendJson(json);
  // The host applies press/release before moves still queued on its side: a drag released at speed
  // ended short, and a click right after moving landed at the previous position. So a button event
  // that follows a fresh move waits a little (PRESS_DELAY / RELEASE_DELAY, tunable with ?press= /
  // ?release=); moves arriving meanwhile are held and sent after it, keeping the order.
  const q = new URLSearchParams(location.search);
  // Off by default: the official viewer sends buttons without waiting (trace 2026-11-26); the earlier
  // "short drag" symptoms came from our idle heartbeat. Kept as switches in case a host needs them.
  const PRESS_DELAY = Number(q.get("press") ?? 0), RELEASE_DELAY = Number(q.get("release") ?? 0);
  let lastMoveAt = 0, lastSentMove: string | undefined, buttonTimer: number | undefined, buttonJson: string | undefined, buttonsDown = 0;
  const t = () => Math.round(performance.now());
  function flushMove() {
    if (frame) { cancelAnimationFrame(frame); frame = 0; }
    if (buttonTimer !== undefined) return;
    if (pendingMove && pendingMove !== lastSentMove) { send(pendingMove); lastSentMove = pendingMove; lastMoveAt = performance.now(); }
    pendingMove = undefined;
  }
  /** Send a waiting button event now (nothing may overtake it). */
  function settleButton() {
    if (buttonTimer === undefined) return;
    clearTimeout(buttonTimer); buttonTimer = undefined;
    send(buttonJson);
    if (debug) dlog("[btn] sent (delayed)", t());
    buttonJson = undefined;
    flushMove();
  }
  function sendButton(json: string | undefined, delay: number) {
    settleButton();
    if (!json) return;
    if (delay <= 0) { send(json); return; }
    buttonJson = json;
    buttonTimer = window.setTimeout(settleButton, delay);
  }
  const motion = (e: PointerEvent) => { const p = picture(); return p ? session?.controller.motion((e.clientX - p.x) / p.w, (e.clientY - p.y) / p.h) : undefined; };
  function onPointerMove(e: PointerEvent) {
    if (e.clientY < stage.getBoundingClientRect().top + 48) wake();
    const c = cursor(), box = stage.getBoundingClientRect();
    if (c) pointer.style.transform = `translate(${e.clientX - box.left - c.hotX}px, ${e.clientY - box.top - c.hotY}px)`;
    if (!active()) return;
    pendingMove = motion(e);
    if (!frame) frame = requestAnimationFrame(() => { frame = 0; flushMove(); });
    // A second button pressed or released during a drag arrives as a move with e.button set.
    if (e.button >= 0 && BUTTON_BIT[e.button]) {
      const json = session?.controller.button(e.button, (e.buttons & BUTTON_BIT[e.button]) !== 0);
      if (debug && json) dlog("[btn] chord via move", { t: t(), button: e.button, buttons: e.buttons, json });
      flushMove(); send(json);
    }
  }
  function onPointerDown(e: PointerEvent) {
    video.focus();
    if (!active()) return;
    e.preventDefault();
    video.setPointerCapture(e.pointerId);
    settleButton();
    buttonsDown++;
    // Position first; if that is a fresh move, give the host time to apply it before the press.
    pendingMove = motion(e);
    const moved = pendingMove !== undefined && pendingMove !== lastSentMove;
    flushMove();
    const recent = performance.now() - lastMoveAt < 100;
    if (debug) dlog("[btn] down", { t: t(), button: e.button, delay: moved || recent ? PRESS_DELAY : 0 });
    sendButton(session?.controller.button(e.button, true), moved || recent ? PRESS_DELAY : 0);
  }
  function onPointerUp(e: PointerEvent) {
    if (video.hasPointerCapture(e.pointerId)) video.releasePointerCapture(e.pointerId);
    if (!active()) return;
    flushMove();
    const json = session?.controller.button(e.button, false);
    buttonsDown = Math.max(0, e.buttons ? buttonsDown - 1 : 0);
    if (buttonTimer !== undefined) settleButton(); // the press goes first
    if (debug) dlog("[btn] up", { t: t(), button: e.button, buttons: e.buttons, type: e.type, target: (e.target as HTMLElement)?.tagName, sent: !!json, sinceMove: Math.round(performance.now() - lastMoveAt) });
    sendButton(json, e.buttons !== 0 || performance.now() - lastMoveAt > 300 ? 0 : RELEASE_DELAY);
  }
  function onWheel(e: WheelEvent) {
    e.preventDefault();
    if (active()) send(session?.controller.wheel(e.deltaX, e.deltaY, e.deltaMode));
  }
  function onKey(e: KeyboardEvent, down: boolean) {
    if (down && e.ctrlKey && e.altKey && e.code === "KeyM") { e.preventDefault(); bar() ? setBar(false) : wake(); return; }
    // Ctrl+Alt+1…9: switch host screen.
    const digit = /^Digit([1-9])$/.exec(e.code);
    if (down && e.ctrlKey && e.altKey && digit && screens().length > 1) {
      e.preventDefault();
      const target = screens()[Number(digit[1]) - 1];
      if (target) pickScreen(target.id);
      return;
    }
    if (document.activeElement !== video || !active()) return;
    e.preventDefault();
    flushPendingWrite();
    const k = { code: e.code, down, repeat: e.repeat };
    // Paste: sync the local clipboard first, then let the keys through (in order) once the host has it.
    if (pasteQueue) { pasteQueue.push(k); return; }
    if (lab && down && !e.repeat && (e.ctrlKey || e.metaKey) && e.code === "KeyV" && clipOn() && hostClip()) {
      pasteQueue = [k];
      pushLocal().then((sent) => setTimeout(() => { const q = pasteQueue ?? []; pasteQueue = null; q.forEach(emitKey); }, sent ? 150 : 0));
      return;
    }
    emitKey(k);
  }
  let pasteQueue: { code: string; down: boolean; repeat: boolean }[] | null = null;
  function emitKey(k: { code: string; down: boolean; repeat: boolean }) {
    const json = k.down && k.repeat ? session?.controller.keyRepeat(k.code) : session?.controller.key(k.code, k.down);
    if (debug) dlog("[key]", k.down ? "down" : "up", k.code, json ?? "-");
    send(json);
  }

  // ---- clipboard ----
  const [clipOn, setClipOn] = createSignal(localStorage.getItem("wr.clipboard") !== "0");
  const [hostClip, setHostClip] = createSignal(false);
  const [clipLast, setClipLast] = createSignal<{ dir: "in" | "out"; preview: string; at: number } | null>(null);
  const [clipDenied, setClipDenied] = createSignal(false);
  const [toast, setToast] = createSignal("");
  let toastTimer = 0, pendingWrite: string | undefined;
  function say(text: string) { setToast(text); clearTimeout(toastTimer); toastTimer = window.setTimeout(() => setToast(""), 1800); }
  const preview = (t: string) => t.replace(/\s+/g, " ").slice(0, 24) + (t.length > 24 ? "…" : "");
  /** Host copied something: write it locally (needs page focus; otherwise on the next click/key). */
  function writeLocal(text: string) {
    if (!clipOn()) return;
    navigator.clipboard.writeText(text).then(() => {
      pendingWrite = undefined;
      setClipLast({ dir: "in", preview: preview(text), at: Date.now() });
      say("已复制到本机剪贴板");
    }).catch(() => { pendingWrite = text; });
  }
  function flushPendingWrite() { if (pendingWrite !== undefined) writeLocal(pendingWrite); }
  /** Offer the local clipboard to the host. Resolves true when new text was sent. */
  async function pushLocal(): Promise<boolean> {
    if (!clipOn() || !hostClip() || !session) return false;
    let text = "";
    try { text = await navigator.clipboard.readText(); setClipDenied(false); } catch { setClipDenied(true); return false; }
    if (!text || !session.clipboardOut(text)) return false;
    setClipLast({ dir: "out", preview: preview(text), at: Date.now() });
    say("已同步到远程剪贴板");
    return true;
  }
  const onWindowFocus = () => { if (lab && phase() === "ready") pushLocal(); };
  const keydown = (e: KeyboardEvent) => onKey(e, true), keyup = (e: KeyboardEvent) => onKey(e, false);
  const release = () => {
    buttonsDown = 0;
    const all = session?.controller.releaseAll() ?? [];
    if (debug && all.length) dlog("[btn] releaseAll (blur/hidden/view-only)", { t: t(), all });
    for (const j of all) send(j);
  };
  const hidden = () => { if (document.hidden) release(); };
  const pointerup = (e: PointerEvent) => onPointerUp(e);
  const fullChange = () => setFull(!!document.fullscreenElement);
  const beforeUnload = (e: BeforeUnloadEvent) => { if (phase() === "ready") e.preventDefault(); };
  // Closing or reloading the tab ends the session at once, so the next connection is not refused
  // or kicked by a leftover one.
  const pageHide = () => { session?.end(); };

  /** One desktop session per browser: the official cloud treats two tabs as one device and lets
   *  them kick each other. Web Locks; `steal` takes over from the other tab. */
  function acquire(steal: boolean): Promise<boolean> {
    const locks = (navigator as Navigator & { locks?: LockManager }).locks;
    if (!locks) return Promise.resolve(true);
    return new Promise((ok) => {
      locks.request("wr.desktop", steal ? { steal: true } : { ifAvailable: true }, (lock) => {
        if (!lock) { ok(false); return; }
        ok(true);
        return new Promise<void>((r) => { releaseLock = r; });
      }).catch(() => {
        // Another tab took over.
        if (disposed) return;
        setElsewhere("taken");
        session?.end(new Error("已在其他标签页接管"));
      });
    });
  }
  async function start(steal = false) {
    if (!(await acquire(steal))) { setElsewhere("busy"); return; }
    setElsewhere(null);
    connect();
  }

  onMount(() => {
    window.addEventListener("keydown", keydown, true);
    window.addEventListener("keyup", keyup, true);
    window.addEventListener("blur", release);
    window.addEventListener("pointerup", pointerup);
    window.addEventListener("beforeunload", beforeUnload);
    window.addEventListener("pagehide", pageHide);
    window.addEventListener("focus", onWindowFocus);
    video.addEventListener("pointerdown", flushPendingWrite);
    document.addEventListener("visibilitychange", hidden);
    document.addEventListener("fullscreenchange", fullChange);
    video.addEventListener("pointermove", onPointerMove);
    stage.addEventListener("pointermove", (e) => { if (e.target !== video) onPointerMove(e); });
    video.addEventListener("pointerdown", onPointerDown);
    if (debug) {
      video.addEventListener("lostpointercapture", () => dlog("[btn] lostpointercapture", t()));
      video.addEventListener("pointercancel", (e) => dlog("[btn] pointercancel", { t: t(), type: e.pointerType }));
    }
    stage.addEventListener("wheel", onWheel, { passive: false });
    // Read-only handle for the automated smoke test (?debug=1 only).
    if (debug) (window as unknown as { __wr: unknown }).__wr = {
      phase, stats, screens, screen, ended, elsewhere, noPicture, limits, quality, fps,
      selectScreen: (id: number) => pickScreen(id),
      capture: (fields: number[]) => session?.capture(fields),
      setQuality: (q: number) => { setQuality(q); session?.setQuality(q); },
      selectScreenAction: (id: number) => session?.selectScreen(id, "action"),
      video: () => ({ w: video.videoWidth, h: video.videoHeight }),
    };
    start();
    wake();
  });
  onCleanup(() => {
    window.removeEventListener("keydown", keydown, true);
    window.removeEventListener("keyup", keyup, true);
    window.removeEventListener("blur", release);
    window.removeEventListener("pointerup", pointerup);
    window.removeEventListener("beforeunload", beforeUnload);
    window.removeEventListener("pagehide", pageHide);
    window.removeEventListener("focus", onWindowFocus);
    clearTimeout(toastTimer);
    disposed = true;
    releaseLock?.();
    document.removeEventListener("visibilitychange", hidden);
    document.removeEventListener("fullscreenchange", fullChange);
    clearTimeout(hideTimer); clearInterval(retryTimer); clearInterval(snapTimer);
    session?.end();
  });

  function pickScreen(id: number) {
    if (debug) dlog("[screen] select", id);
    try { localStorage.setItem(`wr.screen.${props.device.id}`, String(id)); } catch { /* ignore */ }
    release();
    session?.selectScreen(id);
  }

  async function toggleFullscreen() {
    if (document.fullscreenElement) { await document.exitFullscreen().catch(() => {}); return; }
    await stage.requestFullscreen().catch(() => {});
    // Keyboard Lock (Chromium, fullscreen only) lets Esc, Cmd/Win and Alt+Tab reach the remote.
    await (navigator as Navigator & { keyboard?: { lock?: () => Promise<void> } }).keyboard?.lock?.().catch(() => {});
    video.focus();
  }

  // Drag the toolbar along the top edge.
  function dragBar(e: PointerEvent) {
    const start = e.clientX - barX(), target = e.currentTarget as HTMLElement;
    target.setPointerCapture(e.pointerId);
    const move = (m: PointerEvent) => { const half = stage.clientWidth / 2 - 160; setBarX(Math.max(-half, Math.min(half, m.clientX - start))); };
    const up = () => { target.removeEventListener("pointermove", move); localStorage.setItem("wr.barX", String(barX())); };
    target.addEventListener("pointermove", move);
    target.addEventListener("pointerup", up, { once: true });
  }

  const stepIndex = () => STEPS.findIndex((s) => s.phases.includes(phase()));

  return (
    <div class="session" ref={stage} onPointerLeave={() => { pointer.style.transform = ""; }}>
      <video ref={video} autoplay playsinline tabindex="0" classList={{ remote: !!cursor() && !viewOnly() }}
        onFocus={() => setFocused(true)} onBlur={() => setFocused(false)} onContextMenu={(e) => e.preventDefault()} />
      <img ref={pointer} class="pointer" alt="" src={cursor()?.url ?? ""}
        style={{ display: cursor() && !viewOnly() ? "block" : "none", width: `${cursor()?.width ?? 0}px`, height: `${cursor()?.height ?? 0}px` }} />

      {/* toolbar */}
      <div class="toolbar" classList={{ hidden: !bar() }} style={{ transform: `translateX(calc(-50% + ${barX()}px))` }} onPointerEnter={wake}>
        <span class="grip" onPointerDown={dragBar} title="拖动"><GripHorizontal size={14} /></span>
        <span class={`health ${health(stats())}`} title={stats() ? `RTT ${stats()!.rtt} ms · 丢包 ${stats()!.lossPct}%` : ""} />
        <span class="tb-name" title={props.device.name}>{props.device.name}</span>
        <span class="mono tb-rtt">{stats()?.rtt ? `${stats()!.rtt}ms` : "--"}</span>
        <Show when={viewOnly()}><span class="tag mono">view-only</span></Show>
        <span class="sep" />
        <button class="icon" title={full() ? "退出全屏" : "全屏（锁定键盘）"} onClick={toggleFullscreen}>{full() ? <Minimize size={16} /> : <Maximize size={16} />}</button>
        <Show when={screens().length > 1}>
          <Popover title="显示器" trigger={<MonitorSmartphone size={16} />} onOpen={pin}>
            <div class="menu">
              <div class="menu-label">screens</div>
              <For each={screens()}>{(sc, i) => (
                <button class="item" classList={{ current: sc.id === screen() }} onClick={() => pickScreen(sc.id)}>
                  <span class="check-slot">{sc.id === screen() ? <Check size={14} /> : null}</span>
                  <span class="grow screen-name" title={sc.name}>{sc.name || `屏幕 ${i() + 1}`}{sc.primary ? <Star size={11} class="primary-star" /> : null}</span>
                  <span class="mono muted">{sc.width}×{sc.height}</span>
                  <Show when={i() < 9}><Kbd keys={["Ctrl", "Alt", String(i() + 1)]} /></Show>
                </button>
              )}</For>
            </div>
          </Popover>
        </Show>
        <Show when={lab}><Popover title="剪贴板（实验）" trigger={<Clipboard size={16} />} onOpen={pin}>
          <div class="menu clip-menu">
            <Toggle checked={clipOn()} onChange={(v) => { setClipOn(v); localStorage.setItem("wr.clipboard", v ? "1" : "0"); if (v) pushLocal(); }}>同步剪贴板（文本）</Toggle>
            <Show when={!hostClip() && phase() === "ready"}><p class="hint">被控端没有声明支持剪贴板同步</p></Show>
            <Show when={clipDenied()}><p class="hint">浏览器不允许读取剪贴板：点地址栏左侧的图标，把"剪贴板"设为允许</p></Show>
            <Show when={clipLast()}>{(l) => (
              <div class="clip-last mono">{l().dir === "in" ? <ArrowDownToLine size={13} /> : <ArrowUpFromLine size={13} />}
                <span class="grow">{l().preview}</span><span class="muted">{l().dir === "in" ? "来自远程" : "发往远程"}</span></div>
            )}</Show>
            <button class="item" disabled={!clipOn() || !hostClip()} onClick={async () => { if (!(await pushLocal())) say("剪贴板没有新内容"); video.focus(); }}>
              <ArrowUpFromLine size={15} />立即同步本机剪贴板
            </button>
            <p class="hint">本机复制后切回这里，或者直接按 {mac ? "Cmd/Ctrl" : "Ctrl"}+V，都会先同步再粘贴。</p>
          </div>
        </Popover></Show>
        <Popover title="键盘" trigger={<Keyboard size={16} />} onOpen={pin}>
          <div class="menu">
            <Show when={mac}>
              <Toggle checked={ctrlAsCmd()} onChange={(v) => { setCtrlAsCmd(v); localStorage.setItem("wr.ctrlAsCmd", v ? "1" : "0"); session?.controller.setCtrlAsCmd(v); }}>
                Ctrl 当 Cmd 用
              </Toggle>
              <hr />
            </Show>
            <Show when={lab}>
              <div class="menu-label">experiment</div>
              <button class="item" disabled={!active()} onClick={() => { session?.textInput("text_input 测试 ✓"); dlog("[text_input] sent test"); video.focus(); }}>
                <span class="grow">发送测试文字（text_input）</span>
              </button>
              <hr />
            </Show>
            <div class="menu-label">发送组合键</div>
            <For each={mac ? COMBOS.mac : COMBOS.win}>{(c) => (
              <button class="item" disabled={!active()} onClick={() => { session?.combo(c.codes, ctrlAsCmd()); video.focus(); }}>
                <span class="grow">{c.label}</span><Kbd keys={c.keys} />
              </button>
            )}</For>
          </div>
        </Popover>
        <Popover title="画面" trigger={<SlidersHorizontal size={16} />} onOpen={pin}>
          <div class="menu">
            <div class="menu-label">画质</div>
            <Segmented value={quality()} options={qualityOptions()} onChange={(q) => { setQuality(q); session?.setQuality(q); }} />
            <p class="hint mono">{QUALITY_HINT[quality()]} · 分辨率越低，延迟越低</p>
            <div class="menu-label">帧率</div>
            <Segmented value={fps()} options={fpsOptions()} onChange={(f) => { setFps(f); session?.setFps(f); }} />
            <Show when={limits().fps || limits().quality}>
              <p class="hint mono">账号权益：{[limits().quality && "画质仅自动", limits().fps && `帧率最高 ${Math.max(...limits().fps!)}`].filter(Boolean).join("，")}</p>
            </Show>
            <hr />
            <Toggle checked={viewOnly()} onChange={(v) => { if (v) release(); setViewOnly(v); }}>仅查看（不发送键鼠）</Toggle>
            <button class="item" onClick={() => session?.setResolution("native", 0, 0)} title="被控端切到了别的屏幕或分辨率时使用">恢复原始分辨率</button>
          </div>
        </Popover>
        <button class="icon" classList={{ on: showStats() }} title="连接统计" onClick={() => { const v = !showStats(); setShowStats(v); localStorage.setItem("wr.stats", v ? "1" : "0"); }}><Activity size={16} /></button>
        <button class="icon danger" title="断开" onClick={disconnect}><X size={16} /></button>
      </div>
      <Show when={!bar() && phase() === "ready"}><div class="handle" onPointerEnter={wake} onClick={wake} /></Show>

      <Show when={toast()}><div class="toast">{toast()}</div></Show>

      {/* stats */}
      <Show when={showStats() && stats()}>{(s) => (
        <div class="stats mono">
          <div><b>{s().width}×{s().height}</b> {s().fps}fps {s().mbps}Mbps</div>
          <div>rtt {s().rtt}ms · jitter {s().jitterMs}ms · decode {s().decodeMs}ms</div>
          <div>loss {s().lossPct}%{s().lost > 0 ? ` (${s().lost})` : ""} · {s().path}</div>
        </div>
      )}</Show>

      {/* no picture */}
      <Show when={noPicture()}>
        <div class="nopic">
          <p>{stats()?.width ? "画面停止了" : "还没有收到画面"}</p>
          <p class="muted">被控端可能熄屏或锁屏了，动一下鼠标或按任意键唤醒</p>
          <button onClick={connect}>重新连接</button>
        </div>
      </Show>

      {/* focus hint */}
      <Show when={phase() === "ready" && !focused() && !viewOnly()}>
        <div class="hint-pill" onClick={() => video.focus()}>点击画面开始操作 · <Kbd keys={["Ctrl", "Alt", "M"]} /> 呼出工具栏</div>
      </Show>

      {/* last picture behind reconnect / error dialogs */}
      <Show when={frozen() && phase() !== "ready"}><img class="frozen" src={frozen()!} alt="" /></Show>

      {/* another tab owns the session */}
      <Show when={elsewhere()}>
        <div class="overlay">
          <div class="dialog">
            <div class="dialog-title">{elsewhere() === "taken" ? "已在其他标签页接管" : "另一个标签页正在连接"}</div>
            <p class="muted">同一个浏览器同时只能有一个远程会话，否则两边会互相挤掉。</p>
            <div class="row"><button class="primary" onClick={() => start(true)}>在这里接管</button><button onClick={disconnect}>返回</button></div>
          </div>
        </div>
      </Show>

      {/* connecting */}
      <Show when={phase() !== "ready" && phase() !== "ended" && !elsewhere()}>
        <div class="overlay">
          <div class="dialog">
            <div class="dialog-title">{props.device.name}</div>
            <ol class="progress">
              <For each={STEPS}>{(s, i) => (
                <li classList={{ done: stepIndex() > i(), now: stepIndex() === i() }}>
                  <span class="mark">{stepIndex() > i() ? <Check size={14} /> : stepIndex() === i() ? <LoaderCircle size={14} class="spin" /> : null}</span>{s.label}
                </li>
              )}</For>
            </ol>
            <button onClick={disconnect}>取消</button>
          </div>
        </div>
      </Show>

      {/* ended */}
      <Show when={ended() && !ended()!.byUser && !elsewhere()}>
        <div class="overlay">
          <div class="dialog">
            <div class="dialog-title">{ended()!.retry ? "连接断开了" : "连接失败"}</div>
            <p class="error mono">{ended()!.message}</p>
            <Show when={countdown() > 0} fallback={<div class="row"><button class="primary" onClick={connect}>重试</button><button onClick={disconnect}>返回</button></div>}>
              <p class="muted mono">{countdown()}s 后自动重连</p>
              <div class="row"><button class="primary" onClick={() => { cancelRetry(); connect(); }}>立即重连</button><button onClick={cancelRetry}>取消</button></div>
            </Show>
          </div>
        </div>
      </Show>
    </div>
  );
}
