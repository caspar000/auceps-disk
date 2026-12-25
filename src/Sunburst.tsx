import { memo, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { ChartNode, Segment } from "./api";
import { type Arc, arcPath, layout, origin, SAFETY, shares } from "./chart";
import { startDrag } from "./drag";
import { percent, plural, size } from "./format";
import { hovered } from "./store";

export type View = "kind" | "safety";
interface Props {
  root: ChartNode;
  view: View;
  onOpen: (s: Segment) => void;
  onUp?: () => void;
  onMenu: (s: Segment, x: number, y: number) => void;
}

export function Sunburst({ root, view, onOpen, onUp, onMenu }: Props) {
  const arcs = useMemo(() => layout(root), [root]);
  const svg = useRef<SVGSVGElement>(null);
  const shown = useRef({ arcs, root: root.path ?? "" });
  const [tip, setTip] = useState<{ arc: Arc; x: number; y: number } | null>(null);
  const [moving, setMoving] = useState(false);
  const hover = hovered.use();

  useLayoutEffect(() => {
    const old = shown.current;
    shown.current = { arcs, root: root.path ?? "" };
    const paths = svg.current?.querySelectorAll<SVGPathElement>("path.arc");
    const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
    const start = still ? null : origin(old.arcs, old.root, arcs, shown.current.root);
    if (!start || !paths) {
      // An interrupted animation leaves shapes behind that React doesn't know about.
      paths?.forEach((path, i) => {
        const a = arcs[i];
        if (a) path.setAttribute("d", arcPath(a));
      });
      setMoving(false);
      return;
    }
    const from = arcs.map(start);
    const began = performance.now();
    let frame = 0;
    const draw = (now: number) => {
      const t = Math.min(1, Math.max(0, (now - began) / 380));
      const e = 1 - (1 - t) ** 3;
      arcs.forEach((a, i) => {
        const f = from[i] ?? a;
        const mix = (x: number, y: number) => x + (y - x) * e;
        paths[i]?.setAttribute(
          "d",
          arcPath({ from: mix(f.from, a.from), to: mix(f.to, a.to), depth: mix(f.depth, a.depth) }),
        );
      });
      if (t < 1) frame = requestAnimationFrame(draw);
      else setMoving(false);
    };
    setMoving(true);
    draw(began);
    frame = requestAnimationFrame(draw);
    return () => cancelAnimationFrame(frame);
  }, [arcs, root.path]);

  const find = (e: { target: EventTarget }) => {
    const i = e.target instanceof Element ? e.target.getAttribute("data-i") : null;
    return i === null ? undefined : arcs[Number(i)];
  };
  // Hovering a list row lights up the item, or the closest folder that is drawn.
  const lit = hover && arcs.some((a) => a.key === hover) ? hover : null;

  return (
    <div className="sunburst">
      {/* biome-ignore lint/a11y/useKeyWithClickEvents: the file list offers the same actions to the keyboard */}
      <svg
        ref={svg}
        viewBox="-274 -274 548 548"
        role="img"
        aria-label={`${root.name}, ${size(root.size)}. The list beside the chart holds the same items.`}
        className={`${view} ${lit ? "lit" : ""}`}
        onPointerMove={(e) => {
          const arc = find(e);
          setTip(arc ? { arc, x: e.clientX, y: e.clientY } : null);
          const key = arc?.key ?? null;
          if (hovered.get() !== key) hovered.set(key);
        }}
        onPointerLeave={() => {
          setTip(null);
          hovered.set(null);
        }}
        onPointerDown={(e) => {
          const n = find(e)?.node;
          startDrag(e, n?.path ? { paths: [n.path], label: n.name, bytes: n.size } : null);
        }}
        onClick={(e) => {
          const arc = find(e);
          if (arc) onOpen(arc.node);
        }}
        onContextMenu={(e) => {
          e.preventDefault();
          const n = find(e)?.node;
          if (n?.path) onMenu(n, e.clientX, e.clientY);
        }}
      >
        {arcs.map((a, i) => (
          <path
            key={a.key}
            data-i={i}
            className={`arc k-${a.node.kind} s-${a.node.safety} d${a.depth} ${a.node.path ? "" : "merged"} ${a.key === lit ? "on" : ""}`}
            d={arcPath(a)}
          />
        ))}
        {view === "safety" && !moving && <Shares arcs={arcs} />}
        <circle r={74} className="hub" />
      </svg>
      <button
        type="button"
        className="center"
        onClick={onUp}
        disabled={!onUp}
        title={onUp && "Go up one folder"}
      >
        <strong>{size(root.size)}</strong>
        <span>{root.name}</span>
      </button>
      {tip && (
        <div
          className="tip"
          style={{
            left: Math.min(tip.x + 14, innerWidth - 270),
            top: Math.min(tip.y + 16, innerHeight - 110),
          }}
        >
          <strong>{tip.arc.node.name}</strong>
          <span>
            {size(tip.arc.node.size)}, {percent(tip.arc.node.size, root.size)} of {root.name}
          </span>
          {tip.arc.node.about ? (
            <span>{tip.arc.node.about}</span>
          ) : (
            <span>
              {SAFETY[tip.arc.node.safety].label}
              {tip.arc.node.isDir && `, ${plural(tip.arc.node.files, "file")}`}
            </span>
          )}
        </div>
      )}
    </div>
  );
}

const Shares = memo(({ arcs }: { arcs: Arc[] }) =>
  arcs
    .filter((a) => a.node.safety === "mixed")
    .map((a) => {
      const s = shares(a);
      return (
        <g key={a.key} className="shares">
          <path className="s-safe" d={s.safe} />
          <path className="s-review" d={s.review} />
        </g>
      );
    }),
);
