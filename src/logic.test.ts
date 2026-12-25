import { describe, expect, it } from "vitest";
import type { ChartNode } from "./api";
import { arcPath, layout, origin, shares } from "./chart";
import { ago, differs, percent, size, tidy } from "./format";

const node = (path: string, bytes: number, children: ChartNode[] = []): ChartNode => ({
  path,
  name: path,
  size: bytes,
  isDir: true,
  files: 1,
  kind: "developer",
  safety: "unknown",
  safe: 0,
  review: 0,
  children,
});

describe("format", () => {
  it("writes sizes the way Finder does", () => {
    expect(
      [0, 12, 1500, 999_600, 2_500_000, 1_234_000_000, 45_600_000_000, 494_000_000_000].map(size),
    ).toEqual(["0 KB", "1 KB", "2 KB", "1.0 MB", "2.5 MB", "1.23 GB", "45.6 GB", "494 GB"]);
  });
  it("shortens home but not a similar folder", () => {
    expect(tidy("/Users/me/a", "/Users/me")).toBe("~/a");
    expect(tidy("/Users/me2/a", "/Users/me")).toBe("/Users/me2/a");
  });
  it("describes time and shares", () => {
    expect(ago(0, 86400 * 45)).toBe("45 days ago");
    expect(ago(0, 3600)).toBe("1 hour ago");
    expect(percent(1, 100_000)).toBe("<0.1%");
  });
  it("mentions freed space only when it matters", () => {
    expect(differs(1e9, 0.999e9)).toBe(false);
    expect(differs(1e9, 0)).toBe(true);
  });
});

describe("chart", () => {
  const b = node("/b", 40, [node("/b/x", 30), node("/b/y", 10)]);
  const root = node("/", 100, [node("/a", 50), b]);

  it("gives each item its share and keeps children inside their parent", () => {
    const arcs = layout(root);
    const at = (key: string) => arcs.find((a) => a.key === key);
    expect(at("/a")).toMatchObject({ from: 0, to: 0.5, depth: 1 });
    expect(at("/b")?.to).toBeCloseTo(0.9);
    expect(at("/b/y")).toMatchObject({ depth: 2 });
    expect(at("/b/y")?.to).toBeCloseTo(0.9);
  });

  it("starts an opened folder where it was, and reverses that when going up", () => {
    const [outer, inner] = [layout(root), layout(b)];
    const x = inner.find((a) => a.key === "/b/x");
    const into = origin(outer, "/", inner, "/b");
    expect(x && into?.(x)).toMatchObject({ from: 0.5, depth: 2 });
    const back = origin(inner, "/b", outer, "/");
    const same = outer.find((a) => a.key === "/b/x");
    const place = same && back?.(same);
    expect(place?.from).toBeCloseTo(0);
    expect(place?.to).toBeCloseTo(0.75);
    expect(place?.depth).toBe(1);
  });

  it("draws a full circle and skips empty strips", () => {
    expect(arcPath({ from: 0, to: 1, depth: 1 })).not.toContain("NaN");
    const [a] = layout(node("/", 10, [{ ...node("/m", 10), safe: 5 }]));
    expect(a && shares(a).safe).not.toBe("");
    expect(a && shares(a).review).toBe("");
  });
});
