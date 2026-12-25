import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { act, type Status, useQuery } from "./api";
import { ago, plural, size, tidy } from "./format";
import { toast } from "./store";
import { Icon, IconButton, Modal, Segmented } from "./ui";

type Tab = "agent" | "keep" | "history";

/** Agent access, the Keep list and past deletions. */
export function Panels({ status, onClose }: { status: Status; onClose: () => void }) {
  const [tab, setTab] = useState<Tab>("agent");
  return (
    <Modal title="Agent and lists" onClose={onClose} wide>
      <Segmented
        label="Section"
        value={tab}
        onChange={setTab}
        options={[
          ["agent", "Agent"],
          ["keep", "Keep list"],
          ["history", "Deleted items"],
        ]}
      />
      <div className="scroll">
        {tab === "agent" && <Agent status={status} />}
        {tab === "keep" && <KeepList status={status} />}
        {tab === "history" && <History status={status} />}
      </div>
    </Modal>
  );
}

function Agent({ status }: { status: Status }) {
  const [helper, setHelper] = useState<string | null>(null);
  useEffect(() => void invoke<string | null>("helper_path").then(setHelper), []);
  const command = helper && `claude mcp add --scope user aucepsdisk -- "${helper}"`;
  return (
    <>
      <label className="switch">
        <input
          type="checkbox"
          checked={status.agentEnabled}
          onChange={(e) => act("set_agent", { enabled: e.target.checked })}
        />
        <span>
          <strong>Let an AI agent read the scan and fill the delete area</strong>
          <small>
            It can't delete anything. It can read the first 4 KB of common text files outside private folders,
            and each read appears below. Your agent's provider sees the file names and text it asks for.
          </small>
        </span>
      </label>
      {command && (
        <>
          <h3>Connect Claude Code</h3>
          <p>Run this once in Terminal. AucepsDisk has to be open while the agent works.</p>
          <div className="command">
            <code>{command}</code>
            <button
              type="button"
              onClick={() => navigator.clipboard.writeText(command).then(() => toast("Copied"))}
            >
              Copy
            </button>
          </div>
        </>
      )}
      <h3>Activity since the app opened</h3>
      {status.agentEvents.length ? (
        <ul className="checks newest-first">
          {status.agentEvents.map((e, i) => (
            <li key={i}>
              <span className="name">
                {e.text}
                <small>
                  {e.agent}, {ago(e.time)}
                </small>
              </span>
            </li>
          ))}
        </ul>
      ) : (
        <p className="empty">No agent has done anything yet.</p>
      )}
    </>
  );
}

function KeepList({ status }: { status: Status }) {
  const { data = [] } = useQuery("keeps", {}, status.revision);
  if (!data.length)
    return (
      <p className="empty">
        Nothing here yet. Select an item and choose Keep to never see it suggested again.
      </p>
    );
  return (
    <ul className="checks">
      {data.map((k) => (
        <li key={k.path}>
          <Icon name="bookmark" />
          <span className="name">
            {tidy(k.path, status.home)}
            {k.reason && <small>{k.reason}</small>}
          </span>
          <IconButton
            icon="close"
            label="Remove from the list"
            onClick={() => act("unkeep", { path: k.path })}
          />
        </li>
      ))}
    </ul>
  );
}

function History({ status }: { status: Status }) {
  const { data = [] } = useQuery("history", {}, status.revision);
  if (!data.length) return <p className="empty">You haven't deleted anything with AucepsDisk yet.</p>;
  const how = { trash: "To Trash", permanent: "Deleted", move: "Moved to a drive" };
  return (
    <>
      <p>
        {plural(data.length, "item")}, newest first
        {data.length === 500 && ". Older ones are in history.jsonl"}.
      </p>
      <ul className="checks">
        {data.map((h) => (
          <li key={`${h.time}${h.path}`}>
            <span className="name">
              {tidy(h.path, status.home)}
              <small>
                {how[h.mode]} {ago(h.time)}, added by {h.addedBy}
                {h.reason && `. ${h.reason}`}
              </small>
            </span>
            <span className="size">{size(h.size)}</span>
          </li>
        ))}
      </ul>
    </>
  );
}
