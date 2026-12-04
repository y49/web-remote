import { createSignal, For, onCleanup, Show } from "solid-js";
import { RefreshCw } from "lucide-solid";
import { Core, describeError, type QrCode } from "./core";
import { Toggle } from "./ui";

type Step = "loading" | "waiting" | "scanned" | "signing" | "failed";

export function Login(props: { core: Core; onDone: () => void }) {
  const [svg, setSvg] = createSignal("");
  const [step, setStep] = createSignal<Step>("loading");
  const [error, setError] = createSignal("");
  const [remember, setRemember] = createSignal(false);
  let alive = true, running = false;
  onCleanup(() => { alive = false; });

  async function run() {
    if (running) return;
    running = true;
    setError("");
    try {
      while (alive) {
        setStep("loading");
        let qr: QrCode;
        try { const g = await props.core.qrGen(); qr = g.qr; setSvg(g.svg); }
        catch (e) { setError(describeError(e)); setStep("failed"); return; }
        setStep("waiting");
        let last = 1;
        for (;;) {
          if (!alive) return;
          const r = await props.core.qrPoll(qr, last);
          if (r.action === "wait") { last = r.status; if (last === 1) setStep("waiting"); continue; }
          if (r.action === "scanned") { last = 2; setStep("scanned"); continue; }
          if (r.action === "refresh") { await new Promise((ok) => setTimeout(ok, r.delay_ms)); break; }
          if (r.action === "failed") { setError(describeError(r.error)); setStep("failed"); return; }
          setStep("signing");
          try { await props.core.qrLogin(qr, remember()); props.onDone(); }
          catch (e) { setError(describeError(e)); setStep("failed"); }
          return;
        }
      }
    } finally { running = false; }
  }
  run();

  const steps: { key: Step[]; label: string }[] = [
    { key: ["loading", "waiting"], label: "用 UU 远程 App 扫码" },
    { key: ["scanned"], label: "在手机上确认登录" },
    { key: ["signing"], label: "登录" },
  ];
  const index = () => steps.findIndex((s) => s.key.includes(step()));

  return (
    <div class="center">
      <section class="login">
        <div class="crumb">~/login</div>
        <button class="qr" classList={{ dim: step() === "failed" || step() === "loading" }} onClick={() => step() === "failed" && run()} disabled={step() !== "failed"} aria-label="二维码">
          <div class="qr-code" innerHTML={svg()} />
          <Show when={step() === "failed"}><span class="qr-overlay"><RefreshCw size={20} />点击刷新</span></Show>
        </button>
        <ol class="steps">
          <For each={steps}>{(s, i) => (
            <li classList={{ done: index() > i(), now: index() === i() }}>
              <span class="n">{i() + 1}</span>{s.label}
            </li>
          )}</For>
        </ol>
        <Show when={error()}><p class="error mono">{error()}</p></Show>
        <Toggle checked={remember()} onChange={setRemember}>记住登录</Toggle>
        <p class="hint">不记住时，关掉标签页就退出登录。这个浏览器会作为一台设备出现在你的 UU 设备列表里。</p>
      </section>
      <footer class="disclaimer mono">非官方客户端 · 与网易无关</footer>
    </div>
  );
}
