// Exploration (view-only): which CaptureSettingRequest restores native resolution after a screen switch?
import { readFileSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir, homedir } from "node:os";
import { join } from "node:path";
import puppeteer from "puppeteer-core";
const device = process.argv[2];
const cfg = JSON.parse(readFileSync(process.env.WR_IDENTITY || join(homedir(), ".config/uuremote/config.json"), "utf8"));
const profile = mkdtempSync(join(tmpdir(), "remote-explore-"));
const browser = await puppeteer.launch({ executablePath: process.env.CHROME || "/usr/bin/google-chrome", headless: true, userDataDir: profile, args: ["--autoplay-policy=no-user-gesture-required"] });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
try {
  const page = await browser.newPage();
  await page.evaluateOnNewDocument((id, s) => { localStorage.setItem("wr.identity", JSON.stringify(id)); sessionStorage.setItem("wr.session", JSON.stringify(s)); },
    { client_id: cfg.client_id, system_id: cfg.system_id, machine_guid: cfg.machine_guid || cfg.client_id, device_id: cfg.device_id },
    { user_id: cfg.user_id, token: cfg.token, csrf: cfg.csrf, nickname: "x" });
  await page.goto(`http://127.0.0.1:8080/?debug=1&connect=${device}&view=1`);
  const wr = (e) => page.evaluate(`(() => { const w = window.__wr; return w ? (${e}) : null; })()`);
  const until = async (e, ms) => { const end = Date.now() + ms; while (Date.now() < end) { const v = await wr(e); if (v) return v; await sleep(250); } return null; };
  if (!(await until(`w.phase() === "ready"`, 40000))) throw new Error("not ready");
  await until("w.stats() && w.stats().width", 10000);
  const screens = await until("w.screens().length && w.screens()", 5000);
  for (const s of screens) console.log(`screen ${s.id} ${s.name}: pixel ${s.width}x${s.height} logical ${s.logical_width}x${s.logical_height} track ${s.track}`);
  const target = screens.find((s) => !s.primary) ?? screens[0];
  await wr(process.argv[3] === "action" ? `w.selectScreenAction(${target.id})` : `w.selectScreen(${target.id})`);
  console.log("switch via", process.argv[3] ?? "capture");
  await until(`w.screen() === ${target.id}`, 5000); await sleep(3000);
  const res = async () => { const x = await wr("w.stats()"); return `${x.width}x${x.height}@${x.fps}`; };
  console.log(`after switch to ${target.name}: ${await res()}`);
  const pw = target.width, ph = target.height, lw = target.logical_width, lh = target.logical_height;
  console.log("current screen:", await wr("w.screen()"));
  const tries = [
    ["quality 4 (原画)", [2, 4]],
    ["quality 4 + fps 60", [2, 4, 1, 2, 18, 60]],
    ["quality 5 (auto)", [2, 5]],
    ["quality 3 (超清)", [2, 3]],
  ];
  for (const [name, fields] of tries) {
    await wr(`w.capture(${JSON.stringify(fields)})`);
    await sleep(4000);
    const n = (await wr("w.screens()")).length;
    const r = await res();
    console.log(`${name.padEnd(34)} → ${r}  screens ${n}`);
    if (n !== screens.length) { console.log("virtual screen appeared: stop"); break; }
    if (r.startsWith(`${pw}x${ph}`)) console.log("   ^ native");
  }
} catch (e) { console.log("error", e.message); }
finally { await browser.close(); rmSync(profile, { recursive: true, force: true }); }
