import { invoke } from "@tauri-apps/api/core";
import type { PointerEvent as ReactPointerEvent } from "react";
import { stage } from "./api";
import { size } from "./format";
import { createStore } from "./store";

interface Load {
  paths: string[];
  label: string;
  bytes: number;
}
export const dragging = createStore<(Load & { x: number; y: number; over: boolean }) | null>(null);

/** Files dragged in from Finder. */
export const incoming = createStore(false);

/** Starts a drag once the pointer moves a few points, so that clicks keep working. */
export function startDrag(e: ReactPointerEvent, load: Load | null) {
  if (e.button !== 0 || !load?.paths.length) return;
  const from = { x: e.clientX, y: e.clientY };
  const stop = () => {
    removeEventListener("pointermove", move);
    removeEventListener("pointerup", up);
    removeEventListener("pointercancel", stop);
    removeEventListener("keydown", key);
    dragging.set(null);
  };
  const move = (ev: PointerEvent) => {
    const { clientX: x, clientY: y } = ev;
    if (!dragging.get() && Math.hypot(x - from.x, y - from.y) < 5) return;
    const outside = x < 0 || y < 0 || x > innerWidth || y > innerHeight;
    const [only] = load.paths;
    if (outside && only && load.paths.length === 1) {
      stop();
      void invoke("drag_out", { path: only });
      return;
    }
    const over = !!document.elementFromPoint(x, y)?.closest("[data-drop]");
    dragging.set({ ...load, x, y, over });
  };
  const up = () => {
    const d = dragging.get();
    stop();
    if (!d) return;
    // The click that follows a drag shouldn't open the item.
    const swallow = (c: Event) => c.stopPropagation();
    addEventListener("click", swallow, { capture: true, once: true });
    setTimeout(() => removeEventListener("click", swallow, { capture: true }), 0);
    if (d.over) void stage(d.paths);
  };
  const key = (ev: KeyboardEvent) => ev.key === "Escape" && stop();
  addEventListener("pointermove", move);
  addEventListener("pointerup", up);
  addEventListener("pointercancel", stop);
  addEventListener("keydown", key);
}

export function DragGhost() {
  const d = dragging.use();
  if (!d) return null;
  return (
    <div className="ghost" style={{ transform: `translate(${d.x + 12}px, ${d.y - 38}px)` }}>
      <strong>{d.label}</strong> <span>{size(d.bytes)}</span>
    </div>
  );
}
