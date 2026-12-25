import { type ReactNode, useEffect, useRef } from "react";
import type { Safety } from "./api";
import { toasts } from "./store";

const ICONS = {
  check: "M4 8.5l2.8 2.8L12 5.5",
  alert: "M8 4.5v4.2M8 11.2v.1",
  question: "M6 6.2a2 2 0 113 1.7c-.7.4-1 .8-1 1.5M8 11.6v.1",
  lock: "M5.5 7.5V6a2.5 2.5 0 015 0v1.5M4.5 7.5h7v5h-7z",
  shield: "M8 3l4.5 1.6v3.6c0 2.6-1.9 4.3-4.5 5-2.6-.7-4.5-2.4-4.5-5V4.6z",
  layers: "M8 3.5l5 2.6-5 2.6-5-2.6zM3 9.4l5 2.6 5-2.6",
  chevron: "M6 3.8L10.2 8 6 12.2",
  plus: "M8 3.5v9M3.5 8h9",
  close: "M4.5 4.5l7 7M11.5 4.5l-7 7",
  trash: "M3.5 4.5h9M6.3 4.5V3.2h3.4v1.3M4.7 4.5l.6 8.3h5.4l.6-8.3",
  drive: "M3 9.5l1.7-5.3h6.6L13 9.5M3 9.5h10v3.3H3zM10.8 11.2v.1",
  folder: "M2.8 4.2h3.6l1.2 1.5h5.6v7H2.8z",
  refresh: "M12.6 8a4.6 4.6 0 11-1.5-3.4M12.8 2.8v2.6h-2.6",
  search: "M7 11.2a4.2 4.2 0 100-8.4 4.2 4.2 0 000 8.4zM10.2 10.2l3 3",
  agent: "M8 2.8l1.3 3.9L13.2 8l-3.9 1.3L8 13.2 6.7 9.3 2.8 8l3.9-1.3z",
  bookmark: "M4.7 3h6.6v10L8 10.4 4.7 13z",
  clock: "M8 13.2A5.2 5.2 0 108 2.8a5.2 5.2 0 000 10.4zM8 5.2V8l2 1.3",
  file: "M4.2 2.8h4.6l3 3v7.4H4.2zM8.8 2.8v3h3",
} as const;
export type IconName = keyof typeof ICONS;

export function Icon({ name }: { name: IconName }) {
  return (
    <svg className="icon" viewBox="0 0 16 16" aria-hidden="true">
      <path d={ICONS[name]} />
    </svg>
  );
}

const SAFETY_ICONS: Record<Safety, IconName> = {
  safe: "check",
  review: "alert",
  mixed: "layers",
  unknown: "question",
  protected: "shield",
  locked: "lock",
};
export const SafetyIcon = ({ safety }: { safety: Safety }) => (
  <span className={`badge ${safety}`}>
    <Icon name={SAFETY_ICONS[safety]} />
  </span>
);

export function IconButton(p: { icon: IconName; label: string; onClick: () => void; className?: string }) {
  return (
    <button
      type="button"
      className={`icon-button ${p.className ?? ""}`}
      title={p.label}
      aria-label={p.label}
      onClick={(e) => {
        e.stopPropagation();
        p.onClick();
      }}
    >
      <Icon name={p.icon} />
    </button>
  );
}

export function Segmented<T extends string>(p: {
  label: string;
  value: T;
  options: [T, ReactNode][];
  onChange: (v: T) => void;
}) {
  return (
    <fieldset className="segmented" aria-label={p.label}>
      {p.options.map(([value, text]) => (
        <button type="button" key={value} aria-pressed={value === p.value} onClick={() => p.onChange(value)}>
          {text}
        </button>
      ))}
    </fieldset>
  );
}

/** A path that loses its start instead of its end when it doesn't fit. */
export const Tail = ({ text }: { text: string }) => (
  <span className="tail">
    <bdi>{text}</bdi>
  </span>
);

/** A modal window. Escape closes it unless `onClose` is missing. */
export function Modal(p: { title: string; onClose?: () => void; children: ReactNode; wide?: boolean }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => ref.current?.showModal(), []);
  return (
    <dialog
      ref={ref}
      className={p.wide ? "wide" : ""}
      onCancel={(e) => {
        e.preventDefault();
        p.onClose?.();
      }}
    >
      <header>
        <h2>{p.title}</h2>
        {p.onClose && <IconButton icon="close" label="Close" onClick={p.onClose} />}
      </header>
      {p.children}
      <Toasts />
    </dialog>
  );
}

export function Toasts() {
  return (
    <div className="toasts" role="status">
      {toasts.use().map((t) => (
        <p key={t.id}>{t.text}</p>
      ))}
    </div>
  );
}
