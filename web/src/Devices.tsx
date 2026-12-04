import { createEffect, createResource, createSignal, For, Match, onCleanup, Show, Switch } from "solid-js";
import { Ellipsis, Eye, Laptop, LogOut, Monitor, Play, RefreshCw, Zap } from "lucide-solid";
import { Core, describeError, type Device } from "./core";
import { ago, lastConnected, snapshot } from "./thumbs";
import { Kbd, Popover, Segmented } from "./ui";

export type Open = { device: Device; forceRelay: boolean; forceJoin: boolean; viewOnly: boolean };

function mask(s: string) { return /^\d{7,}$/.test(s) ? `${s.slice(0, 3)}****${s.slice(-2)}` : s; }

export function Devices(props: { core: Core; onOpen: (o: Open) => void; onLogout: () => void }) {
  const [list, { refetch }] = createResource<Device[]>(() => props.core.devices());
  const [route, setRoute] = createSignal<"relay" | "auto">((localStorage.getItem("wr.route") as "relay" | "auto") ?? "relay");
  const [now, setNow] = createSignal(Date.now());
  const timer = setInterval(() => { setNow(Date.now()); if (!document.hidden) refetch(); }, 30_000);
  const who = () => props.core.session?.nickname || props.core.session?.user_id || "";
  const open = (device: Device, extra: Partial<Open> = {}) =>
    props.onOpen({ device, forceRelay: route() === "relay", forceJoin: false, viewOnly: false, ...extra });
  // Online first, then most recently used.
  const sorted = () => [...(list() ?? [])].sort((a, b) => Number(b.online) - Number(a.online) || (lastConnected(b.id) ?? 0) - (lastConnected(a.id) ?? 0));
  const groups = () => [
    { title: "my devices", items: sorted().filter((d) => !d.shared) },
    { title: "shared with me", items: sorted().filter((d) => d.shared) },
  ].filter((g) => g.items.length);
  const ordered = () => groups().flatMap((g) => g.items);
  const online = () => (list() ?? []).filter((d) => d.online).length;

  // 1–9 connects to the n-th card, R refreshes.
  const keys = (e: KeyboardEvent) => {
    if (e.ctrlKey || e.metaKey || e.altKey || (e.target as HTMLElement).closest("input, textarea, select")) return;
    if (e.key === "r" || e.key === "R") { refetch(); return; }
    const n = Number(e.key);
    const d = n >= 1 && n <= 9 ? ordered()[n - 1] : undefined;
    if (d?.online) open(d);
  };
  window.addEventListener("keydown", keys);

  // ?connect=<device id>[&view=1]: open that device as soon as it is listed online (bookmarks, smoke test).
  const params = new URLSearchParams(location.search);
  let autoOpened = !params.get("connect");
  createEffect(() => {
    const d = list()?.find((x) => x.id === params.get("connect"));
    if (autoOpened || !d?.online) return;
    autoOpened = true;
    open(d, { viewOnly: params.get("view") === "1" });
  });
  onCleanup(() => { clearInterval(timer); window.removeEventListener("keydown", keys); });

  return (
    <div class="page">
      <header class="bar">
        <span class="crumb">~/devices</span>
        <Show when={list()}><span class="summary mono">{list()!.length} devices · <span class="good">{online()} online</span></span></Show>
        <span class="grow" />
        <button class="icon" title="刷新 (R)" onClick={() => refetch()} classList={{ spin: list.loading }}><RefreshCw size={16} /></button>
        <Popover title="账号" align="right" trigger={<span class="avatar mono">{who().slice(-2)}</span>}>
          <div class="menu">
            <div class="account-row"><span class="avatar mono">{who().slice(-2)}</span><span class="mono">{mask(who())}</span></div>
            <hr />
            <div class="menu-label">route</div>
            <Segmented value={route()} onChange={(v) => { setRoute(v); localStorage.setItem("wr.route", v); }}
              options={[{ value: "relay", label: "中继" }, { value: "auto", label: "自动" }]} />
            <p class="hint">中继：走网易 TURN，跨网络更稳。自动：由 WebRTC 选路，同一局域网更快。</p>
            <hr />
            <button class="item" onClick={props.onLogout}><LogOut size={15} />退出登录</button>
          </div>
        </Popover>
      </header>

      <Switch>
        <Match when={list.error}>
          <div class="empty"><p class="error mono">{describeError(list.error)}</p>
            <Show when={!props.core.session} fallback={<button onClick={() => refetch()}>重试</button>}><button onClick={props.onLogout}>重新登录</button></Show></div>
        </Match>
        <Match when={!list() && list.loading}><div class="empty muted mono">loading…</div></Match>
        <Match when={list()?.length === 0}><div class="empty muted">账号下还没有其他设备。在要控制的电脑上安装 UU 远程并登录同一个账号。</div></Match>
        <Match when={list()}>
          <For each={groups()}>{(g) => (
            <section class="group">
              <h2 class="group-title">{g.title}</h2>
              <div class="grid">
                <For each={g.items}>{(d) => {
                  const index = () => ordered().indexOf(d) + 1;
                  const picture = () => snapshot(d.id) ?? d.wallpaper;
                  const last = () => { now(); const t = lastConnected(d.id); return t ? ago(t) : null; };
                  return (
                    <div class="card" classList={{ offline: !d.online }} role="button" tabindex={d.online ? 0 : -1}
                      onClick={() => d.online && open(d)} onKeyDown={(e) => e.key === "Enter" && d.online && open(d)}>
                      <div class="preview">
                        <Show when={picture()} fallback={<div class="preview-empty">{d.platform === 4 ? <Laptop size={36} stroke-width={1.25} /> : <Monitor size={36} stroke-width={1.25} />}</div>}>
                          <img src={picture()!} alt="" loading="lazy" referrerpolicy="no-referrer" onError={(e) => { e.currentTarget.style.display = "none"; }} />
                        </Show>
                        <span class="status mono"><span class={d.online ? "dot on" : "dot"} />{d.online ? "online" : "offline"}</span>
                        <Show when={index() <= 9}><span class="index"><kbd>{index()}</kbd></span></Show>
                        <Show when={d.online}><span class="play"><Play size={18} fill="currentColor" />连接</span></Show>
                      </div>
                      <div class="card-body">
                        <div class="card-name" title={d.name}>{d.name}</div>
                        <div class="card-meta mono">{d.platform === 4 ? "macOS" : "Windows"}{last() ? ` · ${last()}` : ""}</div>
                      </div>
                      <Show when={d.online}>
                        <div class="card-more" onClick={(e) => e.stopPropagation()}>
                          <Popover title="更多" align="right" trigger={<Ellipsis size={16} />}>
                            <div class="menu">
                              <button class="item" onClick={() => open(d, { viewOnly: true })}><Eye size={15} />仅查看</button>
                              <button class="item" onClick={() => open(d, { forceJoin: true })}><Zap size={15} />抢占连接<span class="muted">挤掉其他控制端</span></button>
                            </div>
                          </Popover>
                        </div>
                      </Show>
                    </div>
                  );
                }}</For>
              </div>
            </section>
          )}</For>
          <p class="keys-hint mono"><Kbd keys={["1"]} />–<Kbd keys={["9"]} /> 连接 · <Kbd keys={["R"]} /> 刷新 · 连接后 <Kbd keys={["Ctrl", "Alt", "M"]} /> 工具栏</p>
        </Match>
      </Switch>
      <footer class="disclaimer mono">非官方客户端 · 与网易无关</footer>
    </div>
  );
}
