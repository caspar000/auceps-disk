import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { act, type Status, useQuery, type Volume } from "./api";
import { ago, count, percent, size, tidy } from "./format";
import { Icon } from "./ui";

export function Start({ status, onOpen }: { status: Status; onOpen: () => void }) {
  const { data: volumes = [] } = useQuery("volumes", {}, status.revision);
  const scan = status.scan;
  const scanned = (v: Volume) => scan?.scanRoot === v.path;
  const start = (path: string) => act("start_scan", { path });
  return (
    <main className="start">
      {!status.fullDiskAccess && (
        <div className="banner">
          <Icon name="shield" />
          <p>
            <strong>Give AucepsDisk Full Disk Access.</strong> Without it macOS hides folders such as Mail,
            Safari and other apps' data, and asks about your folders one by one. Switch AucepsDisk on, then
            reopen it.
          </p>
          <button type="button" onClick={() => invoke("open_privacy_settings")}>
            Open settings
          </button>
        </div>
      )}
      <h1>Drives</h1>
      <ul className="drives">
        {volumes.map((v) => {
          const used = v.total - v.free;
          return (
            <li key={v.path}>
              <Icon name="drive" />
              <div>
                <strong>{v.name}</strong>
                <span className="meter" role="img" aria-label={`${percent(used, v.total)} used`}>
                  <i style={{ width: percent(used, v.total) }} />
                </span>
                <small>
                  {size(v.free)} free of {size(v.total)}
                  {v.purgeable > 1e9 &&
                    `. macOS can clear another ${size(v.purgeable)} by itself when needed`}
                  {scan && scanned(v) && `. Scanned ${ago(scan.finishedAt)}`}
                  {v.readOnly && ". Read only"}
                </small>
              </div>
              {scanned(v) && (
                <button type="button" onClick={onOpen}>
                  Open last scan
                </button>
              )}
              <button type="button" className="primary" onClick={() => start(v.startup ? "/" : v.path)}>
                {scanned(v) ? "Scan again" : "Scan"}
              </button>
            </li>
          );
        })}
      </ul>
      <div className="more">
        <button
          type="button"
          onClick={async () => {
            const picked = await open({ directory: true });
            if (picked) void start(picked);
          }}
        >
          Scan a folder…
        </button>
        {scan && !volumes.some(scanned) && (
          <button type="button" onClick={onOpen}>
            Open the last scan of {scan.name}
          </button>
        )}
      </div>
    </main>
  );
}

export function Scanning({ status }: { status: Status }) {
  const { data: volumes = [] } = useQuery("volumes", {}, 0);
  const p = status.progress;
  if (!p) return null;
  const volume = volumes.find((v) => v.path === p.root);
  return (
    <main className="scanning">
      <strong className="big">{size(p.bytes)}</strong>
      <p>
        {count(p.files)} files in {volume?.name ?? tidy(p.root, status.home)}
      </p>
      {volume ? <progress max={volume.used} value={Math.min(p.bytes, volume.used * 0.99)} /> : <progress />}
      <p className="path">{tidy(p.current.replace(/^\/System\/Volumes\/Data(?=\/)/, ""), status.home)}</p>
      <button type="button" onClick={() => act("cancel_scan", {})}>
        Stop
      </button>
    </main>
  );
}
