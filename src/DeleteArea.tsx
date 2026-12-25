import { useState } from "react";
import { act, type Mode, type Staged, stage } from "./api";
import { dragging, incoming } from "./drag";
import { differs, plural, size, tidy } from "./format";
import { Icon, IconButton, SafetyIcon, Tail } from "./ui";

interface Props {
  data?: Staged;
  home: string;
  busy: string | null;
  onSelect: (path: string) => void;
  onDelete: (mode: Mode) => void;
}

export function DeleteArea({ data, home, busy, onSelect, onDelete }: Props) {
  const [open, setOpen] = useState(false);
  const drag = dragging.use();
  const fromFinder = incoming.use();
  const items = data?.items ?? [];
  const state = drag?.over ? "over" : drag || fromFinder ? "ready" : "";
  const byAgent = items.filter((i) => i.agent).length;
  const off = !items.length || !!busy;
  return (
    <footer className={`delete-area ${state}`} data-drop>
      {open && items.length > 0 && (
        <ul>
          {items.map((i) => (
            // biome-ignore lint/a11y/useKeyWithClickEvents: the button inside is reachable by keyboard
            <li key={i.path} onClick={() => onSelect(i.path)}>
              {i.safety && <SafetyIcon safety={i.safety} />}
              <button type="button" className="name" title={i.path}>
                <Tail text={tidy(i.path, home)} />
                {i.agent && (
                  <small>
                    <Icon name="agent" /> {i.agent}, {i.confidence} confidence. {i.reason}
                  </small>
                )}
              </button>
              <span className="size">{size(i.listed)}</span>
              <IconButton
                icon="close"
                label="Take out of the delete area"
                onClick={() => act("unstage", { paths: [i.path] })}
              />
            </li>
          ))}
        </ul>
      )}
      {data?.offer && (
        <p className="offer">
          <span>
            These share space with {data.offer.label}. Deleting both frees{" "}
            <strong>{size(data.offer.frees)}</strong> instead of {size(data.frees)}.
          </span>
          <button type="button" onClick={() => data.offer && stage(data.offer.paths)}>
            Add {data.offer.label}
          </button>
        </p>
      )}
      <div className="dock">
        <span className="can">
          <Icon name="trash" />
        </span>
        {items.length ? (
          <>
            <button type="button" className="totals" aria-expanded={open} onClick={() => setOpen(!open)}>
              <strong>
                Frees {size(data?.frees ?? 0)} <Icon name="chevron" />
              </strong>
              <span>
                {plural(items.length, "item")}
                {data && differs(data.listed, data.frees) && `, ${size(data.listed)} listed`}
                {byAgent > 0 && `, ${byAgent} added by an agent`}
              </span>
            </button>
            <button
              type="button"
              className="quiet"
              onClick={() => act("unstage", { paths: items.map((i) => i.path) })}
            >
              Clear
            </button>
          </>
        ) : (
          <p className="totals">
            <strong>Delete area</strong>
            <span>Drag files, folders or suggestions here. Nothing goes until you confirm.</span>
          </p>
        )}
        <div className="buttons" title={busy ?? undefined}>
          <button type="button" disabled={off} onClick={() => onDelete("move")}>
            Move to drive…
          </button>
          <button type="button" disabled={off} onClick={() => onDelete("trash")}>
            Move to Trash…
          </button>
          <button type="button" className="danger" disabled={off} onClick={() => onDelete("permanent")}>
            Delete permanently…
          </button>
        </div>
      </div>
    </footer>
  );
}
