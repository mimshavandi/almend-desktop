// The line under the card of an artifact that runs code (ADR-0024 Amendment H): what the last
// test of its latest version found, written by the app and never by the model.
import type { ArtifactType } from "../ipc/types";
import { useT } from "../messages/useT";

/** What the last test of an artifact's latest version said. */
export type TestResult = { status: "passed" } | { status: "failed"; first: string };

/** Whether an artifact of this type has anything to run, so a test can say something about it. */
export function runsCode(t: ArtifactType): boolean {
  return t.kind === "html" || t.kind === "react" || t.kind === "svg" || t.kind === "mermaid";
}

/**
 * Which line goes under the card. "untested" is also what shows where the test tool is off. None
 * for a type with nothing to run.
 */
export function resultState(t: ArtifactType, result?: TestResult): "passed" | "failed" | "untested" | null {
  if (!runsCode(t)) return null;
  return result?.status ?? "untested";
}

/** The first error in one line, without its final full stop. */
function firstError(result: TestResult | undefined): string {
  return result?.status === "failed" ? result.first.replace(/\s+/g, " ").trim().replace(/[.!]+$/, "") : "";
}

export function ArtifactResultLine({ type, test }: { type: ArtifactType; test?: TestResult | undefined }) {
  const t = useT("chat");
  const state = resultState(type, test);
  if (state === null) return null;
  return (
    <span className="artifact-card-result" data-testid="artifact-card-result">
      {state === "passed" ? t("artifact-result-passed") : state === "failed" ? t("artifact-result-failed", { first: firstError(test) }) : t("artifact-result-untested")}
    </span>
  );
}
