// Glue between the WASM core (builds/parses requests) and the network (fetch through the relay).
import init, * as wasm from "./core-pkg/remote_core.js";
import wasmUrl from "./core-pkg/remote_core_bg.wasm?url";

export type Identity = { client_id: string; system_id: string; machine_guid: string; device_id: string };
export type Session = { user_id: string; token: string; csrf: string; nickname: string };
export type Device = { id: string; name: string; platform: number; online: boolean; shared: boolean; wallpaper: string | null };
export type QrCode = { url: string; ticket: string };
export type ApiError = { kind: "token_expired" | "qr_expired" | "api" | "malformed" | "network"; http?: number; code?: number; msg?: string; what?: string };
export type Room = { token: string; signaling: string[]; connect_timeout_ms: number; platform: number | null };
export type QrPoll =
  | { action: "wait"; status: number }
  | { action: "scanned" }
  | { action: "confirmed" }
  | { action: "refresh"; delay_ms: number }
  | { action: "failed"; error: ApiError };
type HttpRequest = { method: string; path: string; headers: [string, string][]; body: string };

/** Relay origin; empty = same origin as the page. */
const RELAY: string = import.meta.env.VITE_RELAY ?? "";
/** Signaling WebSocket on the relay. */
export function relaySocketUrl(): string {
  const base = RELAY ? new URL(RELAY) : new URL(location.href);
  return `${base.protocol === "https:" ? "wss:" : "ws:"}//${base.host}/sig`;
}
/** Debug line: console, plus the relay's output when it runs with RELAY_DEBUG=1 (local development).
 *  Other relays (deployed instances, the Worker) have no /debug-log: stop forwarding after the first refusal. */
const debugQueue: string[] = [];
let debugSink = true;
export function dlog(...parts: unknown[]) {
  console.log(...parts);
  if (!debugSink) return;
  debugQueue.push(parts.map((p) => (typeof p === "string" ? p : JSON.stringify(p))).join(" "));
  if (debugQueue.length === 1) setTimeout(() => {
    const body = debugQueue.splice(0).join("\n");
    fetch(RELAY + "/debug-log", { method: "POST", body, keepalive: true })
      .then((r) => { if (!r.ok) { debugSink = false; debugQueue.length = 0; } })
      .catch(() => { debugSink = false; debugQueue.length = 0; });
  }, 300);
}
export const sleep = (ms: number) => new Promise((ok) => setTimeout(ok, ms));
const IDENTITY_KEY = "wr.identity";
const SESSION_KEY = "wr.session";

export function describeError(e: unknown): string {
  const err = e as ApiError;
  switch (err?.kind) {
    case "token_expired": return "登录已过期，请重新扫码";
    case "qr_expired": return "二维码已失效";
    case "network": return "连不上转发服务（relay）";
    case "api":
      if (err.code === 2002) return "这台电脑正在被其他设备控制，请先在那边断开（错误码 2002）";
      if (err.code === 900006) return "网易拒绝了来自中国大陆以外的连接（错误码 900006）：relay 部署在中国大陆以外（如香港、Cloudflare Workers），而账号没有\"国际连接\"权益。请把 relay 部署在中国大陆的网络里";
      if (err.code === 2007) return "网易提高了控制端最低版本要求（错误码 2007）。需要更新本项目，或在浏览器控制台执行 localStorage.setItem('wr.version', '新版本号') 后刷新";
      return err.msg ? `${err.msg}（代码 ${err.code}）` : `服务器返回错误（HTTP ${err.http}，代码 ${err.code}）`;
    case "malformed": return `服务器响应格式不对：${err.what}`;
    default: return String(e);
  }
}

async function send(req: HttpRequest, timeoutMs = 20_000): Promise<[number, string]> {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), timeoutMs);
  try {
    const r = await fetch(RELAY + req.path, {
      method: req.method, headers: req.headers, signal: ctrl.signal,
      body: req.method === "GET" ? undefined : req.body,
    });
    return [r.status, await r.text()];
  } catch {
    throw { kind: "network" } satisfies ApiError;
  } finally {
    clearTimeout(timer);
  }
}

function browserInfo() {
  const ua = navigator.userAgent;
  const os = /iPad|iPhone/.test(ua) ? "iOS" : /Mac OS X/.test(ua) ? "macOS" : /Windows/.test(ua) ? "Windows"
    : /Android/.test(ua) ? "Android" : /CrOS/.test(ua) ? "ChromeOS" : /Linux/.test(ua) ? "Linux" : "Unknown";
  const browser = /Edg\//.test(ua) ? "Edge" : /Firefox\//.test(ua) ? "Firefox" : /Chrome\//.test(ua) ? "Chrome" : /Safari\//.test(ua) ? "Safari" : "Browser";
  const memory = (navigator as { deviceMemory?: number }).deviceMemory;
  return {
    name: `${browser} · ${os}`, os, cpu: `${navigator.hardwareConcurrency || 0} threads`,
    screen: `${screen.width}x${screen.height}`, memory_mb: memory ? Math.round(memory * 1024) : 0,
  };
}

function read<T>(storage: Storage, key: string): T | null {
  try { const v = storage.getItem(key); return v ? (JSON.parse(v) as T) : null; } catch { return null; }
}
function write(storage: Storage, key: string, value: unknown) {
  try { if (value === null) storage.removeItem(key); else storage.setItem(key, JSON.stringify(value)); } catch { /* storage unavailable */ }
}

export class Core {
  private constructor(private client: wasm.WebClient, public identity: Identity, public session: Session | null) {}

  /** Loads WASM and the stored identity; registers this browser as a device on first use. */
  static async open(): Promise<Core> {
    await init({ module_or_path: wasmUrl });
    let identity = read<Identity>(localStorage, IDENTITY_KEY);
    if (!identity) {
      identity = wasm.newIdentity(crypto.randomUUID(), crypto.randomUUID(), crypto.randomUUID()) as Identity;
      write(localStorage, IDENTITY_KEY, identity);
    }
    // A session saved with "remember me" lives in localStorage, otherwise only for this tab.
    const session = read<Session>(sessionStorage, SESSION_KEY) ?? read<Session>(localStorage, SESSION_KEY);
    const client = new wasm.WebClient(identity, session);
    // Override when NetEase raises the minimum controller version (error 2007) before a new build:
    // localStorage["wr.version"] = "4.49.0.4900"
    const version = read<string>(localStorage, "wr.version") ?? localStorage.getItem("wr.version");
    if (version && /^\d+\.\d+\.\d+(\.\d+)?$/.test(version)) client.setVersion(version, version.split(".")[3] ?? "0");
    const core = new Core(client, identity, session);
    if (!identity.device_id) await core.register();
    return core;
  }

  private async register() {
    const [status, text] = await send(this.client.deviceInit(browserInfo(), Date.now()));
    const id = wasm.parseDeviceInit(status, text);
    this.client.setDeviceId(id);
    this.identity = { ...this.identity, device_id: id };
    write(localStorage, IDENTITY_KEY, this.identity);
  }

  async qrGen(): Promise<{ qr: QrCode; svg: string }> {
    const [status, text] = await send(this.client.qrGen(Date.now()));
    const qr = wasm.parseQrGen(status, text) as QrCode;
    return { qr, svg: wasm.qrSvg(qr.url) };
  }

  /** Long poll: the server answers when the status changes or after about 60 s. */
  async qrPoll(qr: QrCode, last: number): Promise<QrPoll> {
    try {
      const [status, text] = await send(this.client.qrStatus(qr, last, Date.now()), 65_000);
      return wasm.parseQrStatus(last, status, text) as QrPoll;
    } catch (e) {
      return { action: "failed", error: e as ApiError };
    }
  }

  async qrLogin(qr: QrCode, remember: boolean) {
    const [status, text] = await send(this.client.qrLogin(qr, Date.now()));
    const session = wasm.parseQrLogin(status, text) as Session;
    this.setSession(session, remember);
  }

  async devices(): Promise<Device[]> {
    const [status, text] = await send(this.client.deviceList(Date.now()));
    try {
      return wasm.parseDeviceList(status, text) as Device[];
    } catch (e) {
      if ((e as ApiError).kind === "token_expired") this.setSession(null, false);
      throw e;
    }
  }

  /** Join the device's room; retries like the official viewer (3 s, up to 5 times). */
  async join(device: string, force: boolean): Promise<Room> {
    for (let attempt = 0; ; attempt++) {
      const [status, text] = await send(this.client.join(device, force, Date.now()));
      try {
        return wasm.parseJoin(status, text) as Room;
      } catch (e) {
        if ((e as ApiError).kind === "token_expired") this.setSession(null, false);
        if (attempt >= 5 || !wasm.joinRetryable(e)) throw e;
        await sleep(3000);
      }
    }
  }

  /** The account's entitlements, verbatim, for the connect options (null when unavailable). */
  async entitlements(): Promise<string | null> {
    try {
      const [status, text] = await send(this.client.entitlements(Date.now()));
      return wasm.parseEntitlements(status, text);
    } catch { return null; }
  }

  get deviceId(): string { return this.identity.device_id; }

  setSession(session: Session | null, remember: boolean) {
    this.session = session;
    this.client.setSession(session);
    write(sessionStorage, SESSION_KEY, null);
    write(localStorage, SESSION_KEY, null);
    if (session) write(remember ? localStorage : sessionStorage, SESSION_KEY, session);
  }
}
