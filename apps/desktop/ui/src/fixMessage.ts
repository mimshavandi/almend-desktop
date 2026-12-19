// A message the app sent to have the model repair an artifact, as the chat shows it: one line,
// the report folded away. The head is the one `buildFixPrompt` writes (ui/artifact-sandbox/src/fix.ts);
// both tests use the same sample, so a change to one fails the other.

export interface FixMessage {
  artifactId: string;
  version: number;
  /** "a diagram", "an app", … */
  what: string;
  /** Set when the app sent it on its own: the n-th automatic repair of `of`. */
  auto: { n: number; of: number } | null;
  /** The ARTIFACT_REPORT block, as sent. */
  report: string;
}

const HEAD =
  /^Artifact (\S+) \(version (\d+), (a page|an app|a diagram|an image|a document|code)\) reported problems while running\.(?: Automatic repair (\d+) of (\d+)\.)? /;
const BEGIN = "<<<ARTIFACT_REPORT";

/** `null` for any other text. */
export function parseFixMessage(text: string): FixMessage | null {
  const m = HEAD.exec(text);
  const at = text.indexOf(BEGIN);
  if (m === null || at < 0) return null;
  return {
    artifactId: m[1] as string,
    version: Number(m[2]),
    what: m[3] as string,
    auto: m[4] !== undefined && m[5] !== undefined ? { n: Number(m[4]), of: Number(m[5]) } : null,
    report: text.slice(at),
  };
}
