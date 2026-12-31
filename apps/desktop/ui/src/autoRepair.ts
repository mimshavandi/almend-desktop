// The app repairing an artifact's error on its own (a model's first diagram often fails the same
// way again and again): a bounded loop with two stops, so it never spins and never repeats
// itself. After a stop the person has the error bar and "Ask to fix", as before.

/** Automatic repairs of one artifact before the app stops and leaves it to the person. */
export const MAX_AUTO_REPAIRS = 2;
/** Automatic repairs across all artifacts between two messages of the person's own. */
export const MAX_AUTO_REPAIRS_PER_MESSAGE = 2;
/** How long after the model made a version the app may repair it on its own. */
export const LIVE_WINDOW_MS = 5 * 60_000;

export type StopReason = "same_content" | "same_error" | "limit" | "limit_total";

export type RepairDecision =
  | { act: "repair"; n: number; of: number }
  /** The same version reporting again (the frame reloaded): nothing to decide. */
  | { act: "ignore" }
  | { act: "stop"; why: StopReason; message: string };

interface Chain {
  /** The version the last automatic repair was sent for. */
  version: number | null;
  tries: number;
  /** The content and error of the version the last automatic repair was sent for. */
  content: string | null;
  signature: string | null;
}

/** An error without its numbers and addresses, so "line 4" and "line 5" of one problem match. */
export function errorSignature(message: string): string {
  return message.replace(/\s+/g, " ").replace(/\d+/g, "#").trim().slice(0, 200);
}

export class AutoRepair {
  private chains = new Map<string, Chain>();
  private total = 0;

  /**
   * An artifact's version reported `message` with this `content`. Counts a repair when it says
   * to repair; says why when it stops. A repair that came back with the same content, or the
   * same error as the one before, is the stop; so is the limit.
   */
  decide(artifactId: string, version: number, content: string, message: string): RepairDecision {
    const c = this.chains.get(artifactId) ?? { version: null, tries: 0, content: null, signature: null };
    if (c.version === version) return { act: "ignore" };
    const signature = errorSignature(message);
    const first = message.split("\n")[0]?.slice(0, 160) ?? "";
    if (c.tries > 0 && c.content === content) {
      return { act: "stop", why: "same_content", message: `The repair changed nothing. The error is still: ${first}` };
    }
    if (c.tries > 0 && c.signature === signature) {
      return { act: "stop", why: "same_error", message: `The same error came back after the repair: ${first}` };
    }
    if (c.tries >= MAX_AUTO_REPAIRS) {
      return { act: "stop", why: "limit", message: `Tried ${MAX_AUTO_REPAIRS} repairs, and it still fails: ${first}` };
    }
    if (this.total >= MAX_AUTO_REPAIRS_PER_MESSAGE) {
      return { act: "stop", why: "limit_total", message: `Already made ${MAX_AUTO_REPAIRS_PER_MESSAGE} automatic repairs since your last message: ${first}` };
    }
    c.tries += 1;
    this.total += 1;
    c.version = version;
    c.content = content;
    c.signature = signature;
    this.chains.set(artifactId, c);
    return { act: "repair", n: c.tries, of: MAX_AUTO_REPAIRS };
  }

  /**
   * One more model turn inside a repair that `decide` already counted (the widened retry): the
   * same limits, so a repair never costs more than the two turns the app allows itself.
   */
  spend(artifactId: string): boolean {
    const c = this.chains.get(artifactId);
    if (c === undefined || c.tries >= MAX_AUTO_REPAIRS || this.total >= MAX_AUTO_REPAIRS_PER_MESSAGE) return false;
    c.tries += 1;
    this.total += 1;
    return true;
  }

  /** The person asked, or said something: fresh chains and a fresh total. */
  reset(): void {
    this.chains.clear();
    this.total = 0;
  }
}

/**
 * The one set of chains for the app: it outlives the artifact pane, so closing and reopening
 * the pane (or opening another chat) does not give a fresh count.
 */
export const autoRepairs = new AutoRepair();

/**
 * Versions the model made while the app was running, when it made them: only those may be
 * repaired on their own. A version from before this session, or from an old chat opened later,
 * is left to the person's "Ask to fix".
 */
export class LiveVersions {
  private seen = new Map<string, number>();
  note(artifactId: string, version: number, now = Date.now()): void {
    this.seen.set(`${artifactId}:${version}`, now);
  }
  isLive(artifactId: string, version: number, now = Date.now()): boolean {
    const at = this.seen.get(`${artifactId}:${version}`);
    return at !== undefined && now - at <= LIVE_WINDOW_MS;
  }
  clear(): void {
    this.seen.clear();
  }
}
export const liveVersions = new LiveVersions();
