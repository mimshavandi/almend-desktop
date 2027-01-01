import { describe, expect, it } from "vitest";
import { AREA_LANGS } from "../messages";
import { textOf } from "../messages/useT";
import { COMMAND_HERE, NAME_HERE } from "./Coded";

// A message that puts a device's name or a command in its own element holds a stand-in
// character; Coded.tsx splits on it. A translation that drops or doubles the placeable would
// make the name or command vanish without a word, so each such message must show its stand-in
// exactly once, in every language the area has.

const WITH_STAND_IN: [string, Record<string, string>, string][] = [
  ["pair-wants-to-join", { name: NAME_HERE }, NAME_HERE],
  ["forget-body", { command: COMMAND_HERE }, COMMAND_HERE],
  ["join-link-help", { command: COMMAND_HERE }, COMMAND_HERE],
  ["licence-add-help", { command: COMMAND_HERE }, COMMAND_HERE],
  ["pair-card-command", { command: COMMAND_HERE }, COMMAND_HERE],
  ["pair-computer-expiry", { command: COMMAND_HERE, time: "9:41" }, COMMAND_HERE],
];

describe("messages with a name or a command set apart", () => {
  for (const lang of AREA_LANGS.devices) {
    it.each(WITH_STAND_IN)(`${lang}: %s holds its stand-in exactly once`, (id, vars, mark) => {
      const text = textOf("devices", lang)(id as never, vars as never);
      expect(text.split(mark).length - 1).toBe(1);
    });
  }
});
