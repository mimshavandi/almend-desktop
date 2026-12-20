import { Check } from "lucide-react";
import type { RefObject } from "react";
import type { SkillRefusal, SkillReview } from "../ipc/types";
import { ConfirmDialog } from "./ConfirmDialog";
import { Dialog } from "./Dialog";
import { Button, ICON, InlineMessage } from "./primitives";

export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / (1024 * 1024)).toFixed(1)} MB`;
}

/**
 * What the person reads before a skill is saved (SkillImport in the Design System): what it
 * does, the tools it may use, every file, where it comes from and the checks it passed.
 * Nothing is saved until Add skill.
 */
export function SkillReviewDialog({
  review,
  source,
  busy,
  onAdd,
  onCancel,
  returnFocusTo,
}: {
  review: SkillReview | null;
  /** "From a folder on this computer", or the zip's or link's own line. */
  source: string;
  busy: boolean;
  onAdd: () => void;
  onCancel: () => void;
  returnFocusTo?: RefObject<HTMLElement | null>;
}) {
  const total = review?.files.reduce((n, f) => n + f.bytes, 0) ?? 0;
  return (
    <Dialog
      open={review !== null}
      onOpenChange={(o) => {
        if (!o && !busy) onCancel();
      }}
      title={review === null ? "" : `Add “${review.name}”?`}
      description="Read this before you add it. Nothing is saved until you choose Add skill."
      {...(returnFocusTo === undefined ? {} : { returnFocusTo })}
      testId="skill-review"
    >
      {review !== null && (
        <>
          <section className="si-sec">
            <h3>What it does</h3>
            <p>
              <strong>{review.name}</strong>
            </p>
            <p>{review.description}</p>
            <details className="si-read">
              <summary>Read its instructions</summary>
              <pre>{review.instructions}</pre>
            </details>
          </section>
          <section className="si-sec">
            <h3>Tools it may use</h3>
            <p>
              {review.tools.length === 0
                ? "No tools"
                : review.tools.map((t, i) => (
                    <span key={t.id}>
                      {i > 0 && ", "}
                      <span title={t.id}>{t.label}</span>
                    </span>
                  ))}
            </p>
            <p className="dn-help">A skill can only limit tools. Every tool still asks for your OK as usual.</p>
          </section>
          <section className="si-sec">
            <h3>
              Files ({review.files.length}, {formatBytes(total)})
            </h3>
            <ul className="si-files">
              {review.files.map((f) => (
                <li key={f.path}>
                  <span>{f.path}</span>
                  <span>{formatBytes(f.bytes)}</span>
                </li>
              ))}
            </ul>
            <p className="dn-help">Only text files. Almend never runs anything in a skill.</p>
          </section>
          <section className="si-sec">
            <h3>Where it comes from</h3>
            <p>{source}</p>
          </section>
          <section className="si-sec">
            <h3>Checks</h3>
            <ul className="si-check">
              {[
                "The SKILL.md header is complete and its name matches the folder",
                "No scripts or programs",
                "Within the size limit",
                "Not the name of a built-in skill",
              ].map((c) => (
                <li key={c}>
                  <Check {...ICON} aria-hidden="true" />
                  {c}
                </li>
              ))}
            </ul>
          </section>
          <div className="dn-dialog-actions">
            <Button variant="secondary" onClick={onCancel} disabled={busy}>
              Cancel
            </Button>
            <Button variant="primary" onClick={onAdd} loading={busy}>
              Add skill
            </Button>
          </div>
        </>
      )}
    </Dialog>
  );
}

/** The title, the cause and what to do, for each way an import can be refused. */
export function refusalText(r: SkillRefusal): { title: string; cause: string; advice: string } {
  switch (r.kind) {
    case "bad_format":
      return {
        title: "This isn't a skill Almend can read",
        cause: r.message,
        advice:
          "Fix it, then import again. Other things that stop an import: no SKILL.md, or a SKILL.md without a name or description at the top.",
      };
    case "programs":
      return {
        title: "This skill contains programs",
        cause: "Skills are instructions only. Almend never runs scripts or programs, so it doesn't import skills that carry them.",
        advice: "Remove these files and try again.",
      };
    case "not_text":
      return {
        title: "This skill has a file that isn't text",
        cause: `“${r.path}” isn't a text file. A skill holds text only.`,
        advice: "Remove it, then try again.",
      };
    case "too_large":
      return {
        title: "This skill is too big",
        cause: `It has ${r.files} files and ${formatBytes(r.bytes)}. The most Almend takes is ${r.max_files} files and ${formatBytes(r.max_bytes)}.`,
        advice: "A skill is a short set of instructions. Remove files it doesn't need, or split it into two skills.",
      };
    case "builtin_name":
      return {
        title: `“${r.name}” is already a built-in skill`,
        cause: "A built-in skill can't be replaced by an imported one with the same name.",
        advice: `Change the name in SKILL.md and the folder name, for example to ${r.name}-team, then import again.`,
      };
  }
}

/** One refusal, in plain words. Nothing was saved. */
export function SkillRefusalDialog({
  refusal,
  onClose,
  onChooseAnother,
  returnFocusTo,
}: {
  refusal: SkillRefusal | null;
  onClose: () => void;
  onChooseAnother: () => void;
  returnFocusTo?: RefObject<HTMLElement | null>;
}) {
  const t = refusal === null ? null : refusalText(refusal);
  return (
    <ConfirmDialog
      open={refusal !== null}
      onOpenChange={(o) => {
        if (!o) onClose();
      }}
      title={t?.title ?? ""}
      confirmLabel="Choose another"
      cancelLabel="Close"
      confirmVariant="primary"
      onConfirm={onChooseAnother}
      {...(returnFocusTo === undefined ? {} : { returnFocusTo })}
    >
      {refusal !== null && t !== null && (
        <>
          <InlineMessage tone="error">{t.cause}</InlineMessage>
          {refusal.kind === "programs" && (
            <ul className="si-files">
              {refusal.files.map((f) => (
                <li key={f.path} className="bad">
                  <span>{f.path}</span>
                  <span>{f.what}</span>
                </li>
              ))}
            </ul>
          )}
          <p>{t.advice}</p>
        </>
      )}
    </ConfirmDialog>
  );
}
