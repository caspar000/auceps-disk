import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { useEffect, useState } from "react";
import { act, type Status, useQuery, type Volume } from "./api";
import { ago, count, percent, size, tidy } from "./format";
import { toast } from "./store";
import { Icon } from "./ui";

export function Start({ status, onOpen }: { status: Status; onOpen: () => void }) {
  const { data: volumes = [] } = useQuery("volumes", {}, status.revision);
  const scan = status.scan;
  const scanned = (v: Volume) => scan?.scanRoot === v.path;
  const start = (path: string) => act("start_scan", { path });
  return (
    <main className="start">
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

/** Shown before anything else, because a scan without this access asks about one folder after another. */
export function Access({ onSkip }: { onSkip: () => void }) {
  const [asked, setAsked] = useState(false);
  const [byHand, setByHand] = useState(true);
  useEffect(() => void invoke<boolean>("must_add_by_hand").then(setByHand), []);
  const run = (command: string) => invoke(command).catch((e) => toast(String(e)));
  return (
    <main className="access">
      <Icon name="shield" />
      <h1>Allow Full Disk Access</h1>
      <p>
        Allow it once and macOS won't ask about Desktop, Documents, Downloads and other folders one by one.
        Apple shows strong warnings for every app that reads the whole disk.
      </p>
      <ol>
        <li>
          Click Open settings, then <strong>Full Disk Access</strong> if you see the whole Privacy &amp;
          Security page.
        </li>
        {byHand ? (
          <>
            <li>
              Click <strong>+</strong> and pick AucepsDisk in Applications.
            </li>
            <li>
              Choose <strong>Bypass System Protections</strong>. "Choose Folders" gives only part of the
              access.
            </li>
            <li>
              Click OK for each kind of data, then <strong>Turn On Full Disk Access</strong> and enter your
              password.
            </li>
          </>
        ) : (
          <li>Switch on AucepsDisk and confirm with your password or Touch ID.</li>
        )}
        <li>If macOS offers to quit and reopen AucepsDisk, accept.</li>
      </ol>
      <div className="more">
        <button
          type="button"
          className="primary"
          onClick={() => {
            setAsked(true);
            void run("open_access_settings");
          }}
        >
          Open settings
        </button>
        {asked && (
          <button type="button" onClick={() => run("reopen")}>
            I turned it on, reopen
          </button>
        )}
      </div>
      <button type="button" className="quiet" onClick={onSkip}>
        Continue without it. macOS will ask folder by folder
      </button>
    </main>
  );
}
