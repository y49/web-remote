// Allow-lists shared by the API and signaling routes (same rules as crates/relay).

/** Only NetEase UU hosts over https: the relay must not become an open proxy. */
export function allowedUpstream(raw: string): URL | null {
  let u: URL;
  try { u = new URL(raw.replace(/\/+$/, "")); } catch { return null; }
  const host = u.hostname.toLowerCase();
  return u.protocol === "https:" && host.endsWith(".nie.163.com") && !u.username && !u.password && !u.search ? u : null;
}

/** Signaling target: only `wss://*.nie.163.com` with no credentials in the URL. */
export function allowedSignalUrl(raw: string): URL | null {
  let u: URL;
  try { u = new URL(raw); } catch { return null; }
  const host = u.hostname.toLowerCase();
  return u.protocol === "wss:" && host.endsWith(".nie.163.com") && !u.username && !u.password ? u : null;
}

/** Same-origin pages and configured origins pass; requests without Origin pass (not readable cross-site).
 *  Returns the origin to echo in CORS headers, null for none, or false to refuse. */
export function originAllowed(headers: Headers, host: string, allow: string[]): string | null | false {
  const origin = headers.get("origin");
  if (!origin) return null;
  if (origin.split("://")[1] === host) return null;
  return allow.includes(origin) ? origin : false;
}

/** Browser headers to upstream headers: a fixed allow-list plus the two renames. */
export function upstreamHeaders(incoming: Headers): Headers {
  const out = new Headers();
  for (const [name, value] of incoming) {
    const n = name.toLowerCase();
    if (n === "x-relay-ua") out.set("user-agent", value);
    else if (n === "x-relay-cookie") out.set("cookie", value);
    else if (["content-type", "accept", "authorization", "x-csrf-token"].includes(n) || n.startsWith("x-param-")) out.set(n, value);
  }
  return out;
}

export function parseList(raw: string | undefined): string[] {
  return (raw ?? "").split(",").map((s) => s.trim().replace(/\/+$/, "")).filter(Boolean);
}
