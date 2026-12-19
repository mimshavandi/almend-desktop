// The app repairing an artifact's error on its own (a model's first diagram often fails the same
// way again and again): a bounded loop with two stops, so it never spins and never repeats
// itself. After a stop the person has the error bar and "Ask to fix", as before.

/** Automatic repairs of one artifact before the app stops and leaves it to the person. */
export const MAX_AUTO_REPAIRS = 2;

export type StopReason = "same_content" | "same_error" | "limit";

export type RepairDecision =
  | { act: "repair"; n: number; of: number }
  | { act: "stop"; why: StopReason; message: string };

interface Chain {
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

  /**
   * An artifact's version reported `message` with this `content`. Counts a repair when it says
   * to repair; says why when it stops. A repair that came back with the same content, or the
   * same error as the one before, is the stop; so is the limit.
   */
  decide(artifactId: string, content: string, message: string): RepairDecision {
    const c = this.chains.get(artifactId) ?? { tries: 0, content: null, signature: null };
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
    c.tries += 1;
    c.content = content;
    c.signature = signature;
    this.chains.set(artifactId, c);
    return { act: "repair", n: c.tries, of: MAX_AUTO_REPAIRS };
  }

  /** The person asked, or said something: a fresh chain. */
  reset(artifactId?: string): void {
    if (artifactId === undefined) this.chains.clear();
    else this.chains.delete(artifactId);
  }
}
