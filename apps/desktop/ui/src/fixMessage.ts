// A message the app sent to have the model repair an artifact, as the chat shows it: one line,
// the report folded away. The head is the one `buildFixPrompt` writes (ui/artifact-sandbox/src/fix.ts);
// both tests use the same sample, so a change to one fails the other.

export interface FixMessage {
  artifactId: string;
  version: number;
  /** What the artifact is. */
  kind: FixKind;
  /** Set when the app sent it on its own: the n-th automatic repair of `of`. */
  auto: { n: number; of: number } | null;
  /** The ARTIFACT_REPORT block, as sent. */
  report: string;
}

export type FixKind = "page" | "app" | "diagram" | "image" | "document" | "code";

/** How the prompt names each kind, which is how the stored message says it. */
const KINDS: Record<string, FixKind> = {
  "a page": "page",
  "an app": "app",
  "a diagram": "diagram",
  "an image": "image",
  "a document": "document",
  code: "code",
};

const HEAD =
  /^Artifact (\S+) \(version (\d+), (a page|an app|a diagram|an image|a document|code)\) reported problems while running\.(?: Automatic repair (\d+) of (\d+)\.)? /;
const BEGIN = "<<<ARTIFACT_REPORT";
const END = "ARTIFACT_REPORT>>>";

/**
 * `null` for any other text. This reads the shape; the chat also requires that the artifact it
 * names is one of this chat's before it shows the row, so a message the person typed about no
 * artifact of theirs stays as written.
 */
export function parseFixMessage(text: string): FixMessage | null {
  const m = HEAD.exec(text);
  const at = text.indexOf(BEGIN);
  // The report closes the message, as the app writes it, and nothing follows it.
  if (m === null || at < 0 || !text.endsWith(END)) return null;
  return {
    artifactId: m[1] as string,
    version: Number(m[2]),
    kind: KINDS[m[3] as string] as FixKind,
    auto: m[4] !== undefined && m[5] !== undefined ? { n: Number(m[4]), of: Number(m[5]) } : null,
    report: text.slice(at),
  };
}
