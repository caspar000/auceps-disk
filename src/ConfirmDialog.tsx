import { open } from "@tauri-apps/plugin-dialog";
import { useEffect, useState } from "react";
import { act, type Check, call, type Mode, type Staged } from "./api";
import { plural, size, tidy } from "./format";
import { Icon, Modal } from "./ui";

const TITLES: Record<Mode, string> = {
  trash: "Move to Trash",
  permanent: "Delete permanently",
  move: "Move to another drive",
};

export function ConfirmDialog(p: { mode: Mode; staged: Staged; home: string; onClose: () => void }) {
  const [checks, setChecks] = useState<Check[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [agreed, setAgreed] = useState<Set<string>>(new Set());
  const [destination, setDestination] = useState<string | null>(null);

  useEffect(() => {
    call("review", {}).then(setChecks, (e) => setError(String(e)));
  }, []);

  if (error || !checks) {
    return (
      <Modal title={TITLES[p.mode]} onClose={p.onClose}>
        <p className="empty">{error ?? "Checking each item one last time…"}</p>
      </Modal>
    );
  }

  const blocked = (c: Check) =>
    c.locked ??
    (c.admin && p.mode !== "permanent" ? "Needs an admin password. Use Delete permanently" : null);
  const included = checks.filter((c) => !blocked(c) && (c.warnings.length === 0 || agreed.has(c.path)));
  const flagged = checks.filter((c) => !blocked(c) && c.warnings.length > 0);
  const left = checks.filter((c) => blocked(c));
  const plain = checks.filter((c) => !blocked(c) && !c.warnings.length && !c.admin);
  const admin = checks.filter((c) => !blocked(c) && !c.warnings.length && c.admin);
  const agent = new Map(p.staged.items.filter((i) => i.agent).map((i) => [i.path, i.agent]));
  const sizes = new Map(p.staged.items.map((i) => [i.path, i.listed]));
  const all = included.length === p.staged.items.length;

  const row = (c: Check) => (
    <li key={c.path}>
      <span className="name">
        {tidy(c.path, p.home)}
        {(agent.has(c.path) || c.note) && (
          <small>
            {[agent.has(c.path) && `Added by ${agent.get(c.path)}`, c.note].filter(Boolean).join(". ")}
          </small>
        )}
      </span>
      <span className="size">{size(sizes.get(c.path) ?? c.listed)}</span>
    </li>
  );

  const go = async () => {
    const items = included.map((c) => ({ path: c.path, accepted: c.warnings.map((w) => w.code) }));
    if (await act("delete", { mode: p.mode, items, destination: destination ?? undefined })) p.onClose();
  };
  const listed = included.reduce((n, c) => n + (sizes.get(c.path) ?? c.listed), 0);
  const n = plural(included.length, "item");

  return (
    <Modal title={TITLES[p.mode]} onClose={p.onClose} wide>
      <div className="scroll">
        <p>
          {p.mode === "trash" &&
            `You can put items back from the Trash. Emptying it frees ${all ? size(p.staged.frees) : "the space"}.`}
          {p.mode === "permanent" && "This can't be undone."}
          {p.mode === "move" &&
            "Each file is copied and compared with the original. The original goes only if every byte matches."}{" "}
          {p.mode !== "trash" && all && `This frees ${size(p.staged.frees)}.`}
        </p>
        {p.mode === "move" && (
          <p className="destination">
            <button
              type="button"
              onClick={async () => {
                const picked = await open({ directory: true, defaultPath: "/Volumes" });
                if (picked) setDestination(picked);
              }}
            >
              Choose folder…
            </button>
            <span>{destination ?? "Pick a folder on another drive."}</span>
          </p>
        )}
        {flagged.length > 0 && (
          <>
            <h3 className="warn">
              <Icon name="alert" /> Tick the ones you still want to include
            </h3>
            <ul className="checks">
              {flagged.map((c) => (
                <li key={c.path}>
                  <label>
                    <input
                      type="checkbox"
                      checked={agreed.has(c.path)}
                      onChange={(e) => {
                        const next = new Set(agreed);
                        if (e.target.checked) next.add(c.path);
                        else next.delete(c.path);
                        setAgreed(next);
                      }}
                    />
                    <span className="name">
                      {tidy(c.path, p.home)}
                      {c.warnings.map((w) => (
                        <small key={w.code} className="warn">
                          {w.text}
                        </small>
                      ))}
                      {c.admin && <small>Needs your admin password</small>}
                    </span>
                  </label>
                  <span className="size">{size(sizes.get(c.path) ?? c.listed)}</span>
                </li>
              ))}
            </ul>
          </>
        )}
        {admin.length > 0 && (
          <>
            <h3>
              <Icon name="lock" /> These need your admin password
            </h3>
            <ul className="checks">{admin.map(row)}</ul>
          </>
        )}
        {plain.length > 0 && <ul className="checks">{plain.map(row)}</ul>}
        {left.length > 0 && (
          <>
            <h3>These will stay</h3>
            <ul className="checks">
              {left.map((c) => (
                <li key={c.path}>
                  <span className="name">
                    {tidy(c.path, p.home)}
                    <small>{blocked(c)}</small>
                  </span>
                </li>
              ))}
            </ul>
          </>
        )}
      </div>
      <div className="buttons">
        <span className="sum">{included.length > 0 && `${n}, ${size(listed)} listed`}</span>
        <button type="button" onClick={p.onClose}>
          Cancel
        </button>
        <button
          type="button"
          className={p.mode === "permanent" ? "danger solid" : "primary"}
          disabled={!included.length || (p.mode === "move" && !destination)}
          onClick={go}
        >
          {p.mode === "trash" ? `Move ${n} to Trash` : p.mode === "move" ? `Move ${n}` : `Delete ${n}`}
        </button>
      </div>
    </Modal>
  );
}
