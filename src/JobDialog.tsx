import { act, type Job } from "./api";
import { plural, size, tidy } from "./format";
import { Modal } from "./ui";

const DOING = { trash: "Moving to Trash", permanent: "Deleting", move: "Moving to the other drive" };
const DONE = { trash: "moved to Trash", permanent: "deleted", move: "moved" };

export function JobDialog({ job, home }: { job: Job; home: string }) {
  const failed = job.results.filter((r) => !r.ok);
  const done = job.results.length - failed.length;
  const gained = job.freeAfter - job.freeBefore;
  if (job.running) {
    return (
      <Modal title={DOING[job.mode]}>
        <progress max={job.total} value={job.results.length} />
        <p className="path">{job.current && tidy(job.current, home)}</p>
        <p>
          {job.results.length} of {job.total}
        </p>
      </Modal>
    );
  }
  const close = () => void act("dismiss_job", {});
  return (
    <Modal title={failed.length ? "Finished, with some items left" : "Finished"} onClose={close}>
      <div className="scroll">
        <p>
          <strong>{plural(done, "item")}</strong> {DONE[job.mode]}. The drive has {size(job.freeAfter)} free
          {gained > 1e6 && `, ${size(gained)} more than before`}.
          {job.mode === "trash" && done > 0 && " Empty the Trash in Finder to get the space back."}
        </p>
        {failed.length > 0 && (
          <ul className="checks">
            {failed.map((r) => (
              <li key={r.path}>
                <span className="name">
                  {tidy(r.path, home)}
                  <small className="warn">{r.message}</small>
                </span>
              </li>
            ))}
          </ul>
        )}
      </div>
      <div className="buttons">
        <button type="button" className="primary" onClick={close}>
          Done
        </button>
      </div>
    </Modal>
  );
}
