// One remote desktop session: room join → signaling through the relay → browser WebRTC →
// CONTROL handshake → input. Protocol work happens in the WASM core; this file is IO and DOM.
import { ClipboardSync, Controller, SignalSession, signalUrl } from "./core-pkg/remote_core.js";
import { type Core, type Room, describeError, relaySocketUrl } from "./core";
import { type Limits, readLimits } from "./entitlements";

export type Phase = "joining" | "signaling" | "negotiating" | "connecting" | "handshake" | "ready" | "ended";
export type Stats = { width: number; height: number; fps: number; rtt: number; path: string; lost: number; lossPct: number; mbps: number; jitterMs: number; decodeMs: number };
/** Why a session ended; `retry` = it was working and dropped without the user asking. */
export type Ended = { message?: string; byUser: boolean; retry: boolean };
type Out =
  | { out: "send_text"; text: string } | { out: "send_binary"; data: number[] } | { out: "connected" }
  | { out: "ack"; id: number; value: unknown } | { out: "event"; value: unknown } | { out: "closed"; reason: string };
type Incoming =
  | { kind: "echo_request"; reply: number[] } | { kind: "ready"; clipboard: boolean }
  | { kind: "cursor"; png: number[]; width: number; height: number; hot_x: number; hot_y: number }
  | { kind: "chroma"; chroma: number } | { kind: "screens"; screens: Screen[]; current: number } | { kind: "other" };
export type Screen = { id: number; name: string; width: number; height: number; logical_width: number; logical_height: number; left: number; top: number; primary: boolean; track: number };

export type Events = {
  phase: (p: Phase, detail?: string) => void;
  ended: (e: Ended) => void;
  lastFrame?: (dataUrl: string) => void;
  /** Text copied on the host (write it to the local clipboard). */
  clipboard?: (text: string) => void;
  /** Whether the host declared clipboard support in its echo. */
  clipboardSupport?: (on: boolean) => void;
  stats: (s: Stats) => void;
  cursor: (c: { url: string; width: number; height: number; hotX: number; hotY: number } | null) => void;
  screens: (list: Screen[], current: number) => void;
  /** What the account's entitlements allow (fps and quality already lowered to fit). */
  limits?: (l: Limits, settings: { fps: number; quality: number }) => void;
  /** Per video track: frames decoded so far (multi-screen experiment). */
  tracks?: (t: { index: number; width: number; height: number; decoded: number }[]) => void;
};

const enc = new TextEncoder();

export class DesktopSession {
  private ws?: WebSocket;
  private pc?: RTCPeerConnection;
  private control?: RTCDataChannel;
  private signal?: SignalSession;
  private timers: number[] = [];
  private ended = false;
  private cursorUrl?: string;
  private wasReady = false;
  private videos: RTCRtpTransceiver[] = [];
  /** Remote video tracks by section index; section 0 is shown in the main video. */
  readonly extraTracks = new Map<number, MediaStreamTrack>();
  private videoTracks = new Map<number, MediaStreamTrack>();
  private shown = 0;
  private decodedBefore = new Map<number, number>();
  /** Main view follows the live track: a multi-screen host may move the stream to another section. */
  private followLiveTrack(tracks: { index: number; decoded: number }[]) {
    const live = tracks.filter((t) => t.decoded > (this.decodedBefore.get(t.index) ?? 0)).map((t) => t.index);
    for (const t of tracks) this.decodedBefore.set(t.index, t.decoded);
    if (live.length === 0 || live.includes(this.shown)) return;
    const next = live[0], track = this.videoTracks.get(next);
    const stream = this.video.srcObject as MediaStream | null;
    if (!track || !stream) return;
    for (const t of stream.getVideoTracks()) stream.removeTrack(t);
    stream.addTrack(track);
    this.video.srcObject = stream;
    this.video.play().catch(() => {});
    this.shown = next;
    this.debugLog?.("[view] main video now shows section", next);
  }
  private screenSwitch?: { id: number; timer: number };
  /** Host screen being shown, once the host has listed its screens. */
  private currentScreen?: number;
  /** Debug / smoke test: send a CaptureSettingRequest from flat pairs. */
  capture(fields: number[]) { this.sendCapture(fields); }
  readonly controller: Controller;
  private clip: ClipboardSync;
  private textChannel?: RTCDataChannel;
  private hostText?: RTCDataChannel;
  hostClipboard = false;
  /** Set by the page in ?debug=1 mode: event names and key names only. */
  debugLog?: (...parts: unknown[]) => void;

  constructor(private core: Core, private device: string, readonly mac: boolean, private video: HTMLVideoElement,
    private events: Events, private opts: { forceRelay: boolean; forceJoin: boolean; lab?: boolean }) {
    this.controller = new Controller(mac);
    this.clip = new ClipboardSync(mac, crypto.getRandomValues(new Uint32Array(1))[0]);
  }

  async start() {
    try {
      this.events.phase("joining");
      // Entitlements first: the host gates features (clipboard included) on them.
      const [entitlements, room] = await Promise.all([this.core.entitlements(), this.core.join(this.device, this.opts.forceJoin)]);
      if (this.ended) return;
      this.debugLog?.("[entitlements]", entitlements ? `${entitlements.length} bytes` : "unavailable");
      // The host holds the account to its frame rates (free tier: 30 from 2026-12-01), so settle on the
      // highest allowed one; nothing is sent here, the next capture request carries it.
      const limits = readLimits(entitlements);
      if (limits.fps && !limits.fps.includes(this.settings.fps)) this.settings.fps = Math.max(...limits.fps);
      // A quality list (free tier: "general") is not mapped to presets yet, so a limited account gets
      // 自动 only; the host still honoured 原画 (2026-12-04), but we do not ask for what the plan excludes.
      if (limits.quality) { this.settings.quality = 5; this.limitedQuality = true; }
      this.debugLog?.("[limits]", JSON.stringify(limits));
      this.events.limits?.(limits, { ...this.settings });
      await this.openSignaling(room, entitlements);
    } catch (e) {
      this.end(e);
    }
  }

  private openSignaling(room: Room, entitlements: string | null) {
    this.events.phase("signaling");
    this.signal = new SignalSession(crypto.randomUUID(), this.core.deviceId, entitlements ?? undefined, Date.now());
    const ws = (this.ws = new WebSocket(relaySocketUrl()));
    ws.binaryType = "arraybuffer";
    // The relay forwards to the first signaling server; the token rides in the first frame.
    ws.onopen = () => ws.send(JSON.stringify({ url: signalUrl(room.signaling[0]), token: room.token }));
    ws.onmessage = (e) => {
      const out: Out[] = typeof e.data === "string" ? this.signal!.onText(e.data) : this.signal!.onBinary(new Uint8Array(e.data));
      for (const o of out) this.onSignal(o);
    };
    ws.onclose = (e) => { if (!this.ended) this.end(new Error(e.reason ? `信令断开：${e.reason}` : "信令连接断开")); };
  }

  private onSignal(o: Out) {
    const ws = this.ws!;
    switch (o.out) {
      case "send_text": ws.send(o.text); break;
      case "send_binary": ws.send(new Uint8Array(o.data)); break;
      case "connected": for (const c of this.signal!.control() as Out[]) this.onSignal(c); this.events.phase("negotiating"); break;
      case "ack": {
        try {
          const accepted = this.signal!.accept(o.id, o.value);
          if (accepted) this.startPeer(accepted).catch((e) => this.end(e));
        } catch (e) { this.end(e); }
        break;
      }
      case "event": {
        const r = this.signal!.remote(o.value) as { type: string; sdp?: string; candidate?: RTCIceCandidateInit; reason?: string };
        const ev = o.value as [string, Record<string, unknown>?];
        if (this.debugLog && ev?.[0] !== "soac") this.debugLog("[signal]", ev?.[0], { keys: Object.keys(ev?.[1] ?? {}), ours: r.type });
        if (r.type === "answer") this.pc?.setRemoteDescription({ type: "answer", sdp: r.sdp! }).catch((e) => this.end(e));
        else if (r.type === "candidate" && r.candidate?.candidate) this.pc?.addIceCandidate(r.candidate).catch(() => {});
        else if (r.type === "released") this.end(new Error("被控端结束了会话"));
        break;
      }
      case "closed": this.end(new Error(`信令错误：${o.reason}`)); break;
    }
  }

  private async startPeer(accepted: { ice_servers: RTCIceServer[]; force_relay: boolean }) {
    const hasTurn = accepted.ice_servers.some((s) => [s.urls].flat().some((u) => /^turns?:/.test(u)));
    // Relay by default: measured 18–24 ms through TURN vs. 350 ms+ direct to a Mac host behind NAT.
    const relay = accepted.force_relay || (this.opts.forceRelay && hasTurn);
    const pc = (this.pc = new RTCPeerConnection({ iceServers: accepted.ice_servers, iceTransportPolicy: relay ? "relay" : "all" }));
    // The official Mac viewer offers five recvonly video sections; a host with several screens may
    // stream each on its own track (ScreenSources video_track_index). We offer two.
    // Lab only (?lab=1): a second section for the multi-screen experiment. Default stays on one,
    // the verified setup.
    this.videos = Array.from({ length: this.opts.lab ? 2 : 1 }, () => pc.addTransceiver("video", { direction: "recvonly" }));
    pc.addTransceiver("audio", { direction: "recvonly" });
    try {
      const codecs = RTCRtpReceiver.getCapabilities("video")?.codecs.filter((c) => /video\/(h264|rtx)/i.test(c.mimeType));
      if (codecs?.length) for (const v of this.videos) v.setCodecPreferences(codecs);
    } catch { /* older browsers: keep defaults */ }
    const channels = Controller.channelLabels().map((label) => {
      const c = pc.createDataChannel(label, { ordered: true });
      c.binaryType = "arraybuffer";
      return c;
    });
    const control = (this.control = channels[0]);
    this.textChannel = channels[1];
    // Hosts answer clipboard traffic on TEXT (and some of it arrives on CONTROL).
    channels[1].onmessage = (e) => this.clipboardIn(new Uint8Array(e.data), "TEXT");
    // As the official viewer does once connected (see control.rs viewer_settings).
    channels[1].onopen = () => {
      // Lab only: clipboard is parked (the official Mac host speaks remote_clipboard_v4, not the v5
      // implemented here; see docs/protocol.md), and so are the opening messages tried for it.
      if (!this.opts.lab || new URLSearchParams(location.search).get("vsettings") === "0") return;
      for (const m of Controller.viewerSettings() as number[][]) this.sendText(new Uint8Array(m));
      // ?opening=0 turns these off (bisecting which one the host needs).
      if (new URLSearchParams(location.search).get("opening") === "0") return;
      for (const [ch, m] of Controller.officialOpening() as [number, number[]][]) {
        const bytes = new Uint8Array(m);
        if (ch === 0) { this.clipTrace("out", "CONTROL", bytes); if (this.control?.readyState === "open") this.control.send(bytes); }
        else this.sendText(bytes);
      }
    };
    control.onopen = () => {
      this.events.phase("handshake");
      control.send(new Uint8Array(Controller.echoRequest()));
      control.send(new Uint8Array(Controller.videoTrackRequest()));
      // Heartbeat only while a key is held, every 20 ms, as the official viewer does (see input.rs).
      this.timers.push(window.setInterval(() => { if (this.controller.keysHeld()) this.sendJson(Controller.heartbeat()); }, 20));
    };
    control.onmessage = (e) => this.onControl(new Uint8Array(e.data));
    control.onclose = () => { if (!this.ended) this.end(new Error("控制通道关闭")); };
    // Hosts may open channels of their own (uuremote-viewer logs them). Listen on them too, and
    // prefer a host-opened TEXT channel for clipboard traffic.
    pc.ondatachannel = (e) => {
      const ch = e.channel;
      ch.binaryType = "arraybuffer";
      this.debugLog?.("[datachannel] host opened", ch.label);
      if (/TEXT/i.test(ch.label)) this.hostText = ch;
      ch.onmessage = (ev) => this.clipboardIn(new Uint8Array(ev.data), `host:${ch.label}`);
    };
    pc.ontrack = (e) => {
      // Ask for the smallest jitter buffer (Chromium jitterBufferTarget; ignored elsewhere).
      try { (e.receiver as RTCRtpReceiver & { jitterBufferTarget?: number }).jitterBufferTarget = 0; } catch { /* unsupported */ }
      const index = this.videos.indexOf(e.transceiver);
      if (e.track.kind === "video") this.videoTracks.set(index, e.track);
      if (e.track.kind === "video" && index > 0) { this.extraTracks.set(index, e.track); return; }
      const stream = (this.video.srcObject as MediaStream | null) ?? new MediaStream();
      stream.addTrack(e.track);
      this.video.srcObject = stream;
      this.video.play().catch(() => {});
    };
    pc.onicecandidate = (e) => { if (e.candidate && this.ws?.readyState === WebSocket.OPEN) this.ws.send(this.signal!.candidate(e.candidate.toJSON())); };
    pc.onconnectionstatechange = () => { if (pc.connectionState === "failed") this.end(new Error("WebRTC 连接失败")); };
    const offer = await pc.createOffer();
    await pc.setLocalDescription(offer);
    this.ws!.send(this.signal!.offer(pc.localDescription!.sdp));
    this.events.phase("connecting", relay ? "中继" : "直连优先");
    this.timers.push(window.setInterval(() => this.pollStats(), 1000));
  }

  private onControl(data: Uint8Array) {
    this.clipboardIn(data, "CONTROL");
    const m = Controller.incoming(data) as Incoming;
    if (m.kind === "echo_request") this.control?.send(new Uint8Array(m.reply));
    else if (m.kind === "ready" && !this.wasReady) {
      this.wasReady = true;
      this.hostClipboard = m.clipboard;
      this.events.clipboardSupport?.(m.clipboard);
      // The connect options ask for 原画; settle on the allowed preset as soon as the channel is up.
      if (this.limitedQuality) this.sendCapture([]);
      this.events.phase("ready");
    }
    else if (m.kind === "screens") {
      this.debugLog?.("[raw screens]", Controller.dump(data));
      if (this.screenSwitch && m.current === this.screenSwitch.id) {
        clearTimeout(this.screenSwitch.timer); this.screenSwitch = undefined;
        this.currentScreen = m.current;
      }
      this.currentScreen = m.current;
      this.events.screens(m.screens, m.current);
    }
    else if (m.kind === "cursor") {
      if (this.cursorUrl) URL.revokeObjectURL(this.cursorUrl);
      this.cursorUrl = undefined;
      if (!m.png.length) { this.events.cursor(null); return; }
      this.cursorUrl = URL.createObjectURL(new Blob([new Uint8Array(m.png)], { type: "image/png" }));
      this.events.cursor({ url: this.cursorUrl, width: m.width, height: m.height, hotX: m.hot_x, hotY: m.hot_y });
    }
  }

  /** Press `codes` in order, release in reverse. Codes name the target's keys (MetaLeft = Cmd/Win), so the
   *  Ctrl↔Cmd swap is off while sending. */
  combo(codes: string[], ctrlAsCmd: boolean) {
    this.controller.setCtrlAsCmd(false);
    for (const c of codes) this.sendJson(this.controller.key(c, true));
    for (const c of [...codes].reverse()) this.sendJson(this.controller.key(c, false));
    this.controller.setCtrlAsCmd(ctrlAsCmd);
  }

  /** Debug: structure of clipboard-looking messages (field numbers; long byte strings shown as lengths). */
  private clipTrace(dir: string, channel: string, data: Uint8Array) {
    if (!this.debugLog) return;
    const d = Controller.dump(data);
    // Messages 17 / 21 / 22 that are not capture-setting or video RPCs.
    // Everything on TEXT; on CONTROL only messages 17/21/22 that are not capture-setting or video RPCs.
    const msg = /^1:\d+ (?:2:\d+ )?(\d+):/.exec(d)?.[1];
    const control = channel === "CONTROL" && ["17", "21", "22"].includes(msg ?? "") && !/ 21:\{1:\{1:\d+\} (2|15):/.test(d);
    if (channel === "TEXT" || channel.startsWith("host:") || control) this.debugLog("[clip-trace]", dir, channel, d.slice(0, 400));
  }
  private clipboardIn(data: Uint8Array, channel = "?") {
    this.clipTrace("in", channel, data);
    if (!this.opts.lab) return;
    let r: { replies: number[][]; text?: string | null };
    try { r = this.clip.receive(data); } catch (e) { this.debugLog?.("[clipboard] dropped", String(e)); return; }
    for (const m of r.replies) {
      const bytes = new Uint8Array(m);
      if (channel === "CONTROL" && this.control?.readyState === "open") { this.clipTrace("out", "CONTROL", bytes); this.control.send(bytes); }
      else this.sendText(bytes);
    }
    if (r.text) { this.debugLog?.("[clipboard] from host, chars", r.text.length); this.events.clipboard?.(r.text); }
  }
  private sendText(m: Uint8Array) {
    const ch = this.hostText?.readyState === "open" ? this.hostText : this.textChannel?.readyState === "open" ? this.textChannel : this.control;
    this.clipTrace("out", ch === this.hostText ? "host:TEXT" : ch === this.textChannel ? "TEXT" : "CONTROL", m);
    if (ch?.readyState === "open") ch.send(m as Uint8Array<ArrayBuffer>);
  }
  /** Offer local clipboard text to the host. True when something was sent (text changed). */
  clipboardOut(text: string): boolean {
    if (!this.opts.lab || !this.hostClipboard) return false;
    let out: number[][];
    try { out = this.clip.local(text); } catch (e) { this.debugLog?.("[clipboard] local rejected", String(e)); return false; }
    // Which channel the official Mac host listens on is being established: offer on both for now
    // (?clipch=text|control narrows it); replies go back on the channel the request came from.
    const ch = new URLSearchParams(location.search).get("clipch") ?? "text";
    for (const m of out) {
      const bytes = new Uint8Array(m);
      if (ch !== "control") this.sendText(bytes);
      if (ch !== "text" && this.control?.readyState === "open") { this.clipTrace("out", "CONTROL", bytes); this.control.send(bytes); }
    }
    if (out.length) this.debugLog?.("[clipboard] to host, chars", text.length, "via", ch);
    return out.length > 0;
  }
  /** Committed text (IME) as `text_input`. */
  textInput(text: string) { this.sendJson(Controller.textInput(text)); }

  /** Input JSON goes out as UTF-8 bytes (binary message), like the native viewer. */
  sendJson(json: string | undefined) {
    if (json && this.control?.readyState === "open") this.control.send(enc.encode(json));
  }

  private captureSeq = 3_000_000;
  /** Ask the host to (re)send the desktop track, which starts with a keyframe (RPC 15, as on open). */
  requestKeyframe() {
    if (this.control?.readyState === "open") this.control.send(new Uint8Array(Controller.videoTrackRequest()));
  }

  /** Experiment: ask for another video track (RPC 15 with fields). */
  requestTrack(fields: number[]) {
    if (this.control?.readyState !== "open") return;
    this.control.send(new Uint8Array(Controller.videoTrackRequestWith(++this.captureSeq, new Uint32Array(fields) as unknown as number[])));
  }
  /** Show another host screen. Capture-setting form first; if the host has not reported the new
   *  current screen within 1.5 s, the SimpleAction form (both are accepted by hosts). */
  selectScreen(id: number, via: "capture" | "action" = "capture") {
    if (this.control?.readyState !== "open") return;
    if (this.screenSwitch) clearTimeout(this.screenSwitch.timer);
    if (via === "action") { this.control.send(new Uint8Array(Controller.selectScreenAction(++this.captureSeq, id))); return; }
    this.sendCapture([4, id]);
    const timer = window.setTimeout(() => {
      if (this.control?.readyState === "open") this.control.send(new Uint8Array(Controller.selectScreenAction(++this.captureSeq, id)));
      this.screenSwitch = undefined;
    }, 1500);
    this.screenSwitch = { id, timer };
  }
  /** "native": follow the remote screen. "fit" asks for the stage size, but the official Mac host
   *  answers by creating a virtual display of that size and showing it (open windows stay on the
   *  real screen; observed 2026-11-23, reconnecting restores),
   *  so the page does not offer it; kept for a later, safer encode-size request. */
  setResolution(mode: "fit" | "native", width: number, height: number) {
    if (this.control?.readyState !== "open") return;
    const w = Math.round(width) & ~1, h = Math.round(height) & ~1;
    // Field numbers as uuremote-viewer sends them: 10 resolution_type 3 = follow remote; 5/6 + 16/17 = size.
    this.sendCapture(mode === "native" ? [10, 3] : [5, w, 6, h, 16, w, 17, h]);
  }
  /** Settings the host applies as a whole: a request without the quality field falls back to "auto",
   *  which caps the stream at 1080p (smoke test 2026-11-26: 原画 → native 3024×1964, 超清 → 2216×1440,
   *  自动 → 1662×1080). Connect options ask for 原画 @ 60, so that is the starting state. */
  private settings = { quality: 4, fps: 60 };
  private limitedQuality = false;
  /** Frame rate: field 1 is an option index (30→1, 60→2, 90→3, other→4), field 18 the real rate. */
  setFps(fps: number) { this.settings.fps = fps; this.sendCapture([]); }
  /** Quality preset, field 2: 2 高清, 3 超清 (≤1440p), 4 原画 (native), 5 自动 (≤1080p). */
  setQuality(q: number) { this.settings.quality = q; this.sendCapture([]); }
  /** CaptureSettingRequest as flat [field, value, …] pairs (same message as uuremote-viewer's control center). */
  private sendCapture(fields: number[]) {
    if (this.control?.readyState !== "open") return;
    // Always the full set, like the official viewer: quality and fps (see `settings`), and the screen —
    // without field 4 a multi-screen host fell back to the screen of an earlier request.
    const has = (n: number) => fields.some((f, i) => i % 2 === 0 && f === n);
    const fps = this.settings.fps;
    if (!has(2)) fields = [...fields, 2, this.settings.quality];
    if (!has(18)) fields = [...fields, 1, ({ 30: 1, 60: 2, 90: 3 } as Record<number, number>)[fps] ?? 4, 18, fps];
    if (this.currentScreen !== undefined && !has(4)) fields = [...fields, 4, this.currentScreen];
    this.control.send(new Uint8Array(Controller.captureSetting(++this.captureSeq, new Uint32Array(fields) as unknown as number[])));
  }

  private last = { jitter: 0, emitted: 0, decode: 0, decoded: 0, lost: 0, received: 0, bytes: 0, at: 0 };
  private async pollStats() {
    if (!this.pc) return;
    const report = await this.pc.getStats();
    let pair: RTCIceCandidatePairStats | undefined, inbound: any;
    const mainMid = this.videos[0]?.mid;
    const tracks: { index: number; width: number; height: number; decoded: number }[] = [];
    // The pair in use: the transport's selectedCandidatePairId (standard); otherwise a nominated
    // succeeded pair; otherwise the succeeded pair carrying the most data. `nominated` alone is not
    // reliable: it was missing in a live session (stats showed rtt 0 and path "-").
    let selectedId: string | undefined, busiest: RTCIceCandidatePairStats | undefined;
    report.forEach((s) => {
      if (s.type === "transport" && s.selectedCandidatePairId) selectedId = s.selectedCandidatePairId;
      if (s.type === "candidate-pair" && s.state === "succeeded") {
        if (s.nominated) pair = s;
        if (!busiest || (s.bytesReceived ?? 0) > (busiest.bytesReceived ?? 0)) busiest = s;
      }
      if (s.type === "inbound-rtp" && s.kind === "video") {
        const index = this.videos.findIndex((v) => v.mid === s.mid);
        tracks.push({ index, width: s.frameWidth ?? 0, height: s.frameHeight ?? 0, decoded: s.framesDecoded ?? 0 });
        if (s.mid === (this.videos[this.shown]?.mid ?? mainMid) || !inbound) inbound = s;
      }
    });
    pair = (selectedId ? report.get(selectedId) : undefined) ?? pair ?? busiest;
    this.events.tracks?.(tracks);
    this.followLiveTrack(tracks);
    const local = pair ? report.get(pair.localCandidateId) : undefined;
    // Per-interval averages: jitter buffer wait and decode time per frame.
    const d = (now: number, prev: number) => Math.max(0, (now ?? 0) - prev);
    const emitted = d(inbound?.jitterBufferEmittedCount, this.last.emitted), decoded = d(inbound?.framesDecoded, this.last.decoded);
    const jitterMs = emitted ? (d(inbound?.jitterBufferDelay, this.last.jitter) / emitted) * 1000 : 0;
    const decodeMs = decoded ? (d(inbound?.totalDecodeTime, this.last.decode) / decoded) * 1000 : 0;
    const lostNow = d(inbound?.packetsLost, this.last.lost), recvNow = d(inbound?.packetsReceived, this.last.received);
    const lossPct = lostNow + recvNow ? (lostNow / (lostNow + recvNow)) * 100 : 0;
    const now = performance.now(), secs = this.last.at ? (now - this.last.at) / 1000 : 0;
    const mbps = secs ? (d(inbound?.bytesReceived, this.last.bytes) * 8) / 1e6 / secs : 0;
    this.last = { jitter: inbound?.jitterBufferDelay ?? 0, emitted: inbound?.jitterBufferEmittedCount ?? 0, decode: inbound?.totalDecodeTime ?? 0, decoded: inbound?.framesDecoded ?? 0,
      lost: inbound?.packetsLost ?? 0, received: inbound?.packetsReceived ?? 0, bytes: inbound?.bytesReceived ?? 0, at: now };
    this.events.stats({
      width: inbound?.frameWidth ?? 0, height: inbound?.frameHeight ?? 0, fps: Math.round(inbound?.framesPerSecond ?? 0),
      rtt: Math.round((pair?.currentRoundTripTime ?? 0) * 1000), lost: Math.max(0, inbound?.packetsLost ?? 0),
      path: local ? `${local.candidateType}${local.relayProtocol ? "/" + local.relayProtocol : ""}` : "-",
      jitterMs: Math.round(jitterMs), decodeMs: Math.round(decodeMs * 10) / 10,
      lossPct: Math.round(lossPct * 10) / 10, mbps: Math.round(mbps * 10) / 10,
    });
  }

  /** `reason` undefined = the user disconnected. */
  end(reason?: unknown) {
    if (this.ended) return;
    const byUser = reason === undefined;
    this.ended = true;
    for (const j of this.controller.releaseAll()) this.sendJson(j);
    this.timers.forEach(clearInterval);
    // Keep the last picture for the page to show behind the reconnect dialog.
    if (this.wasReady && this.video.videoWidth) {
      try {
        const c = document.createElement("canvas");
        c.width = Math.min(1280, this.video.videoWidth); c.height = Math.round(c.width * this.video.videoHeight / this.video.videoWidth);
        c.getContext("2d")!.drawImage(this.video, 0, 0, c.width, c.height);
        this.events.lastFrame?.(c.toDataURL("image/jpeg", 0.6));
      } catch { /* no frame */ }
    }
    this.control?.close();
    this.pc?.close();
    this.ws?.close();
    if (this.cursorUrl) URL.revokeObjectURL(this.cursorUrl);
    this.video.srcObject = null;
    const message = byUser ? undefined : reason instanceof Error ? reason.message : describeError(reason);
    this.events.phase("ended", message);
    this.events.ended({ message, byUser, retry: !byUser && this.wasReady });
  }
}
