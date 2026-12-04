// Smoke test against a real host, view-only (sends no keyboard or mouse input).
//   node smoke.mjs <device-id> [--page http://127.0.0.1:8080] [--chrome /path/to/chrome]
// Signs in with an identity file (default ~/.config/uuremote/config.json, as written by uu-remote-linux;
// override with WR_IDENTITY) inside a throwaway browser profile; credentials go to the page only and
// are never printed. Chrome: --chrome or CHROME, default /usr/bin/google-chrome.
import { readFileSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir, homedir } from "node:os";
import { join } from "node:path";
import puppeteer from "puppeteer-core";

const args = process.argv.slice(2);
const opt = (name, d) => { const i = args.indexOf(name); return i >= 0 ? args[i + 1] : d; };
const device = args.find((a) => !a.startsWith("--") && !args[args.indexOf(a) - 1]?.startsWith("--"));
if (!device) { console.error("usage: node smoke.mjs <device-id>"); process.exit(2); }
const page_ = opt("--page", "http://127.0.0.1:8080");
const chrome = opt("--chrome", process.env.CHROME || "/usr/bin/google-chrome");

const cfg = JSON.parse(readFileSync(process.env.WR_IDENTITY || join(homedir(), ".config/uuremote/config.json"), "utf8"));
const identity = { client_id: cfg.client_id, system_id: cfg.system_id, machine_guid: cfg.machine_guid || cfg.client_id, device_id: cfg.device_id };
const session = { user_id: cfg.user_id, token: cfg.token, csrf: cfg.csrf, nickname: "smoke" };

const profile = mkdtempSync(join(tmpdir(), "remote-smoke-"));
const browser = await puppeteer.launch({
  executablePath: chrome, headless: true, userDataDir: profile,
  args: ["--autoplay-policy=no-user-gesture-required", "--no-first-run", "--no-default-browser-check"],
});
const results = [];
const step = (name, ok, detail = "") => { results.push({ name, ok, detail }); console.log(`${ok ? "PASS" : "FAIL"}  ${name}${detail ? "  " + detail : ""}`); };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

try {
  const page = await browser.newPage();
  await page.setViewport({ width: 1600, height: 1000 });
  await page.evaluateOnNewDocument((id, s) => {
    localStorage.setItem("wr.identity", JSON.stringify(id));
    sessionStorage.setItem("wr.session", JSON.stringify(s));
  }, identity, session);
  await page.goto(`${page_}/?debug=1&connect=${encodeURIComponent(device)}&view=1`);
  const wr = (expr) => page.evaluate(`(() => { const w = window.__wr; return w ? (${expr}) : null; })()`);
  const until = async (expr, ms) => { const end = Date.now() + ms; while (Date.now() < end) { const v = await wr(expr); if (v) return v; await sleep(250); } return null; };

  const t0 = Date.now();
  const ready = await until(`w.phase() === "ready" || (w.ended() && w.ended().message) || w.elsewhere()`, 40000);
  const phase = await wr("w.phase()");
  step("connect", phase === "ready", phase === "ready" ? `${Date.now() - t0} ms` : JSON.stringify(await wr("w.ended() || w.elsewhere()") ?? ready));
  if (phase !== "ready") throw new Error("not connected");

  const pic = await until(`w.stats() && w.stats().width > 0 && w.stats()`, 10000);
  step("picture", !!pic, pic ? `${pic.width}x${pic.height} ${pic.fps}fps rtt ${pic.rtt}ms ${pic.path}` : "no frames in 10 s");

  const limits = (await wr("w.limits()")) ?? {};
  const screens = (await until("w.screens().length && w.screens()", 5000)) ?? [];
  const start = await wr("w.screen()");
  step("screens listed", screens.length > 0, screens.map((s) => `${s.id}:${s.name} ${s.width}x${s.height}${s.id === start ? " (current)" : ""}`).join(", "));
  const order = [...screens.filter((s) => s.id !== start), ...screens.filter((s) => s.id === start)];
  if (screens.length > 1) for (const s of order) {
    await wr(`w.selectScreen(${s.id})`);
    const switched = await until(`w.screen() === ${s.id}`, 5000);
    // Sample for a while: an "auto" quality host may start low and step up.
    const trail = [];
    for (let i = 0; i < 3; i++) { await sleep(1500); const x = await wr("w.stats()"); trail.push(x ? `${x.width}x${x.height}@${x.fps}` : "-"); }
    console.log(`      ${s.name}: ${trail.join(" → ")}`);
    const st = await wr("w.stats()");
    // 原画 shows the screen at native size; 自动 (limited accounts) caps it at 1080p.
    const sized = st && (limits.quality ? st.height <= 1080 && st.width > 0 : st.width === s.width && st.height === s.height);
    step(`switch to ${s.name}`, !!switched && st?.fps > 0 && sized,
      `${switched ? "current ok" : "current NOT updated"} · ${st?.width}x${st?.height} (native ${s.width}x${s.height}) · ${st?.fps}fps`);
  }
  // Quality presets drive the resolution: 超清 caps at 1440p, 原画 is native. An account whose
  // entitlements limit quality is held to 自动 (≤ 1080p) and frame rates to its list.
  const curId = await wr("w.screen()");
  const cur = screens.find((s) => s.id === curId);
  if (limits.fps) step("fps within entitlements", limits.fps.includes(await wr("w.fps()")), `fps ${await wr("w.fps()")} of [${limits.fps}]`);
  if (limits.quality) {
    await sleep(3000);
    const auto = await wr("w.stats()");
    step("quality limited to 自动 ≤ 1080p", (await wr("w.quality()")) === 5 && auto && auto.height <= 1080, `${auto?.width}x${auto?.height} (entitlements: ${limits.quality})`);
  } else if (cur) {
    await wr("w.setQuality(3)"); await sleep(5000);
    const hd = await wr("w.stats()");
    step("quality 超清 ≤ 1440p", hd && hd.height <= 1440 && hd.fps > 0, `${hd?.width}x${hd?.height} ${hd?.fps}fps`);
    await wr("w.setQuality(4)"); await sleep(5000);
    const nat = await wr("w.stats()");
    step("quality 原画 = native", nat && nat.width === cur.width && nat.height === cur.height, `${nat?.width}x${nat?.height} (native ${cur.width}x${cur.height})`);
  }
  const after = (await wr("w.screens()")) ?? [];
  step("no extra (virtual) screen", after.length === screens.length, `${screens.length} → ${after.length} screens`);
  const np = await wr("w.noPicture()");
  step("no stall hint", !np);
} catch (e) {
  if (e.message !== "not connected") step("run", false, String(e.message ?? e));
} finally {
  await browser.close();
  rmSync(profile, { recursive: true, force: true });
  const failed = results.filter((r) => !r.ok).length;
  console.log(`\n${results.length - failed}/${results.length} passed`);
  process.exit(failed ? 1 : 0);
}
