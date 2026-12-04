import { createSignal, onCleanup, Show, type JSX } from "solid-js";

/** Button that toggles a panel; closes on outside click or Esc. */
export function Popover(props: { trigger: JSX.Element; title: string; class?: string; align?: "left" | "right"; onOpen?: (open: boolean) => void; children: JSX.Element }) {
  const [open, setOpen] = createSignal(false);
  let root!: HTMLDivElement;
  const set = (v: boolean) => { setOpen(v); props.onOpen?.(v); };
  const outside = (e: PointerEvent) => { if (open() && !root.contains(e.target as Node)) set(false); };
  const esc = (e: KeyboardEvent) => { if (open() && e.key === "Escape") { set(false); } };
  document.addEventListener("pointerdown", outside, true);
  document.addEventListener("keydown", esc, true);
  onCleanup(() => { document.removeEventListener("pointerdown", outside, true); document.removeEventListener("keydown", esc, true); });
  return (
    <div class={`popover ${props.class ?? ""}`} ref={root}>
      <button class="icon" classList={{ on: open() }} title={props.title} aria-expanded={open()} onClick={() => set(!open())}>{props.trigger}</button>
      <Show when={open()}><div class="panel" classList={{ right: props.align === "right" }} onClick={(e) => e.stopPropagation()}>{props.children}</div></Show>
    </div>
  );
}

export function Kbd(props: { keys: string[] }) {
  return <span class="kbd">{props.keys.map((k) => <kbd>{k}</kbd>)}</span>;
}

/** Segmented choice. */
export function Segmented<T extends string | number>(props: { value: T; options: { value: T; label: string; disabled?: string }[]; onChange: (v: T) => void }) {
  return (
    <div class="segmented">
      {props.options.map((o) => <button classList={{ on: o.value === props.value }} disabled={!!o.disabled} title={o.disabled} onClick={() => props.onChange(o.value)}>{o.label}</button>)}
    </div>
  );
}

export function Toggle(props: { checked: boolean; onChange: (v: boolean) => void; children: JSX.Element }) {
  return (
    <label class="toggle">
      <input type="checkbox" checked={props.checked} onChange={(e) => props.onChange(e.currentTarget.checked)} />
      <span class="track"><span class="thumb" /></span>
      <span>{props.children}</span>
    </label>
  );
}
