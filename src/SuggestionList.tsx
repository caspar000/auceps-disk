import { useState } from "react";
import { act, type Group, type Suggestions, stage } from "./api";
import { startDrag } from "./drag";
import { ago, differs, plural, size, tidy } from "./format";
import { hovered } from "./store";
import { Icon, IconButton, SafetyIcon, Tail } from "./ui";

interface Props {
  data?: Suggestions;
  home: string;
  analyzing: boolean;
  selected: string | null;
  onSelect: (path: string) => void;
}

export function SuggestionList(p: Props) {
  const groups = p.data?.groups ?? [];
  if (!p.data || p.analyzing || !p.data.analyzed) {
    return (
      <p className="empty">
        <span className="spinner" /> Checking what is safe to delete…
      </p>
    );
  }
  if (!groups.length) return <p className="empty">The rules found nothing to suggest in this scan.</p>;
  const safe = groups.flatMap((g) => g.items).filter((i) => i.band === "safe" && !i.staged);
  return (
    <div className="suggestions">
      <div className="summary">
        <p>
          <strong>{size(p.data.safeFrees)}</strong> is safe to free, and {size(p.data.allFrees)} if you also
          delete what needs a review.
        </p>
        <button type="button" disabled={!safe.length} onClick={() => stage(safe.map((i) => i.path))}>
          {safe.length ? `Add ${plural(safe.length, "safe item")}` : "All safe items added"}
        </button>
      </div>
      {groups.map((g) => (
        <GroupRow key={g.id} group={g} {...p} />
      ))}
    </div>
  );
}

function GroupRow({ group: g, home, selected, onSelect }: Props & { group: Group }) {
  const [open, setOpen] = useState(false);
  const left = g.items.filter((i) => !i.staged).map((i) => i.path);
  // "Installed packages" twelve times says nothing, so lead with the path then.
  const sameLabels = g.items.length > 1 && new Set(g.items.map((i) => i.label)).size <= g.items.length / 2;
  const band = g.items.every((i) => i.band === "safe") ? "safe" : "review";
  return (
    <section className={"group"}>
      <div
        className="group-head"
        onPointerDown={(e) =>
          startDrag(e, { paths: left, label: `${g.title}, ${plural(left.length, "item")}`, bytes: g.frees })
        }
      >
        <button type="button" className="expand" aria-expanded={open} onClick={() => setOpen(!open)}>
          <Icon name="chevron" />
          <SafetyIcon safety={band} />
          <span className="name">
            {g.title}
            <small>
              {plural(g.items.length, "item")}
              {differs(g.listed, g.frees) && `, ${size(g.listed)} listed`}
            </small>
          </span>
          <span className="size" title="Space you get back if you delete the whole group">
            {size(g.frees)}
          </span>
        </button>
        {left.length ? (
          <IconButton
            icon="plus"
            label="Add the whole group to the delete area"
            onClick={() => stage(left)}
          />
        ) : (
          <IconButton
            icon="check"
            label="Take the whole group out of the delete area"
            onClick={() => act("unstage", { paths: g.items.map((i) => i.path) })}
          />
        )}
      </div>
      {open && (
        <>
          <p className="about">{g.about}</p>
          <ul>
            {g.items.map((i) => (
              // biome-ignore lint/a11y/useKeyWithClickEvents: the button inside is reachable by keyboard
              <li
                key={i.path}
                className={`${i.path === selected ? "selected" : ""} ${i.staged ? "staged" : ""}`}
                onPointerEnter={() => hovered.set(i.path)}
                onPointerLeave={() => hovered.set(null)}
                onPointerDown={(e) => startDrag(e, { paths: [i.path], label: i.label, bytes: i.listed })}
                onClick={() => onSelect(i.path)}
              >
                <b className={`score ${i.band}`} title="Safety score, 0 to 100">
                  {i.score}
                </b>
                <button type="button" className="name" title={i.path}>
                  {sameLabels ? <Tail text={tidy(i.path, home)} /> : i.label}
                  <small>
                    {sameLabels ? i.label : tidy(i.path, home)}
                    {i.lastUsed ? `, used ${ago(i.lastUsed)}` : ""}
                  </small>
                </button>
                <span className="size">{size(i.listed)}</span>
                {i.staged ? (
                  <IconButton
                    icon="check"
                    label="Take out of the delete area"
                    onClick={() => act("unstage", { paths: [i.path] })}
                  />
                ) : (
                  <IconButton icon="plus" label="Add to the delete area" onClick={() => stage([i.path])} />
                )}
              </li>
            ))}
          </ul>
        </>
      )}
    </section>
  );
}
