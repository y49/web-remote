import { createResource, createSignal, Match, Switch } from "solid-js";
import { Core, describeError } from "./core";
import { Desktop } from "./Desktop";
import { Devices, type Open } from "./Devices";
import { Login } from "./Login";

export function App() {
  const [core] = createResource(() => Core.open());
  const [signedIn, setSignedIn] = createSignal(false);
  const [open, setOpen] = createSignal<Open | null>(null);
  const loggedIn = () => signedIn() || !!core()?.session;
  return (
    <Switch>
      <Match when={core.error}><div class="center"><p class="error mono">init failed: {describeError(core.error)}</p></div></Match>
      <Match when={core.loading}><div class="center muted mono">loading…</div></Match>
      <Match when={core() && open()}><Desktop core={core()!} {...open()!} onExit={() => setOpen(null)} /></Match>
      <Match when={core() && loggedIn()}>
        <Devices core={core()!} onOpen={setOpen} onLogout={() => { core()!.setSession(null, false); setSignedIn(false); }} />
      </Match>
      <Match when={core()}><Login core={core()!} onDone={() => setSignedIn(true)} /></Match>
    </Switch>
  );
}
