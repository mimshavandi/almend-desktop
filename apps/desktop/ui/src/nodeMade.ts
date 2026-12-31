// Remembers, for this run of the app, that this computer has just become the Node, so that
// Settings › Devices can say so once, whichever page the person was on (a trial, a licence they
// entered or a restored purchase). Nothing is kept on disk: the next start shows the plain page.

export type HowNodeMade = "trial" | "licence" | "restore";

let made: HowNodeMade | null = null;

/** Called when a trial, a licence or a restore has just made this computer the Node. */
export function markNodeMade(how: HowNodeMade): void {
  made = how;
}

/** What made this computer the Node a moment ago, once; `null` when nothing did, or it was shown. */
export function takeNodeMade(): HowNodeMade | null {
  const how = made;
  made = null;
  return how;
}
