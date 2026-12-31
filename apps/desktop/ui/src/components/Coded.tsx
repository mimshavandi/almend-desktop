// Pieces of a message that are set apart in the page: a device's name in its own element, and a
// command the person types as code. The message holds a stand-in character where the piece goes
// (a message can't hold markup), and the component puts the piece there.

/** Where a message puts a device's name, set in its own element so its direction can't reorder the words. */
export const NAME_HERE = "";

/** A message with a device's name in it, the name in `<bdi>`. */
export function Titled({ text, name }: { text: string; name: string }) {
  const [before, after] = text.split(NAME_HERE);
  return (
    <>
      {before}
      <bdi>{name}</bdi>
      {after}
    </>
  );
}

/** Where a message puts a command the person types, so it can be set as code. */
export const COMMAND_HERE = "";

/** A message with a command in it, set as code. */
export function Coded({ text, command }: { text: string; command: string }) {
  const [before, after] = text.split(COMMAND_HERE);
  return (
    <>
      {before}
      <code>{command}</code>
      {after}
    </>
  );
}
