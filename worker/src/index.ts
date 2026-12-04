// Cloudflare Worker relay: the same stateless relay as crates/relay. It stores nothing and does not
// interpret payloads; it only does what a browser cannot: call the UU API without CORS, send
// User-Agent / Cookie (from X-Relay-UA / X-Relay-Cookie), and open the signaling WebSocket with an
// X-NRD-AUTH header. Logs carry method, path, status and frame counts only, never tokens or bodies.
import { allowedSignalUrl, allowedUpstream, originAllowed, parseList, upstreamHeaders } from "./rules.ts";

interface Env {
  ASSETS: Fetcher;
  API_BASE?: string;
  ALLOW_ORIGINS?: string;
}

const MAX_REQUEST = 1 << 20;
const MAX_RESPONSE = 4 << 20;
const FIRST_FRAME_TIMEOUT = 10_000;
const CONNECT_TIMEOUT = 12_000;

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    const url = new URL(request.url);
    if (url.pathname.startsWith("/api/")) return api(request, url, env);
    if (url.pathname === "/sig") return sig(request, url, env);
    return env.ASSETS.fetch(request);
  },
} satisfies ExportedHandler<Env>;

function withCors(resp: Response, origin: string | null): Response {
  if (origin) { resp.headers.set("access-control-allow-origin", origin); resp.headers.set("vary", "Origin"); }
  return resp;
}

async function api(request: Request, url: URL, env: Env): Promise<Response> {
  const started = Date.now();
  const base = allowedUpstream(env.API_BASE || "https://api.nrd.nie.163.com");
  if (!base) return new Response("API_BASE must be https://*.nie.163.com", { status: 500 });
  const origin = originAllowed(request.headers, url.host, parseList(env.ALLOW_ORIGINS));
  if (origin === false) return new Response(null, { status: 403 });
  if (request.method === "OPTIONS") {
    const resp = new Response(null, { status: 204, headers: { "access-control-allow-methods": "GET, POST, PUT, DELETE", "access-control-max-age": "600" } });
    const asked = request.headers.get("access-control-request-headers");
    if (asked) resp.headers.set("access-control-allow-headers", asked);
    return withCors(resp, origin);
  }
  let body: ArrayBuffer | undefined;
  if (request.method !== "GET" && request.method !== "HEAD") {
    if (Number(request.headers.get("content-length") ?? 0) > MAX_REQUEST) return new Response(null, { status: 413 });
    body = await request.arrayBuffer();
    if (body.byteLength > MAX_REQUEST) return new Response(null, { status: 413 });
  }
  const target = new URL(base);
  target.pathname = url.pathname;
  target.search = url.search;
  let upstream: Response;
  try {
    upstream = await fetch(target, { method: request.method, headers: upstreamHeaders(request.headers), body, redirect: "manual" });
  } catch (e) {
    console.log(`${request.method} ${url.pathname} -> upstream error ${(e as Error).name} (${Date.now() - started} ms)`);
    return withCors(new Response(null, { status: 502 }), origin);
  }
  if (Number(upstream.headers.get("content-length") ?? 0) > MAX_RESPONSE) return withCors(new Response(null, { status: 502 }), origin);
  const bytes = await upstream.arrayBuffer();
  if (bytes.byteLength > MAX_RESPONSE) return withCors(new Response(null, { status: 502 }), origin);
  console.log(`${request.method} ${url.pathname} -> ${upstream.status} ${Date.now() - started} ms`);
  const headers = new Headers({ "cache-control": "no-store" });
  const ctype = upstream.headers.get("content-type");
  if (ctype) headers.set("content-type", ctype);
  return withCors(new Response(bytes, { status: upstream.status, headers }), origin);
}

/** Signaling pass-through: the page opens /sig and sends one text frame
 *  `{"url": "wss://….nie.163.com/socket.io/?…", "token": "…"}`; every later frame is relayed unchanged.
 *  The token travels in that frame, not the URL, so it never appears in access logs. */
function sig(request: Request, url: URL, env: Env): Response {
  if (request.headers.get("upgrade")?.toLowerCase() !== "websocket") return new Response("expected a WebSocket", { status: 426 });
  if (originAllowed(request.headers, url.host, parseList(env.ALLOW_ORIGINS)) === false) return new Response(null, { status: 403 });
  const [client, browser] = Object.values(new WebSocketPair());
  browser.accept();
  relay(browser);
  return new Response(null, { status: 101, webSocket: client });
}

function relay(browser: WebSocket) {
  let upstream: WebSocket | null = null, closed = false, host = "", up = 0, down = 0;
  const pending: (string | ArrayBuffer)[] = [];
  const fail = (reason: string) => { if (!closed) { closed = true; try { browser.close(1011, reason); } catch {} try { upstream?.close(1000); } catch {} } };
  const firstTimer = setTimeout(() => fail("expected target frame"), FIRST_FRAME_TIMEOUT);
  let gotTarget = false;

  browser.addEventListener("message", (ev) => {
    if (!gotTarget) {
      gotTarget = true;
      clearTimeout(firstTimer);
      void connect(ev.data);
      return;
    }
    up++;
    if (upstream) upstream.send(ev.data); else pending.push(ev.data);
  });
  browser.addEventListener("close", () => {
    if (!closed && upstream) console.log(`SIG ${host} -> closed by page (frames up ${up}, down ${down})`);
    closed = true; try { upstream?.close(1000); } catch {}
  });
  browser.addEventListener("error", () => fail("browser error"));

  async function connect(first: string | ArrayBuffer) {
    let target: { url?: unknown; token?: unknown };
    try { target = JSON.parse(typeof first === "string" ? first : new TextDecoder().decode(first)); } catch { return fail("bad target frame"); }
    if (typeof target.url !== "string" || typeof target.token !== "string") return fail("bad target frame");
    const sigUrl = allowedSignalUrl(target.url);
    if (!sigUrl) return fail("target not allowed");
    host = sigUrl.host;
    // Workers open outbound WebSockets with fetch() on the https:// form of the URL.
    sigUrl.protocol = "https:";
    let resp: Response;
    try {
      resp = await Promise.race([
        fetch(sigUrl, { headers: { Upgrade: "websocket", "X-NRD-AUTH": target.token } }),
        new Promise<never>((_, reject) => setTimeout(() => reject(new Error("timeout")), CONNECT_TIMEOUT)),
      ]);
    } catch (e) {
      console.log(`SIG ${host} -> connect ${(e as Error).message === "timeout" ? "timeout" : "failed"}`);
      return fail("upstream connect failed");
    }
    const ws = resp.webSocket;
    if (!ws) { console.log(`SIG ${host} -> connect failed: http ${resp.status}`); return fail("upstream connect failed"); }
    if (closed) { ws.accept(); ws.close(1000); return; }
    ws.accept();
    upstream = ws;
    console.log(`SIG ${host} -> open`);
    ws.addEventListener("message", (ev) => { down++; try { browser.send(ev.data); } catch { fail("browser gone"); } });
    ws.addEventListener("close", (ev) => {
      if (closed) return; // the page closed first (logged there)
      closed = true;
      console.log(`SIG ${host} -> closed (frames up ${up}, down ${down})`);
      try { browser.close(1000, ev.reason.slice(0, 120)); } catch {}
    });
    ws.addEventListener("error", () => fail("upstream error"));
    for (const m of pending.splice(0)) ws.send(m);
  }
}
