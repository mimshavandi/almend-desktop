/**
 * A device's name inside a sentence or a label: isolated, so a name with direction marks (set
 * by the device that paired, not by this person) can't reorder the words around it. In
 * markup use `<bdi>` for the same.
 */
export function isolate(name: string): string {
  return `\u2068${name}\u2069`;
}
