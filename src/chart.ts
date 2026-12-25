import type { ChartNode, Kind, Safety } from "./api";

export const DEPTH = 5;
const RADII = [76, 126, 170, 209, 243, 272];

/** An arc of the sunburst. Angles go from 0 to 1, and depth 1 is the innermost ring. */
export interface Arc {
  node: ChartNode;
  key: string;
  from: number;
  to: number;
  depth: number;
}

export function layout(root: ChartNode): Arc[] {
  const arcs: Arc[] = [];
  const visit = (node: ChartNode, parentKey: string, from: number, to: number, depth: number) => {
    if (depth > DEPTH || node.size <= 0) return;
    let at = from;
    node.children.forEach((child) => {
      const span = ((to - from) * child.size) / node.size;
      const key = child.path ?? `${parentKey}//${child.name}`;
      if (span > 0.001) {
        arcs.push({ node: child, key, from: at, to: at + span, depth });
        visit(child, key, at, at + span, depth + 1);
      }
      at += span;
    });
  };
  visit(root, root.path ?? "", 0, 1, 1);
  return arcs;
}

function radius(depth: number): number {
  const d = Math.min(Math.max(depth, 0), DEPTH);
  const i = Math.min(Math.floor(d), DEPTH - 1);
  const [a = 0, b = 0] = [RADII[i], RADII[i + 1]];
  return a + (b - a) * (d - i);
}

const point = (angle: number, r: number) =>
  `${(Math.sin(angle * 2 * Math.PI) * r).toFixed(2)} ${(-Math.cos(angle * 2 * Math.PI) * r).toFixed(2)}`;

/** SVG path for a ring piece. `inner` and `outer` are distances from the centre. */
export function ring(from: number, to: number, inner: number, outer: number): string {
  if (to - from <= 0 || outer - inner <= 0.01) return "";
  // An SVG arc can't be a full circle, so stop just short of it.
  const end = Math.min(to, from + 0.99999);
  const large = end - from > 0.5 ? 1 : 0;
  return `M${point(from, outer)}A${outer} ${outer} 0 ${large} 1 ${point(end, outer)}L${point(end, inner)}A${inner} ${inner} 0 ${large} 0 ${point(from, inner)}Z`;
}

export const arcPath = (a: Pick<Arc, "from" | "to" | "depth">) =>
  ring(a.from, a.to, radius(a.depth - 1), radius(a.depth));

/** For a folder with deletable things inside: strips along its outer edge, as long as their share. */
export function shares(a: Arc): { safe: string; review: string } {
  const outer = radius(a.depth);
  const span = a.to - a.from;
  const safe = a.from + (span * a.node.safe) / a.node.size;
  const review = safe + (span * a.node.review) / a.node.size;
  return {
    safe: ring(a.from, safe, outer - 7, outer),
    review: ring(safe, Math.min(review, a.to), outer - 7, outer),
  };
}

type Place = Pick<Arc, "from" | "to" | "depth">;

/** Where each arc of `next` was in the old picture, so that opening a folder looks like zooming. */
export function origin(
  old: Arc[],
  oldRoot: string,
  next: Arc[],
  nextRoot: string,
): ((a: Arc) => Place) | null {
  const clamp = (n: number) => Math.min(1, Math.max(0, n));
  const into = old.find((a) => a.key === nextRoot);
  if (into) {
    const span = into.to - into.from;
    return (a) => ({
      from: into.from + a.from * span,
      to: into.from + a.to * span,
      depth: a.depth + into.depth,
    });
  }
  const out = next.find((a) => a.key === oldRoot);
  if (out) {
    const span = out.to - out.from;
    return (a) => ({
      from: clamp((a.from - out.from) / span),
      to: clamp((a.to - out.from) / span),
      depth: Math.max(0, a.depth - out.depth),
    });
  }
  return null;
}

export const KINDS: Record<Kind, string> = {
  apps: "Apps",
  developer: "Developer",
  caches: "Caches and logs",
  media: "Photos, music, video",
  documents: "Documents",
  data: "App data",
  system: "System and other",
};

export const SAFETY: Record<Safety, { label: string; about: string }> = {
  safe: { label: "Safe to delete", about: "The rules rate it 80 or higher." },
  review: { label: "Review first", about: "Probably fine to delete, but check it. Rated 40 to 79." },
  mixed: { label: "Some inside", about: "Holds deletable items. The strip on the edge shows how much." },
  unknown: { label: "Not rated", about: "No rule recognizes it, so only you can tell." },
  protected: { label: "Protected", about: "Personal or important. Needs an extra confirmation." },
  locked: { label: "Can't delete", about: "macOS or AucepsDisk needs it." },
};
