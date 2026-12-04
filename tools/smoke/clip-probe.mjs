// View-only: connect and print the host's full ScreenSources message (field numbers and values).
import { readFileSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir, homedir } from "node:os";
import { join } from "node:path";
import puppeteer from "puppeteer-core";
const device = process.argv[2];
const cfg = JSON.parse(readFileSync(process.env.WR_IDENTITY || join(homedir(), ".config/uuremote/config.json"), "utf8"));
const profile = mkdtempSync(join(tmpdir(), "remote-dump-"));
const browser = await puppeteer.launch({ executablePath: process.env.CHROME || "/usr/bin/google-chrome", headless: true, userDataDir: profile, args: ["--autoplay-policy=no-user-gesture-required"] });
try {
  const page = await browser.newPage();
  page.on("console", (m) => { const t = m.text(); if (t.startsWith("[clip") || t.startsWith("[datachannel") || t.startsWith("[phase] ready")) console.log(t.slice(0, 300)); });
  await page.evaluateOnNewDocument((id, s) => { localStorage.setItem("wr.identity", JSON.stringify(id)); sessionStorage.setItem("wr.session", JSON.stringify(s)); },
    { client_id: cfg.client_id, system_id: cfg.system_id, machine_guid: cfg.machine_guid || cfg.client_id, device_id: cfg.device_id },
    { user_id: cfg.user_id, token: cfg.token, csrf: cfg.csrf, nickname: "x" });
  await page.goto(`http://127.0.0.1:8080/?debug=1&connect=${device}&view=1`);
  await new Promise((r) => setTimeout(r, 12000));
} finally { await browser.close(); rmSync(profile, { recursive: true, force: true }); }
