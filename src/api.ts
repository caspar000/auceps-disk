import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { toast } from "./store";

export type Kind = "apps" | "data" | "developer" | "caches" | "media" | "documents" | "system";
export type Safety = "safe" | "review" | "unknown" | "mixed" | "protected" | "locked";
export type Band = "safe" | "review" | "unknown";
export type Mode = "trash" | "permanent" | "move";

export interface Segment {
  /** Missing for merged small items and space that can't be browsed. */
  path: string | null;
  name: string;
  size: number;
  isDir: boolean;
  files: number;
  kind: Kind;
  safety: Safety;
  /** Bytes inside that the rules rate safe, and that need a review. */
  safe: number;
  review: number;
  about?: string;
}
export interface ChartNode extends Segment {
  children: ChartNode[];
}
export interface Folder {
  path: string;
  crumbs: { path: string; name: string }[];
  size: number;
  entries: Segment[];
}
export interface Volume {
  name: string;
  path: string;
  total: number;
  free: number;
  purgeable: number;
  used: number;
  startup: boolean;
  readOnly: boolean;
  format: string;
}
export interface Job {
  mode: Mode;
  running: boolean;
  total: number;
  current: string | null;
  results: { path: string; ok: boolean; message: string | null }[];
  freeBefore: number;
  freeAfter: number;
}
export interface Status {
  revision: number;
  home: string;
  progress: { root: string; files: number; bytes: number; current: string } | null;
  analyzing: boolean;
  scan: {
    root: string;
    scanRoot: string;
    name: string;
    finishedAt: number;
    files: number;
    unreadable: number;
    listed: number;
    unique: number;
    analyzed: boolean;
  } | null;
  job: Job | null;
  fullDiskAccess: boolean;
  agentEnabled: boolean;
  agentEvents: { time: number; agent: string; text: string }[];
  error: string | null;
}
export interface Suggestion {
  path: string;
  label: string;
  listed: number;
  score: number;
  band: Band;
  lastUsed: number | null;
  restore: string;
  staged: boolean;
}
export interface Group {
  id: string;
  title: string;
  about: string;
  listed: number;
  frees: number;
  items: Suggestion[];
}
export interface Suggestions {
  analyzed: boolean;
  groups: Group[];
  safeFrees: number;
  allFrees: number;
}
export interface StagedItem {
  path: string;
  name: string;
  listed: number;
  agent: string | null;
  reason: string | null;
  confidence: string | null;
  score?: number | null;
  safety?: Safety;
}
export interface Staged {
  items: StagedItem[];
  listed: number;
  frees: number;
  offer: { label: string; frees: number; paths: string[] } | null;
}
export interface Check {
  path: string;
  listed: number;
  locked: string | null;
  warnings: { code: string; text: string }[];
  note: string | null;
  admin: boolean;
}
export interface Item {
  path: string;
  name: string;
  listed: number;
  frees: number;
  isDir: boolean;
  files: number;
  newest: number | null;
  lastOpened: string | null;
  kind: Kind | null;
  safety: Safety;
  rule: {
    label: string;
    score: number;
    band: Band;
    restore: string;
    evidence: { text: string; points: number }[];
  } | null;
  inUse: string | null;
  protected: string | null;
  locked: string | null;
  keep: Keep | null;
  opinion: { agent: string; verdict: "delete" | "keep" | "ask"; confidence: string; reason: string } | null;
  staged: boolean;
}
export interface Keep {
  path: string;
  reason: string;
}
export interface HistoryEntry {
  time: number;
  path: string;
  size: number;
  mode: Mode;
  addedBy: string;
  reason: string | null;
}

interface Methods {
  status: [Record<string, never>, Status];
  volumes: [Record<string, never>, Volume[]];
  start_scan: [{ path: string }, unknown];
  cancel_scan: [Record<string, never>, unknown];
  chart: [{ path: string; depth: number }, ChartNode];
  list: [{ path: string }, Folder];
  item: [{ path: string }, Item];
  search: [{ query: string }, Segment[]];
  suggestions: [Record<string, never>, Suggestions];
  staged: [Record<string, never>, Staged];
  stage: [{ paths: string[] }, { added: number; refused: string[] }];
  unstage: [{ paths: string[] }, unknown];
  review: [Record<string, never>, Check[]];
  delete: [{ mode: Mode; items: { path: string; accepted: string[] }[]; destination?: string }, unknown];
  dismiss_job: [Record<string, never>, unknown];
  history: [Record<string, never>, HistoryEntry[]];
  keeps: [Record<string, never>, Keep[]];
  keep: [{ path: string; reason: string }, unknown];
  unkeep: [{ path: string }, unknown];
  set_agent: [{ enabled: boolean }, unknown];
}
export type Method = keyof Methods;

export function call<M extends Method>(method: M, params: Methods[M][0]): Promise<Methods[M][1]> {
  return invoke("call", { method, params });
}

/** Runs an action and shows a message if it fails. */
export async function act<M extends Method>(method: M, params: Methods[M][0]): Promise<Methods[M][1] | null> {
  try {
    return await call(method, params);
  } catch (e) {
    toast(String(e));
    return null;
  }
}

export async function stage(paths: string[]) {
  const r = await act("stage", { paths });
  if (!r?.refused.length) return;
  const more = r.refused.length - 1;
  toast(`Not added. ${r.refused[0]}${more ? `, and ${more} more` : ""}`);
}

/** Loads data and loads it again whenever `revision` changes. Keeps the old data meanwhile. */
export function useQuery<M extends Method>(method: M, params: Methods[M][0] | null, revision: number) {
  const [state, setState] = useState<{ data?: Methods[M][1]; error?: string }>({});
  const key = JSON.stringify(params);
  const latest = useRef(0);
  useEffect(() => {
    const id = ++latest.current;
    const parsed = JSON.parse(key) as Methods[M][0] | null;
    if (!parsed) return setState({});
    call(method, parsed).then(
      (data) => id === latest.current && setState({ data }),
      (e) => id === latest.current && setState({ error: String(e) }),
    );
  }, [method, key, revision]);
  return state;
}
