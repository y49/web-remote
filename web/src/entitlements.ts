// What the account's entitlements allow, for the page to grey out options the host will not honour.
// The entitlements themselves go to the host verbatim (ConnectOptions field 13); this only reads them.
//
// Shape (GET /api/v1/member/entitlements, 2026-12-04): features.<name>.periods = [{ start_time, end_time,
// grant_type, limit }]. Time-bound grants (grant_type 2) come first, then the default (no times, grant_type 0).

export type Limits = {
  /** Frame rates the account may use; undefined = not limited. */
  fps?: number[];
  /** Quality names the account may use ("general" on the free tier); undefined = not limited. */
  quality?: string[];
};

type Period = { start_time: number | null; end_time: number | null; limit?: Record<string, unknown> };

/** The limit of the period in force at `now` (seconds), or undefined. */
function activeLimit(features: Record<string, { periods?: Period[] }>, name: string, now: number) {
  const periods = features[name]?.periods;
  if (!Array.isArray(periods)) return undefined;
  return periods.find((p) => (p.start_time == null || p.start_time <= now) && (p.end_time == null || now < p.end_time))?.limit;
}

/** Limits from `{"features": …}` (the parseEntitlements result); empty when it cannot be read. */
export function readLimits(entitlements: string | null, nowMs = Date.now()): Limits {
  if (!entitlements) return {};
  let features: Record<string, { periods?: Period[] }>;
  try { features = JSON.parse(entitlements).features ?? {}; } catch { return {}; }
  const now = nowMs / 1000, out: Limits = {};
  const fps = activeLimit(features, "screen_refresh_rate", now)?.fps;
  if (Array.isArray(fps) && fps.length && fps.every((v) => typeof v === "number")) out.fps = fps;
  const quality = activeLimit(features, "screen_quality", now)?.quality;
  if (Array.isArray(quality) && quality.length && quality.every((v) => typeof v === "string")) out.quality = quality;
  return out;
}
