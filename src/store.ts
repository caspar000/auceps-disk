import { useSyncExternalStore } from "react";

export function createStore<T>(value: T) {
  const listeners = new Set<() => void>();
  const subscribe = (f: () => void) => {
    listeners.add(f);
    return () => listeners.delete(f);
  };
  return {
    get: () => value,
    set(next: T) {
      value = next;
      for (const f of listeners) f();
    },
    use: () => useSyncExternalStore(subscribe, () => value),
  };
}

export const toasts = createStore<{ id: number; text: string }[]>([]);
let next = 0;
export function toast(message: string) {
  const id = ++next;
  const text = message.replace(/\/Users\/[^/]+(?=\/)/g, "~");
  toasts.set([...toasts.get().slice(-2), { id, text }]);
  setTimeout(() => toasts.set(toasts.get().filter((t) => t.id !== id)), 7000);
}

/** Path under the pointer, shared by the chart and the list. */
export const hovered = createStore<string | null>(null);
