import { invoke } from "@tauri-apps/api/core";
import { useState } from "react";
import { act, stage, useQuery } from "./api";
import { KINDS, SAFETY } from "./chart";
import { ago, differs, plural, size, tidy } from "./format";
import { toast } from "./store";
import { Icon, IconButton, SafetyIcon } from "./ui";

export const quickLook = (path: string) => void invoke("quick_look", { path }).catch((e) => toast(String(e)));
export const reveal = (path: string) => void invoke("reveal", { path }).catch((e) => toast(String(e)));

const VERDICTS = {
  delete: "thinks you can delete this",
  keep: "would keep this",
  ask: "isn't sure about this",
};

export function Inspector(p: { path: string; home: string; revision: number; onClose: () => void }) {
  const { data: item, error } = useQuery("item", { path: p.path }, p.revision);
  const [reason, setReason] = useState<string | null>(null);
  if (error) return <aside className="inspector empty">{error}</aside>;
  if (!item) return null;
  const rule = item.rule;
  return (
    <aside className="inspector" aria-label="Details">
      <header>
        <h3 title={item.path}>{item.name}</h3>
        <IconButton icon="close" label="Close details" onClick={p.onClose} />
      </header>
      <p className="path">{tidy(item.path, p.home)}</p>
      <p className="figures">
        <strong>{size(item.listed)}</strong>
        {differs(item.listed, item.frees) && (
          <span title="The rest is shared with copies elsewhere on the drive, so it stays until those go too.">
            Deleting it frees {size(item.frees)}
          </span>
        )}
      </p>

      <div className="verdict">
        <SafetyIcon safety={item.safety} />
        <div>
          <strong>
            {rule && rule.label !== item.name
              ? `${rule.label}. ${SAFETY[item.safety].label}`
              : SAFETY[item.safety].label}
          </strong>
          <span>{item.locked ?? item.protected ?? (rule ? rule.restore : SAFETY[item.safety].about)}</span>
        </div>
        {rule && (
          <b className="score" title="Safety score from fixed rules, 0 to 100">
            {rule.score}
          </b>
        )}
      </div>
      {rule && (
        <ul className="evidence">
          {rule.evidence.map((e) => (
            <li key={e.text}>
              <span>{e.text}</span>
              <b className={e.points < 0 ? "minus" : ""}>{e.points > 0 ? `+${e.points}` : e.points}</b>
            </li>
          ))}
        </ul>
      )}
      {item.inUse && (
        <p className="note warn">
          <Icon name="alert" /> In use by {item.inUse}
        </p>
      )}
      {item.opinion && (
        <div className="note">
          <Icon name="agent" />
          <span>
            <strong>
              {item.opinion.agent} {VERDICTS[item.opinion.verdict]}
            </strong>{" "}
            ({item.opinion.confidence} confidence). {item.opinion.reason}
          </span>
        </div>
      )}
      {item.keep && (
        <p className="note">
          <Icon name="bookmark" />
          <span>
            On your Keep list{item.keep.path !== item.path && ` through ${tidy(item.keep.path, p.home)}`}.{" "}
            {item.keep.reason}
          </span>
        </p>
      )}
      <dl>
        {item.isDir && <Row name="Holds" value={plural(item.files, "file")} />}
        {item.kind && <Row name="Type" value={KINDS[item.kind]} />}
        {item.newest && <Row name="Newest change" value={ago(item.newest)} />}
        {item.lastOpened && <Row name="Last opened" value={item.lastOpened} />}
      </dl>

      {reason === null ? (
        <div className="actions">
          {!item.locked && (
            <button type="button" disabled={item.staged} onClick={() => stage([item.path])}>
              {item.staged ? "In the delete area" : "Add to delete area"}
            </button>
          )}
          <button type="button" onClick={() => quickLook(item.path)}>
            Quick Look
          </button>
          <button type="button" onClick={() => reveal(item.path)}>
            Show in Finder
          </button>
          {item.keep?.path === item.path ? (
            <button type="button" onClick={() => act("unkeep", { path: item.path })}>
              Stop keeping
            </button>
          ) : (
            <button type="button" onClick={() => setReason("")}>
              Keep…
            </button>
          )}
        </div>
      ) : (
        <form
          className="actions"
          onSubmit={(e) => {
            e.preventDefault();
            void act("keep", { path: item.path, reason });
            setReason(null);
          }}
        >
          <input
            // biome-ignore lint/a11y/noAutofocus: the user just asked to type here
            autoFocus
            placeholder="Why keep it? The agent sees this too"
            value={reason}
            onChange={(e) => setReason(e.target.value)}
            onKeyDown={(e) => e.key === "Escape" && setReason(null)}
          />
          <button type="submit" className="primary">
            Keep
          </button>
        </form>
      )}
    </aside>
  );
}

const Row = ({ name, value }: { name: string; value: string }) => (
  <div>
    <dt>{name}</dt>
    <dd>{value}</dd>
  </div>
);
