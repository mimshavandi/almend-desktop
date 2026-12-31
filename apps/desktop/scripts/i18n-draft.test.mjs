// node --test scripts/i18n-draft.test.mjs
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { test } from "node:test";
import { buildPrompt, cleanReply, draftArea, loopbackEndpoint, pluralCategories, readMessages, validateDraft } from "./i18n-draft.mjs";

const ENGLISH = `## The test screen.

### Files

# Button: opens the list of files.
open-files = Open files…

# Said after a copy. { $name } is the file's name.
copied = Copied { $name }

# How many files. { $count } is the number, { $shown } the same as text.
files = { $count ->
    [one] { $shown } file
   *[other] { $shown } files
  }
`;

const message = (id) => readMessages(ENGLISH).find((m) => m.id === id);

test("only a server on this computer is allowed", () => {
  assert.equal(loopbackEndpoint("http://127.0.0.1:8080/v1/"), "http://127.0.0.1:8080/v1");
  assert.equal(loopbackEndpoint("http://localhost:11434/v1"), "http://localhost:11434/v1");
  assert.equal(loopbackEndpoint("http://[::1]:8080/v1"), "http://[::1]:8080/v1");
  for (const bad of ["https://api.example.com/v1", "http://192.168.1.20:8080/v1", "https://127.0.0.1/v1", "http://localhost.example.com/v1", "http://127.0.0.1@example.com/v1", "not a url"]) {
    assert.throws(() => loopbackEndpoint(bad), /endpoint/, bad);
  }
});

test("reads the messages with their comments, variables and selects", () => {
  const all = readMessages(ENGLISH);
  assert.deepEqual(all.map((m) => m.id), ["open-files", "copied", "files"]);
  assert.equal(all[0].comment, "Button: opens the list of files.");
  assert.equal(all[0].source, "open-files = Open files…");
  assert.deepEqual([...all[1].variables], ["name"]);
  assert.deepEqual([...all[2].variables].sort(), ["count", "shown"]);
  assert.deepEqual(all[2].selects, [["one", "other"]]);
});

test("cleans a fence and a reasoning block off an answer", () => {
  assert.equal(cleanReply("```ftl\nfiles = x\n```"), "files = x");
  assert.equal(cleanReply("<think>hmm</think>\nfiles = x"), "files = x");
});

test("accepts a message that keeps the id, the variables and the select", () => {
  const ok = validateDraft(message("copied"), "copied = { $name } wurde kopiert", "de");
  assert.equal(ok.text, "copied = { $name } wurde kopiert");
  const plural = validateDraft(message("files"), "files = { $count ->\n    [one] { $shown } Datei\n   *[other] { $shown } Dateien\n  }", "de");
  assert.equal(plural.problems, undefined);
});

test("says what is wrong with an answer", () => {
  const said = (id, reply, lang = "de") => validateDraft(message(id), reply, lang).problems?.join("; ") ?? "";
  assert.match(said("copied", "copied = wurde kopiert"), /\$name \} is missing/);
  assert.match(said("copied", "copied = { $name } { $other }"), /\$other \} is not in the English/);
  assert.match(said("copied", "kopiert = { $name }"), /id must stay copied/);
  assert.match(said("copied", "copied = a\nopen-files = b"), /exactly one message/);
  assert.match(said("copied", "## note\n\ncopied = { $name }"), /message only/);
  assert.match(said("copied", "-term = x\ncopied = { $name }"), /message only/);
  assert.match(said("copied", "copied = { $name"), /syntax is wrong/);
  assert.match(said("files", "files = { $shown } { $count }"), /select expression/);
  assert.match(said("files", "files = { $count ->\n    [one] { $shown }\n   *[few] { $shown }\n  }"), /other missing|few is not/);
  // A select with no default variant (marked *) is not Fluent.
  assert.match(said("files", "files = { $count ->\n    [one] { $shown }\n    [other] { $shown }\n  }"), /syntax is wrong/);
});

test("asks for every plural form the language has", () => {
  assert.deepEqual(pluralCategories("de"), ["one", "other"]);
  assert.deepEqual(pluralCategories("ja"), ["other"]);
  assert.deepEqual([...pluralCategories("ar")].sort(), ["few", "many", "one", "other", "two", "zero"]);
  const arabic = validateDraft(message("files"), "files = { $count ->\n    [one] { $shown }\n   *[other] { $shown }\n  }", "ar");
  assert.match(arabic.problems.join(";"), /zero, two, few, many|missing/);
});

test("the prompt carries the style guide, the screen, the comment and the message", () => {
  const m = message("copied");
  const [system, user] = buildPrompt({ lang: "de", header: "The test screen.", message: m, before: [message("open-files")], after: [], guide: "Use Sie." });
  assert.match(system.content, /into German/);
  assert.match(user.content, /Use Sie\./);
  assert.match(user.content, /The test screen\./);
  assert.match(user.content, /Said after a copy/);
  assert.match(user.content, /copied = Copied \{ \$name \}/);
  assert.match(user.content, /open-files = Open files…/);
});

/** A server on this computer that answers every request with the next of `answers`. */
async function server(answers) {
  const seen = [];
  const s = createServer((req, res) => {
    let body = "";
    req.on("data", (c) => (body += c));
    req.on("end", () => {
      seen.push(JSON.parse(body));
      const content = answers[Math.min(seen.length - 1, answers.length - 1)];
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify({ choices: [{ message: { content } }] }));
    });
  });
  await new Promise((r) => s.listen(0, "127.0.0.1", r));
  return { url: `http://127.0.0.1:${s.address().port}/v1`, seen, close: () => new Promise((r) => s.close(r)) };
}

test("drafts a catalogue, and tells the model what was wrong when it tries again", async () => {
  const s = await server(["open-files = Dateien öffnen…", "copied = wurde kopiert", "copied = { $name } wurde kopiert", "files = { $count ->\n    [one] { $shown } Datei\n   *[other] { $shown } Dateien\n  }"]);
  try {
    const result = await draftArea({ english: ENGLISH, lang: "de", guide: "Use Sie.", endpoint: s.url, model: "test-model", licence: "Apache-2.0", today: new Date("2026-12-31T10:00:00Z") });
    assert.equal(result.failed.length, 0);
    assert.equal(result.drafted, 3);
    assert.match(result.text, /^## German \(de\), drafted by test-model \(Apache-2\.0\) on 2026-12-31/);
    assert.match(result.text, /open-files = Dateien öffnen…\n\ncopied = \{ \$name \} wurde kopiert\n\nfiles = /);
    assert.equal(s.seen.length, 4);
    assert.match(s.seen[2].messages.at(-1).content, /\$name \} is missing/);
    assert.equal(s.seen[0].temperature, 0);
  } finally {
    await s.close();
  }
});

test("reports a message the model never gets right, and still writes the rest", async () => {
  const s = await server(["open-files = Dateien öffnen…", "nonsense", "nonsense", "nonsense", "files = { $count ->\n    [one] { $shown } Datei\n   *[other] { $shown } Dateien\n  }"]);
  try {
    const result = await draftArea({ english: ENGLISH, lang: "de", guide: "g", endpoint: s.url, model: "m", licence: "MIT" });
    assert.deepEqual(result.failed.map((f) => f.id), ["copied"]);
    assert.equal(result.drafted, 2);
  } finally {
    await s.close();
  }
});

test("sends nothing to a server that isn't on this computer", async () => {
  let called = false;
  await assert.rejects(
    draftArea({ english: ENGLISH, lang: "de", guide: "g", endpoint: "https://api.example.com/v1", model: "m", licence: "MIT", fetchImpl: async () => ((called = true), null) }),
    /not a server on this computer/,
  );
  assert.equal(called, false);
});

test("refuses a message id that isn't in the catalogue, and a language it has no name for", async () => {
  await assert.rejects(draftArea({ english: ENGLISH, lang: "de", guide: "g", endpoint: "http://127.0.0.1:1/v1", model: "m", licence: "MIT", only: ["nope"] }), /no such message: nope/);
  await assert.rejects(draftArea({ english: ENGLISH, lang: "xx", guide: "g", endpoint: "http://127.0.0.1:1/v1", model: "m", licence: "MIT" }), /no language xx/);
});
