import { useEffect, useRef } from "react";
import { type Segment, stage } from "./api";
import { startDrag } from "./drag";
import { size } from "./format";
import type { View } from "./Sunburst";
import { hovered } from "./store";
import { Icon, SafetyIcon, Tail } from "./ui";

interface Props {
  entries: Segment[];
  /** Search results show where each item is. */
  folderOf?: (path: string) => string;
  view: View;
  selected: string | null;
  staged: Set<string>;
  onSelect: (path: string) => void;
  onOpen: (s: Segment) => void;
  onUp?: () => void;
  onLook: (path: string) => void;
  onMenu: (s: Segment, x: number, y: number) => void;
}

export function FileList(p: Props) {
  const list = useRef<HTMLUListElement>(null);
  const hover = hovered.use();
  const max = p.entries[0]?.size ?? 1;

  useEffect(() => {
    if (p.selected) list.current?.querySelector(".selected")?.scrollIntoView({ block: "nearest" });
  }, [p.selected]);

  const onKeyDown = (e: React.KeyboardEvent) => {
    const rows = p.entries.filter((x) => x.path);
    const at = rows.findIndex((x) => x.path === p.selected);
    const current = rows[at];
    const go = (i: number) => {
      const next = rows[Math.min(rows.length - 1, Math.max(0, i))]?.path;
      if (next) p.onSelect(next);
    };
    if (e.key === "ArrowUp" && e.metaKey) p.onUp?.();
    else if (e.key === "ArrowDown") go(at + 1);
    else if (e.key === "ArrowUp") go(at - 1);
    else if (e.key === "ArrowLeft") p.onUp?.();
    else if ((e.key === "Enter" || e.key === "ArrowRight") && current) p.onOpen(current);
    else if (e.key === " " && current?.path) p.onLook(current.path);
    else if ((e.key === "Backspace" || e.key === "Delete") && current?.path) void stage([current.path]);
    else return;
    e.preventDefault();
  };

  if (!p.entries.length) return <p className="empty">Nothing here.</p>;
  return (
    // biome-ignore lint/a11y/noNoninteractiveTabindex: the arrow keys move through this list
    <ul className="files" ref={list} tabIndex={0} onKeyDown={onKeyDown} aria-label="Files and folders">
      {p.entries.map((s) => (
        // biome-ignore lint/a11y/useKeyWithClickEvents: the list handles the keyboard
        <li
          key={s.path ?? s.name}
          title={s.about}
          className={[
            s.path ? "" : "merged",
            s.path && s.path === p.selected ? "selected" : "",
            s.path && s.path === hover ? "hover" : "",
            s.path && p.staged.has(s.path) ? "staged" : "",
          ].join(" ")}
          onPointerEnter={() => hovered.set(s.path)}
          onPointerLeave={() => hovered.set(null)}
          onPointerDown={(e) =>
            startDrag(e, s.path ? { paths: [s.path], label: s.name, bytes: s.size } : null)
          }
          onClick={() => s.path && p.onSelect(s.path)}
          onDoubleClick={() => p.onOpen(s)}
          onContextMenu={(e) => {
            e.preventDefault();
            if (s.path) p.onMenu(s, e.clientX, e.clientY);
          }}
        >
          {p.view === "safety" ? <SafetyIcon safety={s.safety} /> : <i className={`swatch k-${s.kind}`} />}
          <span className="name">
            {s.name}
            {p.folderOf && s.path && (
              <small>
                <Tail text={p.folderOf(s.path)} />
              </small>
            )}
          </span>
          <span className="bar">
            <i style={{ width: `${Math.max(1, (s.size / max) * 100)}%` }} />
          </span>
          <span className="size">{size(s.size)}</span>
          {s.isDir && s.path ? (
            <button
              type="button"
              className="open"
              tabIndex={-1}
              aria-label={`Open ${s.name}`}
              onClick={(e) => {
                e.stopPropagation();
                p.onOpen(s);
              }}
            >
              <Icon name="chevron" />
            </button>
          ) : (
            <span className="open" />
          )}
        </li>
      ))}
    </ul>
  );
}
