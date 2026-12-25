import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { useCallback, useEffect, useMemo, useState } from "react";
import { act, call, type Mode, type Segment, type Status, stage, useQuery } from "./api";
import { ConfirmDialog } from "./ConfirmDialog";
import { DEPTH, KINDS, SAFETY } from "./chart";
import { DeleteArea } from "./DeleteArea";
import { DragGhost, incoming } from "./drag";
import { FileList } from "./FileList";
import { ago, plural, size, tidy } from "./format";
import { Inspector, quickLook, reveal } from "./Inspector";
import { JobDialog } from "./JobDialog";
import { Panels } from "./Panels";
import { Access, Scanning, Start } from "./Start";
import { SuggestionList } from "./SuggestionList";
import { Sunburst, type View } from "./Sunburst";
import { toast } from "./store";
import { Icon, IconButton, SafetyIcon, Segmented, Toasts } from "./ui";

function useStatus() {
  const [status, setStatus] = useState<Status | null>(null);
  const load = useCallback(async () => {
    const s = await call("status", {});
    if (s.error) toast(s.error);
    setStatus(s);
  }, []);
  useEffect(() => {
    void load();
    const off = listen("changed", load);
    // Coming back from System Settings may have changed the access.
    addEventListener("focus", load);
    return () => {
      void off.then((f) => f());
      removeEventListener("focus", load);
    };
  }, [load]);
  // Nothing announces progress or newly granted access, so look for them.
  const every = status?.progress ? 200 : status && !status.fullDiskAccess ? 1500 : 0;
  useEffect(() => {
    if (!every) return;
    const timer = setInterval(load, every);
    return () => clearInterval(timer);
  }, [every, load]);
  return status;
}

export function App() {
  const status = useStatus();
  const [atStart, setAtStart] = useState(false);
  const [panels, setPanels] = useState(false);
  const [skipAccess, setSkipAccess] = useState(false);

  useEffect(() => {
    const off = getCurrentWebview().onDragDropEvent(({ payload }) => {
      incoming.set(payload.type === "enter" || payload.type === "over");
      if (payload.type === "drop") void stage(payload.paths);
    });
    return () => void off.then((f) => f());
  }, []);
  const scanning = !!status?.progress;
  useEffect(() => {
    if (scanning) setAtStart(false);
  }, [scanning]);

  if (!status) return null;
  const needsAccess = !status.fullDiskAccess && !skipAccess && !status.progress;
  const agent = (
    <button
      type="button"
      className="agent"
      onClick={() => setPanels(true)}
      title="Agent access, Keep list, history"
    >
      <Icon name="agent" /> Agent <i className={status.agentEnabled ? "on" : ""} />
    </button>
  );
  return (
    <>
      {status.progress || !status.scan || atStart || needsAccess ? (
        <>
          <header className="toolbar" data-tauri-drag-region>
            <span className="spacer" data-tauri-drag-region />
            {agent}
          </header>
          {status.progress ? (
            <Scanning status={status} />
          ) : needsAccess ? (
            <Access onSkip={() => setSkipAccess(true)} />
          ) : (
            <Start status={status} onOpen={() => setAtStart(false)} />
          )}
        </>
      ) : (
        <Browser
          key={status.scan.finishedAt}
          status={status}
          scan={status.scan}
          agent={agent}
          onHome={() => setAtStart(true)}
        />
      )}
      {status.job && <JobDialog key={String(status.job.running)} job={status.job} home={status.home} />}
      {panels && <Panels status={status} onClose={() => setPanels(false)} />}
      <DragGhost />
      <Toasts />
    </>
  );
}

interface BrowserProps {
  status: Status;
  scan: NonNullable<Status["scan"]>;
  agent: React.ReactNode;
  onHome: () => void;
}

function Browser({ status, scan, agent, onHome }: BrowserProps) {
  const [path, setPath] = useState(scan.root);
  const [selected, setSelected] = useState<string | null>(null);
  const [view, setView] = useState<View>("kind");
  const [tab, setTab] = useState<"files" | "suggestions">("files");
  const [query, setQuery] = useState("");
  const [search, setSearch] = useState("");
  const [menu, setMenu] = useState<{ item: Segment; x: number; y: number } | null>(null);
  const [mode, setMode] = useState<Mode | null>(null);

  const { revision, home } = status;
  const chart = useQuery("chart", { path, depth: DEPTH }, revision);
  const folder = useQuery("list", { path }, revision);
  const suggestions = useQuery("suggestions", {}, revision);
  const staged = useQuery("staged", {}, revision);
  const found = useQuery("search", search ? { query: search } : null, revision);

  useEffect(() => {
    const timer = setTimeout(() => setSearch(query.trim()), 200);
    return () => clearTimeout(timer);
  }, [query]);

  const crumbs = folder.data?.crumbs ?? [];
  const parent = crumbs.at(-2)?.path;
  const up = parent ? () => go(parent) : undefined;
  const go = (to: string) => {
    setPath(to);
    setSelected(null);
    setQuery("");
    setSearch("");
  };
  const openItem = (s: Segment) => {
    if (!s.path) return s.about && toast(s.about);
    if (s.isDir) return go(s.path);
    setSelected(s.path);
  };
  const stagedPaths = useMemo(() => new Set(staged.data?.items.map((i) => i.path)), [staged.data]);
  const list = {
    view,
    selected,
    staged: stagedPaths,
    onSelect: setSelected,
    onOpen: openItem,
    onLook: quickLook,
    onMenu: (item: Segment, x: number, y: number) => setMenu({ item, x, y }),
  };
  const busy = status.analyzing ? "Wait until the safety check finishes" : null;
  const safeFrees = suggestions.data?.analyzed ? suggestions.data.safeFrees : 0;

  return (
    <>
      <header className="toolbar" data-tauri-drag-region>
        <IconButton icon="drive" label="All drives" onClick={onHome} />
        <nav aria-label="Folder">
          {crumbs.map((c, i) => (
            <button type="button" key={c.path} disabled={i === crumbs.length - 1} onClick={() => go(c.path)}>
              {c.name}
            </button>
          ))}
        </nav>
        <span className="spacer" data-tauri-drag-region />
        <label className="search">
          <Icon name="search" />
          <input
            type="search"
            placeholder="Search"
            aria-label="Search the scan"
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setSelected(null);
            }}
          />
        </label>
        <IconButton
          icon="refresh"
          label={`Scan again. Last scan ${ago(scan.finishedAt)}`}
          onClick={() => act("start_scan", { path: scan.root })}
        />
        {agent}
      </header>
      <div className="body">
        <section className="stage" aria-label="Chart">
          <Segmented
            label="Color the chart by"
            value={view}
            onChange={setView}
            options={[
              ["kind", "By type"],
              ["safety", "By safety"],
            ]}
          />
          {chart.data && (
            <Sunburst root={chart.data} view={view} onOpen={openItem} onUp={up} onMenu={list.onMenu} />
          )}
          <Legend view={view} />
        </section>
        <section className="side">
          <Segmented
            label="Show"
            value={tab}
            onChange={setTab}
            options={[
              ["files", "Files"],
              ["suggestions", `Suggestions${safeFrees > 0 ? `, ${size(safeFrees)} safe` : ""}`],
            ]}
          />
          <div className="scroll" key={search ? "search" : tab + path}>
            {search && found.data ? (
              <>
                <p className="hint">
                  {found.data.length === 100
                    ? "The 100 largest matches"
                    : plural(found.data.length, "match", "matches")}{" "}
                  among folders and files of 1 MB or more
                </p>
                <FileList
                  {...list}
                  entries={found.data}
                  folderOf={(p) => tidy(p.slice(0, p.lastIndexOf("/")) || "/", home)}
                />
              </>
            ) : tab === "files" ? (
              folder.data && <FileList {...list} entries={folder.data.entries} onUp={up} />
            ) : (
              <SuggestionList
                data={suggestions.data}
                home={home}
                analyzing={status.analyzing}
                selected={selected}
                onSelect={setSelected}
              />
            )}
          </div>
          {selected && (
            <Inspector
              key={selected}
              path={selected}
              home={home}
              revision={revision}
              onClose={() => setSelected(null)}
            />
          )}
        </section>
      </div>
      <DeleteArea data={staged.data} home={home} busy={busy} onSelect={setSelected} onDelete={setMode} />
      {menu && <Menu {...menu} onOpen={openItem} onSelect={setSelected} onClose={() => setMenu(null)} />}
      {mode && staged.data && (
        <ConfirmDialog mode={mode} staged={staged.data} home={home} onClose={() => setMode(null)} />
      )}
    </>
  );
}

function Legend({ view }: { view: View }) {
  return (
    <ul className="legend">
      {view === "kind"
        ? Object.entries(KINDS).map(([kind, label]) => (
            <li key={kind}>
              <i className={`swatch k-${kind}`} />
              {label}
            </li>
          ))
        : (["safe", "review", "mixed", "unknown", "protected", "locked"] as const).map((s) => (
            <li key={s} title={SAFETY[s].about}>
              <SafetyIcon safety={s} />
              {SAFETY[s].label}
            </li>
          ))}
    </ul>
  );
}

function Menu(p: {
  item: Segment;
  x: number;
  y: number;
  onOpen: (s: Segment) => void;
  onSelect: (path: string) => void;
  onClose: () => void;
}) {
  const path = p.item.path ?? "";
  useEffect(() => {
    addEventListener("click", p.onClose);
    addEventListener("blur", p.onClose);
    const key = (e: KeyboardEvent) => e.key === "Escape" && p.onClose();
    addEventListener("keydown", key);
    return () => {
      removeEventListener("click", p.onClose);
      removeEventListener("blur", p.onClose);
      removeEventListener("keydown", key);
    };
  }, [p.onClose]);
  const items: [string, () => void][] = [
    ["Add to delete area", () => void stage([path])],
    ["Details", () => p.onSelect(path)],
    ["Quick Look", () => quickLook(path)],
    ["Show in Finder", () => reveal(path)],
  ];
  if (p.item.isDir) items.unshift(["Open", () => p.onOpen(p.item)]);
  return (
    <div
      className="menu"
      role="menu"
      style={{ left: Math.min(p.x, innerWidth - 190), top: Math.min(p.y, innerHeight - 180) }}
    >
      {items.map(([label, run]) => (
        <button type="button" role="menuitem" key={label} onClick={run}>
          {label}
        </button>
      ))}
    </div>
  );
}
