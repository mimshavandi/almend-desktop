import { ArrowDown, ArrowUp, BookmarkCheck, Copy, Flag, FoldVertical, Library, Paperclip, Plus, RotateCcw, Search, Sparkles, Square, Wrench, X } from "lucide-react";
import { Fragment, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type RefObject } from "react";
import {
  messageText,
  toolFailureOf,
  type ToolFailure,
  type ApprovalDecision,
  type BlockAction,
  type SentBlock,
  type ApprovalPrompt,
  type ArtifactType,
  type BehindDevice,
  type ChatVersions,
  type MessageVersions,
  type ChatFile,
  type Id,
  type ModelCatalog,
  type SkillInfo,
  type StoredMessage,
  type UnknownOutcome,
} from "../ipc/types";
import { parseFixMessage, type FixMessage } from "../fixMessage";
import { focusFound, markPhrase, markWords } from "../foundMarks";
import { textWords } from "../searchMatch";
import { StartCard } from "../tour/StartCard";
import { useTour } from "../tour/TourProvider";
import { chatModelsAvailable, chatSlotUsable, describeModel } from "../models";
import { useLang } from "../i18n";
import { useT, type T } from "../messages/useT";
import { mod } from "../platform";
import { stopView } from "../stopNoteText";
import { canRegenerate, type ChatState, type LiveToolCall, type Notes, type RunActivity } from "../state/chat";
import { AlmendMark } from "./AlmendLogo";
import { ArtifactCard } from "./ArtifactPane";
import { AttachNotes, FileChips } from "./ChatAttachments";
import { FileDropOverlay } from "./FileDrop";
import { DropdownMenu, type MenuEntry, type MenuOption } from "./DropdownMenu";
import { Reasoning, WhatItDid, type DidStep } from "./AnswerSteps";
import { RunProgress, StreamNote } from "./RunProgress";
import { Dictation } from "./Dictation";
import type { Api } from "../ipc/commands";
import { Sources } from "./Sources";
import { NoSearchSuggestions, SearchSuggestions } from "./SearchSuggestions";
import { WebSources } from "./WebSources";
import { InlineBlock, SHOW_BLOCK } from "./InlineBlock";
import { FILE_CREATE, FileCard, FileList, fileVersions, type FileVersion } from "./FileCard";
import { Markdown } from "./Markdown";
import { RateLimitedMessage, type RateLimit } from "./RateLimited";
import { ModelBadge } from "./ModelBadge";
import { Badge, Button, ICON, IconButton, InlineMessage, Skeleton } from "./primitives";
import { ApprovalCard, ToolCallCard, UnknownOutcomeCard } from "./ToolCards";
import { useToast } from "./toast";
import { MessagePictures } from "./MessagePictures";
import { UserMessage, type MessageFocus } from "./UserMessage";
import { AnswerVersions } from "./AnswerVersions";
import type { PickerGroup } from "./ChatModelPicker";
import { RetryButton } from "./RetryButton";

type UserActions = Omit<Parameters<typeof UserMessage>[0], "m" | "text">;

/** A message to open at: found by search, or the source of a memory (ADR-0046). */
export interface Found {
  chat: Id;
  message: Id;
  /** The search words, or the memory's quote. */
  query: string;
  from?: "search" | "memory";
}

interface Props {
  state: ChatState;
  loading: boolean;
  /** A chat model is available; otherwise the composer shows "Connect a model". */
  ready: boolean;
  catalog: ModelCatalog | null;
  /** Conversation title (the page's level-one heading once messages show). */
  title: string;
  /** Model the next answer will use. */
  model: string | null;
  error: string | null;
  /** The error is a cloud model refused for this service's content (#478). */
  consent?: { server_id: string; name: string } | null;
  onAllowConsent?: () => void;
  onChooseLocal?: () => void;
  composerRef: RefObject<HTMLTextAreaElement | null>;
  /** Dictation (ADR-0026 stage 1): the mic in the composer. */
  voiceApi?: Api;
  onSend: (text: string) => Promise<boolean>;
  onStop: () => void;
  onRegenerate: () => void;
  /**
   * Search opened this chat at a message (#1718): it is scrolled to, highlighted and its words
   * marked. From a memory's Why (`memory`), the words the memory came from are marked instead.
   */
  found?: Found | null;
  /** The highlight was dismissed (a click, a scroll, Esc, a message sent, or its ×). */
  onFoundClear?: () => void;
  /** The message found isn't in the chat any more. */
  onFoundGone?: () => void;
  /** The models Retry can use instead (the picker's list); none: Retry has no arrow. */
  retryGroups?: PickerGroup[] | undefined;
  /** Answers again with `ref`, which the chat keeps. */
  onRetryWith?: (ref: string) => void;
  /** Message versions in this chat: on or off, the devices to update, forks made on two devices. */
  versions?: ChatVersions | null;
  /** Edits a sent message; resolves to null once the answer started, or to why it couldn't be saved. */
  onEditMessage?: (id: Id, text: string) => Promise<string | null>;
  /** Shows another version; resolves to its place ("1 of 2") once shown, or null if it wasn't. */
  onChooseVersion?: (id: Id) => Promise<(MessageVersions & { model?: string | null }) | null>;
  /** Opens the Remove device confirmation for a device that holds versions back. */
  onRemoveDevice?: (d: BehindDevice) => void;
  /** Opens Settings at the device list. */
  onManageDevices?: () => void;
  /** Edit was opened: versions are read again so the hint is current. */
  onEditStart?: () => void;
  /** Failed answers whose model has no known context size: message id → model ref. */
  contextNeeded?: Record<Id, string>;
  /** Answers stopped by a provider's limit (#854), with when the error arrived. */
  rateLimited?: Record<Id, { limit: RateLimit; at: number }>;
  /** Models whose context size was saved since (their failed answer offers Retry). */
  contextSaved?: string[];
  /** Opens Settings › Models at the model's context size field. */
  onSetContextSize?: (modelRef: string) => void;
  /** Failed answers that may be followed by a new chat (the chat is too long): message ids. */
  newChatFor?: Id[];
  /** Starts a new chat (the person's message stays in this one). */
  onNewChat?: () => void;
  onConnect: () => void;
  /** Opens the chat's model picker (#878): from a provider's limit message. */
  onChooseModel?: () => void;
  /** A click on an inline block of an answer (ADR-0034); false when it did not start. */
  onBlockAction?: (messageId: Id, callId: string, action: BlockAction) => Promise<boolean>;
  /** Blocks of this chat that were already used (from the engine's record). */
  sentBlocks?: SentBlock[];
  /** The error is that the chat's model can't answer: it offers the picker. */
  modelGone?: boolean;
  /** The error is a saved thinking level this version can't read: it offers Reset to Auto (#1578). */
  thinkingStuck?: boolean;
  onResetThinking?: () => void;
  /** Settings › Models › Providers, where the keychain problem is explained (#200). */
  onKeychain: () => void;
  /** Approval requests of this conversation (shown inline, never auto-allowed). */
  approvals: ApprovalPrompt[];
  onDecide: (requestId: string, d: ApprovalDecision) => Promise<void>;
  /** Tool writes of this conversation whose outcome is unknown. */
  unknowns: UnknownOutcome[];
  onResolveUnknown: (key: string, happened: boolean) => Promise<void>;
  /** Artifacts each assistant message made (by message id), for the artifact cards. */
  artifactCards: Record<Id, ArtifactCardInfo[]>;
  /** Every artifact of this chat (its latest version), for a call whose version names no message. */
  chatArtifacts?: ArtifactCardInfo[];
  /** Artifacts of this chat that could not be loaded, with the reason. */
  artifactProblems?: Record<Id, string>;
  onOpenArtifact: (id: Id) => void;
  /** Opens Settings → Tools (a tool card's Reconnect). */
  onOpenToolSettings?: () => void;
  /** Opens Settings › General › Limits, from an answer that stopped at its limit (#1252). */
  onChangeLimit?: () => void;
  /** Show the first-run AI notice (T-STORE-09). */
  aiNotice?: boolean;
  onDismissAiNotice?: () => void;
  /** The composer's text, kept by the parent across view switches. */
  draft?: string;
  onDraft?: (text: string) => void;
  /** "Report this answer": opens a form in the browser with the answer's model, no chat content. */
  onReportAnswer?: (messageId: Id) => void;
  /** A link in an answer was clicked. */
  onOpenLink?: (href: string) => void;
  /** Chat skills the user can pick (T-SKL-01); the picker hides when there are none. */
  skills?: SkillInfo[];
  /** The skill this chat uses, or `null`. */
  skill?: string | null;
  /** Answers written with a skill: message id → the skill's label (T-SKL-03). */
  answerSkills?: Record<Id, string>;
  onSkill?: (name: string | null) => void;
  /** Opens the skills library (Settings → Skills), from the "+" menu and the skill chip. */
  onManageSkills?: () => void;
  /** Data files attached to this chat (#370). Absent where chats can't have files. */
  attachments?: Attachments;
  /** The chat is incognito: nothing of it is stored, so files can't be dropped on it. */
  incognito?: boolean;
}

/** What the composer shows for a chat's data files (design: ChatAttachments). */
export interface Attachments {
  files: ChatFile[];
  /** What was left out of an attached document's text. */
  notes: { name: string; note: string }[];
  /** The picker is open or the copies are being made. */
  busy: boolean;
  /** Names picked and still being copied, each shown as a chip until it's attached. */
  copying: string[];
  /** The chat model's provider, or `null` when it runs on this device. */
  provider: string | null;
  /** Read out politely after attaching: "orders.csv attached", "2 files attached". */
  status: string;
  onAttach: () => void;
  /** Follows files dragged onto the window, and attaches a drop that landed on the chat (#2053). */
  watchDrags: Api["watchFileDrags"];
  onDrop: (token: number) => void;
  /** Lets a drop that won't be attached go (off the chat, or the chat can't take files). */
  onRelease: (token: number) => void;
  /** Attaches files pasted into the message box (⌘V), as Attach files… does (#2053). */
  onPaste: (files: File[]) => void;
  /** A message was sent: the pictures that went with it leave the row. */
  onSent: () => void;
  onRemove: (f: ChatFile) => void;
  onDismissNotes: () => void;
}

/** One artifact a message created or changed: its latest version from that message. */
export interface ArtifactCardInfo {
  id: Id;
  title: string;
  type: ArtifactType;
  version: number;
}

/**
 * What a message shows for its tool calls, in the order the calls happened: a call that made or
 * changed an artifact becomes that artifact's card (once), every other call a tool card. Cards
 * the calls don't point to (an artifact from the stored versions only) come last.
 */
/**
 * Tries of one call (design ToolCallAttempts): calls to the same tool, one
 * after another, where every call but the last failed, are one call with earlier tries. A call to
 * another tool ends the group. A call the person declined, or that was refused before it ran,
 * is never a try: it keeps its own card and ends the group, so no try is approved or hidden.
 */
export function groupTries<C extends { name: string; status: string; failure?: ToolFailure | undefined }>(
  calls: C[],
): Array<{ call: C; tries: C[] }> {
  const gated = (c: C) => c.failure === "declined" || c.failure === "refused";
  const out: Array<{ call: C; tries: C[] }> = [];
  for (const c of calls) {
    const prev = out.at(-1);
    if (prev !== undefined && prev.call.name === c.name && prev.call.status === "error" && !gated(prev.call) && !gated(c)) {
      prev.tries.push(prev.call);
      prev.call = c;
    } else {
      out.push({ call: c, tries: [] });
    }
  }
  return out;
}

/** What a finished answer did, from its cards: the tools it used and the artifacts it made. */
function didSteps(cards: Array<MessageCard<LiveToolCall>>): DidStep[] {
  const out: DidStep[] = [];
  for (const c of cards) {
    if (c.kind === "problem") continue;
    if (c.kind === "artifact") out.push({ kind: "artifact", title: c.artifact.title, version: c.artifact.version });
    else if (c.call.status !== "running")
      out.push({
        kind: "tool",
        name: c.call.name,
        failure: c.call.failure,
        failed: c.call.status === "error",
        tries: c.tries.length,
        result: c.call.summary,
      });
  }
  return out;
}

/** Calls whose result names the artifact they made or changed (a read or a list names others too). */
const MAKES_ARTIFACT = new Set(["artifact_create", "artifact_update", "artifact_rewrite"]);

export type MessageCard<C> =
  | { kind: "call"; call: C; tries: C[] }
  | { kind: "artifact"; artifact: ArtifactCardInfo }
  | { kind: "problem"; id: Id; reason: string };

export function orderCards<C extends { name: string; status: string; summary: string; failure?: ToolFailure | undefined }>(
  calls: C[],
  artifacts: ArtifactCardInfo[],
  known: ArtifactCardInfo[] = [],
  problems: Record<Id, string> = {},
): Array<MessageCard<C>> {
  const out: Array<MessageCard<C>> = [];
  const placed = new Set<Id>();
  for (const { call: c, tries } of groupTries(calls)) {
    if (c.name.startsWith("artifact_") && c.status === "done") {
      let id: unknown;
      try {
        id = (JSON.parse(c.summary) as { id?: unknown }).id;
      } catch {
        id = undefined;
      }
      // The version this message made names it; failing that (an artifact saved by an older build,
      // or a version with no message) the chat's own list does: a call that worked has a card.
      const problem = typeof id === "string" ? problems[id] : undefined;
      const a = artifacts.find((x) => x.id === id) ?? (problem === undefined && MAKES_ARTIFACT.has(c.name) ? known.find((x) => x.id === id) : undefined);
      if (a === undefined && problem !== undefined && typeof id === "string") {
        out.push({ kind: "call", call: c, tries });
        if (!placed.has(id)) {
          placed.add(id);
          out.push({ kind: "problem", id, reason: problem });
        }
      } else if (a === undefined) {
        // The artifact hasn't arrived yet (streaming): keep this call's place with its tool card;
        // the artifact's card takes the same place when it arrives.
        out.push({ kind: "call", call: c, tries });
      } else {
        // Earlier tries stay visible, in one card above the artifact's ("done after N tries").
        if (tries.length > 0) out.push({ kind: "call", call: c, tries });
        if (!placed.has(a.id)) {
          placed.add(a.id);
          out.push({ kind: "artifact", artifact: a });
        }
      }
    } else {
      out.push({ kind: "call", call: c, tries });
    }
  }
  for (const a of artifacts) if (!placed.has(a.id)) out.push({ kind: "artifact", artifact: a });
  return out;
}

interface ToolResult {
  text: string;
  isError: boolean;
  /** Why it failed, read from the stored row (see `toolFailureOf`). */
  failure?: ToolFailure | undefined;
}

const examples = (t: T) => [t("example-hash-map"), t("example-reply"), t("example-checklist")];

/** How far from the last line the view may be and still count as "at the bottom" (CSS pixels). */
const NEAR_BOTTOM_PX = 80;
const nearBottom = (el: HTMLElement) => el.scrollHeight - el.scrollTop - el.clientHeight <= NEAR_BOTTOM_PX;
/** `target` is in an element inside `list` that has its own scroll (a code block, a wide table). */
const inNestedScroller = (target: EventTarget, list: HTMLElement) => {
  for (let n = target instanceof Element ? target : null; n !== null && n !== list; n = n.parentElement) {
    const overflowY = getComputedStyle(n).overflowY;
    if ((overflowY === "auto" || overflowY === "scroll") && n.scrollHeight > n.clientHeight) return true;
  }
  return false;
};
const atBottom = (el: HTMLElement) => el.scrollHeight - el.scrollTop - el.clientHeight <= 1;

export function ChatView(p: Props) {
  const t = useT("chat");
  const connectRef = useRef<HTMLButtonElement>(null);
  // First run: the start card carries the AI notice. Where the tour isn't there (it can't be read,
  // or it was already started), the notice shows on its own; while it loads, neither does.
  const tour = useTour();
  const startCard = p.aiNotice === true && tour?.tour?.status === "new";
  const showNotice = p.aiNotice === true && (tour === null || tour.unavailable || (tour.tour !== null && tour.tour.status !== "new"));
  // Chat models are there but the Chat slot has none that works (#219: none chosen, or the chosen one is gone):
  // ask for a choice, never pick one. "No model connected" is only for when nothing can answer at all.
  const choose = !p.ready && chatModelsAvailable(p.catalog) && !chatSlotUsable(p.catalog);
  // The draft lives in App when it passes one, so switching to Settings (e.g. an almend://
  // link) and back keeps it.
  const [localDraft, setLocalDraft] = useState("");
  const draft = p.draft ?? localDraft;
  const setDraft = p.onDraft ?? setLocalDraft;
  const [voicePanel, setVoicePanel] = useState<HTMLDivElement | null>(null);
  const [sending, setSending] = useState(false);
  const listRef = useRef<HTMLDivElement>(null);
  const paneRef = useRef<HTMLElement>(null);
  const formRef = useRef<HTMLFormElement>(null);
  useComposerClearance(formRef);
  // The "+" (design ComposerPlus): focus lands here after the last file or the skill chip goes.
  const plusRef = useRef<HTMLButtonElement>(null);
  const removeRefs = useRef<(HTMLButtonElement | null)[]>([]);
  // After a removal, focus goes to the chip that took its place, or to the paperclip.
  const [focusAfterRemove, setFocusAfterRemove] = useState<number | null>(null);
  const fileCount = p.attachments?.files.length ?? 0;
  useEffect(() => {
    if (focusAfterRemove === null) return;
    const next = focusAfterRemove >= 0 ? removeRefs.current[focusAfterRemove] : null;
    (next ?? plusRef.current)?.focus();
    setFocusAfterRemove(null);
  }, [focusAfterRemove, fileCount]);
  const streaming = p.state.streamingId !== null;
  // The last answer shown: a run can end with tool rows, which aren't, and its note (the step
  // limit, the token limit) belongs on the answer above them.
  const lastId = p.state.messages.filter((m) => m.role !== "tool" && m.role !== "system").at(-1)?.id;
  const chatArtifactIds = new Set(Object.values(p.artifactCards).flatMap((cards) => cards.map((c) => c.id)));
  // The last message the person sent that is shown (a repair the app asked for is folded away).
  const lastUserId = p.state.messages
    .filter((m) => {
      if (m.role !== "user") return false;
      const fix = parseFixMessage(messageText(m));
      return fix === null || !chatArtifactIds.has(fix.artifactId);
    })
    .at(-1)?.id;
  // Read out after a switch between versions (polite). Cleared first, so the same words are
  // read again, and cleared when another chat opens.
  const [versionSaid, setVersionSaid] = useState("");
  useEffect(() => setVersionSaid(""), [p.state.conversationId]);
  const say = (text: string) => {
    setVersionSaid("");
    window.setTimeout(() => setVersionSaid(text), 50);
  };
  // Where focus goes once a message is shown: the arrow used on the version switched to, or
  // Edit on the message an edit just sent.
  const [focusOn, setFocusOn] = useState<{ id: Id | "last-user"; what: MessageFocus } | null>(null);
  // The versions of an answer: those of the first message after the question it answers, shown
  // under the turn's last message (a run's steps are one answer).
  const answerVersionsOf = (m: StoredMessage, shown: StoredMessage[], i: number) => {
    if (m.role !== "assistant" || p.versions?.on !== true) return undefined;
    if (shown[i + 1] !== undefined && shown[i + 1]?.role !== "user") return undefined;
    let first = i;
    while (first > 0 && shown[first - 1]?.role !== "user") first -= 1;
    const root = shown[first];
    return root?.versions != null && root.versions.count > 1 ? { root: root.id, versions: root.versions } : undefined;
  };
  const answerActions = (m: StoredMessage, shown: StoredMessage[], i: number): AnswerActions | undefined => {
    const own = answerVersionsOf(m, shown, i);
    if (own === undefined) return undefined;
    return {
      versions: own.versions,
      busy: streaming || p.state.awaiting,
      focus: focusOn !== null && focusOn.id === own.root && focusOn.what !== "edit" ? focusOn.what : undefined,
      onFocused: () => setFocusOn(null),
      onChoose: (id, via) => {
        void p.onChooseVersion?.(id).then((v) => {
          if (v === null) return;
          setFocusOn({ id, what: via });
          const model = v.model != null ? describeModel(v.model, p.catalog)?.text : undefined;
          const place = { index: t.num(v.index), count: t.num(v.count) };
          say(model !== undefined ? t("answer-version-said-model", { ...place, model }) : t("answer-version-said", place));
        });
      },
    };
  };
  const forkOf = (id: Id) => p.versions?.forks.find((f) => f.messages.includes(id))?.devices;
  const userActions = (m: StoredMessage): UserActions => {
    const target = focusOn !== null && (focusOn.id === m.id || (focusOn.id === "last-user" && m.id === lastUserId));
    return {
      pinned: m.id === lastUserId,
      busy: streaming || p.state.awaiting,
      versions: p.versions ?? null,
      fork: forkOf(m.id),
      focus: target ? focusOn.what : undefined,
      onFocused: () => setFocusOn(null),
      onEditStart: () => p.onEditStart?.(),
      onEdit: async (text) => {
        const why = (await p.onEditMessage?.(m.id, text)) ?? t("edit-unavailable");
        if (why === null) setFocusOn({ id: "last-user", what: "edit" });
        return why;
      },
      onChoose: (id, via) => {
        void p.onChooseVersion?.(id).then((v) => {
          if (v === null) return;
          setFocusOn({ id, what: via });
          say(t("version-said", { index: t.num(v.index), count: t.num(v.count) }));
        });
      },
      onRemoveDevice: (d) => p.onRemoveDevice?.(d),
      onManageDevices: () => p.onManageDevices?.(),
    };
  };

  // Follow what is written: the view stays on the last line while the reader is at the bottom, so
  // new text, tool cards and approvals are in sight. A chat that is opened or switched to starts
  // there too. Whether the reader has left the bottom is read when they scroll (never after new
  // content has made the list taller: a long piece arriving at once would look like "scrolled
  // away"): any move up, even a few pixels, or a wheel turned up, stops it at once, so a slow
  // scroll up is never pulled back by the next word; returning to the bottom, or sending a
  // message, starts it again. Content that grows without a render (images, previews) is followed
  // too. The position is set directly, never animated, so reduced motion needs nothing more, and
  // focus stays where it is.
  const following = useRef(true);
  /** Where the view was last seen: a smaller position is a move up. */
  const lastTop = useRef(0);
  /** The reader is more than NEAR_BOTTOM_PX above the last line: "Jump to latest" is offered. */
  const [away, setAway] = useState(false);
  const syncAway = () => {
    const el = listRef.current;
    if (el !== null) setAway(!nearBottom(el));
  };
  const pin = (el: HTMLElement) => {
    el.scrollTop = el.scrollHeight;
    lastTop.current = el.scrollTop;
  };
  /**
   * Keeps the last line in view while following. A position above the last one seen, with the
   * scroll event not delivered yet (a reader moving the view between two words), is the reader
   * moving up: following stops and the view is left where they put it.
   */
  const keepInView = () => {
    const el = listRef.current;
    if (el === null || !following.current) return;
    if (el.scrollTop < lastTop.current && !atBottom(el)) {
      following.current = false;
      lastTop.current = el.scrollTop;
      return;
    }
    pin(el);
  };
  useLayoutEffect(() => {
    following.current = true;
    if (listRef.current !== null) lastTop.current = listRef.current.scrollTop;
  }, [p.state.conversationId, p.loading]);
  // Not on every render: typing in the message box renders this too, and reading the list's size
  // each time forces a layout. What changes the list's height without changing these (a card that
  // loads, the message box growing a line) is caught by the size observer below, before paint.
  useLayoutEffect(() => {
    if (p.state.messages.length > 0) keepInView();
    syncAway();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [p.state, p.loading, p.approvals, p.unknowns, p.artifactCards, p.error]);
  useEffect(() => {
    const list = listRef.current;
    const column = list?.firstElementChild;
    if (list == null || column == null || typeof ResizeObserver === "undefined") return;
    const watch = new ResizeObserver(() => {
      keepInView();
      syncAway();
    });
    watch.observe(column);
    watch.observe(list);
    return () => watch.disconnect();
    // keepInView and syncAway only read refs.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Opened from Search at a message: scroll it a third of the way down with its neighbours
  // around it, highlight it and mark the words. It stays until the person clicks, scrolls, presses
  // Esc or sends something; it never fades while it is being read.
  const found = p.found ?? null;
  const foundKey = found === null ? null : `${found.chat}:${found.message}:${found.query}`;
  const [foundShown, setFoundShown] = useState(false);
  const foundCount = useRef<number | null>(null);
  useEffect(() => {
    if (found === null || p.loading || p.state.conversationId !== found.chat) return;
    const list = listRef.current;
    if (list === null) return;
    const el = [...list.querySelectorAll<HTMLElement>("[data-message-id]")].find((e) => e.dataset["messageId"] === found.message);
    if (el === undefined) {
      p.onFoundGone?.();
      return;
    }
    const top = el.getBoundingClientRect().top - list.getBoundingClientRect().top + list.scrollTop;
    list.scrollTop = Math.max(0, top - list.clientHeight / 3);
    lastTop.current = list.scrollTop;
    following.current = nearBottom(list);
    const memory = found.from === "memory";
    el.setAttribute("data-found", memory ? "memory" : "true");
    const unmark = memory ? markPhrase(el, found.query) : markWords(el, textWords(found.query));
    // The view it came from has gone, so focus goes to the message itself (#1789).
    focusFound(el);
    foundCount.current = p.state.messages.length;
    setFoundShown(true);
    const clear = () => p.onFoundClear?.();
    // Esc, and the keys that scroll the messages (not while typing somewhere).
    const SCROLLS = new Set(["PageUp", "PageDown", "Home", "End", "ArrowUp", "ArrowDown", " "]);
    const onKey = (e: globalThis.KeyboardEvent) => {
      // A menu or a dialog that is open owns the keys (Esc closes it, the arrows move in it).
      if (e.defaultPrevented || document.querySelector('[role="dialog"],[role="alertdialog"],[role="menu"],[role="listbox"]') !== null) return;
      const typing =e.target instanceof HTMLElement && (e.target.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(e.target.tagName));
      if (e.key === "Escape" || (SCROLLS.has(e.key) && !typing)) clear();
    };
    list.addEventListener("wheel", clear, { passive: true });
    list.addEventListener("touchmove", clear, { passive: true });
    list.addEventListener("pointerdown", clear);
    window.addEventListener("keydown", onKey);
    return () => {
      el.removeAttribute("data-found");
      unmark();
      foundCount.current = null;
      setFoundShown(false);
      list.removeEventListener("wheel", clear);
      list.removeEventListener("touchmove", clear);
      list.removeEventListener("pointerdown", clear);
      window.removeEventListener("keydown", onKey);
    };
    // Only a new place to jump to, or the chat's messages arriving, starts it again.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [foundKey, p.loading, p.state.conversationId]);
  // Sending a message ends it.
  useEffect(() => {
    if (foundCount.current !== null && p.state.messages.length !== foundCount.current) p.onFoundClear?.();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [p.state.messages.length]);

  // The first-run card is the first thing to read: show it from its top.
  useEffect(() => {
    if (!startCard || listRef.current === null) return;
    listRef.current.scrollTop = 0;
    lastTop.current = listRef.current.scrollTop;
    following.current = nearBottom(listRef.current);
  }, [startCard]);

  const submit = async (text = draft.trim()) => {
    if (text === "" || streaming || sending || !p.ready) return;
    // The message and the answer that follows are what the person wants to see.
    following.current = true;
    if (listRef.current !== null) lastTop.current = listRef.current.scrollTop;
    setSending(true);
    setDraft("");
    const ok = await p.onSend(text);
    // Keep the prompt when sending failed.
    if (!ok) setDraft(text);
    else p.attachments?.onSent();
    setSending(false);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      void submit();
    }
  };

  const empty = !p.loading && p.state.messages.length === 0;
  // Tool results are shown inside their call's card, not as messages.
  const results = new Map<string, ToolResult>();
  for (const m of p.state.messages) {
    if (m.role === "tool" && m.tool_call_id !== null) {
      const isError = m.status === "error";
      results.set(m.tool_call_id, { text: messageText(m), isError, failure: isError ? toolFailureOf(m.error) : undefined });
    }
  }

  /** "Jump to latest": the view goes to the last line at once and follows again; focus goes to the message box. */
  const jumpToLatest = () => {
    const el = listRef.current;
    if (el === null) return;
    pin(el);
    following.current = true;
    setAway(false);
    const box = p.composerRef.current;
    if (box !== null && !box.disabled) box.focus();
    else {
      // No message box to use (no model): the button is about to go, so focus stays in the messages.
      el.tabIndex = -1;
      el.focus({ preventScroll: true });
    }
  };

  const versionsOfFiles = fileVersions(p.state.messages, (id) => results.get(id)?.isError === false);

  return (
    <section className="chat" aria-label={t("conversation-label")} ref={paneRef}>
      {p.attachments !== undefined && (
        <FileDropOverlay
          watch={p.attachments.watchDrags}
          target={paneRef}
          blocked={
            p.incognito === true
              ? t("drop-incognito")
              : !p.ready
                ? t("drop-no-model")
                : p.attachments.busy
                  ? t("attach-busy")
                  : null
          }
          onDrop={p.attachments.onDrop}
          onRelease={p.attachments.onRelease}
        />
      )}
      <div
        className="messages"
        ref={listRef}
        data-testid="messages"
        onScroll={(e) => {
          const el = e.currentTarget;
          const movedUp = el.scrollTop < lastTop.current;
          lastTop.current = el.scrollTop;
          // A smaller position is the reader moving up, unless the list got shorter and the view
          // was pulled down to its end.
          following.current = movedUp ? atBottom(el) : nearBottom(el);
          setAway(!nearBottom(el));
        }}
        onWheel={(e) => {
          // A wheel turned up that the list can follow: not one with nothing above to scroll to (scrollTop 0,
          // or no overflow yet early in a stream), and not one over a code block or table that scrolls by itself.
          if (e.deltaY < 0 && e.currentTarget.scrollTop > 0 && !inNestedScroller(e.target, e.currentTarget)) following.current = false;
        }}
      >
        <div className="column">
          {!empty && <h1 className="dn-visually-hidden">{p.title}</h1>}
          {startCard && (
            <StartCard
              onTour={() => {
                tour?.start();
                p.onDismissAiNotice?.();
              }}
              onSkip={() => {
                p.onDismissAiNotice?.();
                const box = p.composerRef.current;
                if (box !== null && !box.disabled) box.focus();
              }}
            />
          )}
          {showNotice ? (
            <InlineMessage
              tone="info"
              action={
                <Button
                  size="sm"
                  onClick={() => {
                    p.onDismissAiNotice?.();
                    // The notice goes away; don't drop focus to the page (§7).
                    const box = p.composerRef.current;
                    if (box !== null && !box.disabled) box.focus();
                    else connectRef.current?.focus();
                  }}
                >
                  {t("notice-dismiss")}
                </Button>
              }
            >
              {t("ai-first-run-notice")}
            </InlineMessage>
          ) : null}
          {!p.ready && p.catalog !== null && p.catalog.keychain.state !== "ok" ? (
            // Keys can't be read yet or at all (#200): say that, not "add a provider key".
            <InlineMessage
              tone={p.catalog.keychain.state === "checking" ? "info" : "warning"}
              action={
                <Button size="sm" onClick={p.onKeychain}>
                  {t("open-providers")}
                </Button>
              }
            >
              {p.catalog.keychain.state === "checking"
                ? t("keychain-checking")
                : p.catalog.keychain.message}
            </InlineMessage>
          ) : (
            !p.ready &&
            // Models are there but none is chosen for Chat (#219): never an automatic pick.
            (choose ? (
              <InlineMessage
                tone="warning"
                action={
                  <Button size="sm" onClick={p.onChooseModel ?? p.onConnect}>
                    {t("choose-model-button")}
                  </Button>
                }
              >
                {t("choose-model-prompt")}
              </InlineMessage>
            ) : (
              <InlineMessage
                tone="warning"
                action={
                  <Button size="sm" onClick={p.onConnect}>
                    {t("connect-model-button")}
                  </Button>
                }
              >
                {t("no-model-connected")}
              </InlineMessage>
            ))
          )}
          {p.loading && (
            <div className="msg-skeleton" aria-busy="true" aria-label={t("messages-loading")}>
              <Skeleton width="40%" />
              <Skeleton kind="block" />
              <Skeleton width="55%" />
            </div>
          )}
          {empty && (
            <div className="welcome">
              <AlmendMark size="var(--dn-space-12)" className="welcome-mark" />
              <h1>{t("welcome-title")}</h1>
              <div className="welcome-model">
                <ModelBadge info={p.ready ? describeModel(p.model, p.catalog) : null} />
              </div>
              <ul className="examples" aria-label={t("examples-label")}>
                {examples(t).map((ex) => (
                  <li key={ex}>
                    <button
                      type="button"
                      className="example"
                      disabled={!p.ready}
                      // The suggestion goes into the message box and the person presses Enter:
                      // Almend never sends anything for them (design FirstRunGuide).
                      onClick={() => {
                        setDraft(ex);
                        p.composerRef.current?.focus();
                      }}
                    >
                      {ex}
                    </button>
                  </li>
                ))}
              </ul>
            </div>
          )}
          {!p.loading &&
            p.state.messages
              .filter((m) => m.role !== "tool" && m.role !== "system")
              .map((m, i, shown) => (
                <Fragment key={m.id}>
                {switchedBefore(shown, i, p.model) && <SwitchLine model={m.model} catalog={p.catalog} />}
                {p.state.summary?.first_verbatim === m.id && <SummaryMarker text={p.state.summary.text} />}
                <Message
                  m={m}
                  catalog={p.catalog}
                  streaming={m.id === p.state.streamingId}
                  isLast={m.id === lastId}
                  canRetry={canRegenerate(p.state)}
                  onRetry={p.onRegenerate}
                  retryWith={
                    p.onRetryWith !== undefined && p.retryGroups !== undefined
                      ? { groups: p.retryGroups, keepsOld: p.versions == null ? null : p.versions.on, onPick: p.onRetryWith }
                      : undefined
                  }
                  answerVersions={answerActions(m, shown, i)}
                  needsSize={p.contextNeeded?.[m.id]}
                  sizeSaved={p.contextSaved ?? []}
                  onSetContextSize={p.onSetContextSize}
                  onReport={p.onReportAnswer}
                  onOpenLink={p.onOpenLink}
                  live={p.state.tools[m.id] ?? []}
                  results={results}
                  artifacts={p.artifactCards[m.id] ?? []}
                  known={p.chatArtifacts}
                  problems={p.artifactProblems}
                  chatArtifactIds={chatArtifactIds}
                  skill={p.answerSkills?.[m.id]}
                  onOpenArtifact={p.onOpenArtifact}
                  onOpenToolSettings={p.onOpenToolSettings}
                  onChangeLimit={p.onChangeLimit}
                  awaitingApproval={m.id === p.state.streamingId && p.approvals.length > 0}
                  summarising={p.state.summarising === m.id}
                  activity={m.id === p.state.streamingId ? p.state.activity : null}
                  notes={p.state.notes[m.id]}
                  tookMs={p.state.took[m.id]}
                  newChat={p.newChatFor?.includes(m.id) ? p.onNewChat : undefined}
                  rateLimited={p.rateLimited?.[m.id]}
                  onChooseModel={p.onChooseModel}
                  onBlockAction={p.onBlockAction}
                  sentBlocks={p.sentBlocks}
                  fileVersions={versionsOfFiles}
                  switched={m.model != null && p.model !== null && m.model !== p.model}
                  user={m.role === "user" ? userActions(m) : undefined}
                />
                </Fragment>
              ))}
          <div className="sr-only" role="status" aria-live="polite">
            {versionSaid}
          </div>
          {!p.loading && switchedSince(p.state.messages, p.model) && <SwitchLine model={p.model} catalog={p.catalog} />}
          {p.approvals.map((a) => (
            <ApprovalCard
              key={a.request_id}
              prompt={a}
              onDecide={(d) => p.onDecide(a.request_id, d)}
            />
          ))}
          {p.unknowns.map((u) => (
            <UnknownOutcomeCard
              key={u.key}
              outcome={u}
              onResolve={(happened) => p.onResolveUnknown(u.key, happened)}
            />
          ))}
          {p.error !== null && (
            <InlineMessage
              tone="error"
              action={
                p.modelGone === true && p.onChooseModel !== undefined ? (
                  <Button size="sm" onClick={p.onChooseModel}>
                    {t("choose-another-model")}
                  </Button>
                ) : p.thinkingStuck === true && p.onResetThinking !== undefined ? (
                  <Button size="sm" onClick={p.onResetThinking}>
                    {t("reset-to-auto")}
                  </Button>
                ) : undefined
              }
            >
              {p.error}
              {p.consent != null && (
                <span className="consent-actions">
                  <Button size="sm" variant="ghost" aria-label={t("consent-allow-label", { name: p.consent.name })} onClick={() => p.onAllowConsent?.()}>
                    {t("consent-allow", { name: p.consent.name })}
                  </Button>
                  <Button size="sm" variant="ghost" onClick={() => p.onChooseLocal?.()}>
                    {t("consent-choose-local")}
                  </Button>
                </span>
              )}
            </InlineMessage>
          )}
        </div>
        {/* There before its text, so a screen reader announces the change. */}
        <span className="dn-visually-hidden" role="status">
          {found !== null && foundShown ? t(found.from === "memory" ? "found-said-memory" : "found-said-search") : ""}
        </span>
        {found !== null && foundShown && (
          <div className="found-pill-wrap">
            <span className="found-pill" data-testid="found-pill">
              {found.from === "memory" ? <BookmarkCheck {...ICON} aria-hidden="true" /> : <Search {...ICON} aria-hidden="true" />}
              <span className="found-pill-text">{found.from === "memory" ? t("found-pill-memory") : t("found-pill-search", { query: found.query })}</span>
              <IconButton label={t("found-clear")} onClick={() => p.onFoundClear?.()}>
                <X {...ICON} aria-hidden="true" />
              </IconButton>
            </span>
          </div>
        )}
        {away && !empty && !p.loading && (
          <div className={`jump-latest-wrap${found !== null && foundShown ? " over-pill" : ""}`}>
            <button type="button" className="dn-btn dn-btn-secondary dn-btn-sm jump-latest" onClick={jumpToLatest}>
              <ArrowDown {...ICON} aria-hidden="true" />
              {t("jump-latest")}
            </button>
          </div>
        )}
      </div>

      <div ref={setVoicePanel} className="dictation-panel" />
      <form
        ref={formRef}
        className={`composer${p.ready ? "" : " is-disabled"}`}
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        {p.attachments !== undefined && (
          <FileChips
            files={p.attachments.files}
            copying={p.attachments.copying}
            provider={p.attachments.provider}
            removeRef={(i, el) => {
              removeRefs.current[i] = el;
            }}
            onRemove={(f, i) => {
              p.attachments?.onRemove(f);
              // The next chip moves into this index; with none left, the "+".
              setFocusAfterRemove(i < fileCount - 1 ? i : -1);
            }}
          />
        )}
        <label htmlFor="composer-input" className="dn-visually-hidden">
          {t("message-label")}
        </label>
        <textarea
          id="composer-input"
          data-testid="composer-input"
          data-tour="first-message"
          ref={p.composerRef}
          value={draft}
          rows={Math.min(8, Math.max(1, draft.split("\n").length))}
          placeholder={p.ready ? t("placeholder-ready") : choose ? t("placeholder-choose") : t("placeholder-connect")}
          disabled={!p.ready}
          aria-describedby="composer-hint composer-disclosure"
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={onKeyDown}
          onPaste={(e) => {
            // Copied files or a screenshot attach (#2053); text pastes as usual.
            const files = Array.from(e.clipboardData.files);
            if (files.length === 0 || p.attachments === undefined) return;
            e.preventDefault();
            if (!p.attachments.busy) p.attachments.onPaste(files);
          }}
        />
        <div className="composer-bar">
          <ComposerPlus
            plusRef={plusRef}
            composerRef={p.composerRef}
            ready={p.ready}
            busy={streaming || sending}
            attachments={p.attachments}
            skills={p.onSkill !== undefined ? (p.skills ?? []) : []}
            skill={p.skill ?? null}
            onSkill={p.onSkill}
            onManageSkills={p.onManageSkills}
          />
          {/* Chips take its place on screen; it stays the text's description. */}
          <span
            id="composer-hint"
            className={p.skill != null && p.onSkill !== undefined ? "dn-visually-hidden" : "composer-hint"}
          >
            {t("composer-hint")}
          </span>
          {p.voiceApi !== undefined && (
            <Dictation
              api={p.voiceApi}
              composerRef={p.composerRef}
              draft={draft}
              setDraft={setDraft}
              enabled={p.ready}
              panel={voicePanel}
            />
          )}
          {streaming || sending ? (
            <IconButton
              label={t("stop-answer")}
              shortcut={`${mod}.`}
              className="composer-stop"
              onClick={p.onStop}
              data-testid="stop-button"
            >
              <Square {...ICON} aria-hidden="true" />
            </IconButton>
          ) : p.ready ? (
            <IconButton
              label={t("send-message")}
              data-testid="send-button"
              shortcut="Enter"
              className="composer-send"
              type="submit"
              aria-busy={sending || undefined}
            >
              <ArrowUp {...ICON} aria-hidden="true" />
            </IconButton>
          ) : (
            <Button ref={connectRef} variant="primary" size="sm" onClick={choose ? (p.onChooseModel ?? p.onConnect) : p.onConnect}>
              {choose ? t("choose-model-button") : t("connect-model-button")}
            </Button>
          )}
        </div>
        {p.attachments !== undefined && (
          <span className="dn-visually-hidden" role="status" aria-live="polite" data-testid="attach-status">
            {p.attachments.status}
          </span>
        )}
      </form>
      {p.attachments !== undefined && (
        <AttachNotes notes={p.attachments.notes} onDismiss={p.attachments.onDismissNotes} />
      )}
      <p id="composer-disclosure" className="composer-disclosure">
        {t("ai-disclosure")}
      </p>
    </section>
  );
}

/**
 * Keeps toasts clear of the composer (#2053): `--dn-composer-clearance` on the page is how far the composer's top
 * edge is from the window's bottom edge, and the toast stack sits above it (styles.css `.dn-toast-viewport`).
 * The composer moves without resizing when something appears under it (a notice about a document, a banner) or
 * the pane changes, so the pane and everything in it beside the form are watched too, not only the form.
 */
export function useComposerClearance(form: RefObject<HTMLElement | null>) {
  useEffect(() => {
    const el = form.current;
    const pane = el?.parentElement;
    if (el === null || el === undefined || pane === null || pane === undefined) return;
    const root = document.documentElement;
    let last = "";
    const measure = () => {
      const value = `${Math.max(0, Math.round(window.innerHeight - el.getBoundingClientRect().top))}px`;
      if (value === last) return;
      last = value;
      root.style.setProperty("--dn-composer-clearance", value);
    };
    const sizes = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure);
    const watchAll = () => {
      sizes?.disconnect();
      sizes?.observe(pane);
      for (const child of Array.from(pane.children)) sizes?.observe(child);
    };
    // A sibling that comes or goes moves the form: measure, and watch the new set's sizes.
    const children = new MutationObserver(() => {
      watchAll();
      measure();
    });
    watchAll();
    children.observe(pane, { childList: true });
    measure();
    window.addEventListener("resize", measure);
    return () => {
      window.removeEventListener("resize", measure);
      sizes?.disconnect();
      children.disconnect();
      root.style.removeProperty("--dn-composer-clearance");
    };
  }, [form]);
}

/** The skill choices: No skill, then each skill with what it does. */
function skillOptions(skills: SkillInfo[], t: T): MenuOption[] {
  return [{ value: "", label: t("skill-none") }, ...skills.map((s) => ({ value: s.name, label: s.label, hint: s.description }))];
}

/**
 * The composer's "+" (design ComposerPlus): attaching files and choosing
 * the chat's skill, behind one button; the chosen skill shows as a chip after it. The Role entry
 * waits for Roles. The file types are the attach command's: the menu lists none.
 */
export function ComposerPlus({
  plusRef,
  composerRef,
  ready,
  busy,
  attachments,
  skills,
  skill,
  onSkill,
  onManageSkills,
}: {
  plusRef: RefObject<HTMLButtonElement | null>;
  /** Where focus goes when the chip goes and there's no "+" to go to. */
  composerRef: RefObject<HTMLTextAreaElement | null>;
  ready: boolean;
  /** An answer is being written: a change applies to the next message. */
  busy: boolean;
  attachments: Attachments | undefined;
  skills: SkillInfo[];
  skill: string | null;
  onSkill: ((name: string | null) => void) | undefined;
  onManageSkills: (() => void) | undefined;
}) {
  const t = useT("chat");
  const [said, setSaid] = useState("");
  const chosen = skills.find((s) => s.name === skill);
  const choose = (name: string) => {
    const next = name === "" ? null : name;
    onSkill?.(next);
    setSaid(next === null ? t("skill-said-none") : t("skill-said-chosen", { name: skills.find((s) => s.name === next)?.label ?? next }));
  };
  const manage =
    onManageSkills !== undefined
      ? { label: t("manage-skills"), icon: <Library {...ICON} aria-hidden="true" />, failure: t("manage-skills-failed"), run: onManageSkills }
      : undefined;
  const entries: MenuEntry[] = [];
  if (attachments !== undefined) {
    entries.push({
      kind: "item",
      label: t("attach-files"),
      icon: <Paperclip {...ICON} aria-hidden="true" />,
      disabled: attachments.busy ? t("attach-busy") : undefined,
      failure: t("attach-failed"),
      // Focus comes back here; once files are added, the attach moves it to the text.
      run: attachments.onAttach,
    });
  }
  if (skills.length > 0 && onSkill !== undefined) {
    entries.push({
      kind: "choice",
      label: t("skill-menu"),
      icon: <Sparkles {...ICON} aria-hidden="true" />,
      groupLabel: t("skill-menu"),
      value: chosen?.name ?? "",
      options: skillOptions(skills, t),
      showValue: true,
      description: t("skill-about"),
      failure: t("skill-choose-failed"),
      onChoose: choose,
      extra: manage,
    });
  }
  const missing = skill !== null && chosen === undefined;
  // A saved skill still shows (as missing) when there's nothing to put in the menu.
  if (entries.length === 0 && !(skill !== null && onSkill !== undefined)) return null;
  return (
    <>
      {entries.length > 0 && (
        <DropdownMenu
          label={t("add-menu-label")}
          trigger={<Plus {...ICON} aria-hidden="true" />}
          entries={entries}
          triggerSize="md"
          side="top"
          align="start"
          triggerRef={plusRef}
          triggerClassName="composer-plus"
          testId="composer-plus"
          disabled={!ready}
          triggerNote={busy ? t("add-menu-next") : undefined}
        />
      )}
      {skill !== null && onSkill !== undefined && (
        <span className={`composer-chip${missing ? " is-missing" : ""}`} data-testid="skill-chip">
          <DropdownMenu
            label={t(missing ? "skill-chip-label-missing" : "skill-chip-label", { name: chosen?.label ?? skill })}
            trigger={
              <>
                {t(missing ? "skill-chip-missing" : "skill-chip", { name: chosen?.label ?? skill })}
              </>
            }
            textTrigger
            side="top"
            align="start"
            triggerClassName="composer-chip-name"
            triggerDescribedBy="composer-skill-d"
            entries={[
              {
                kind: "radio",
                groupLabel: t("skill-menu"),
                value: chosen?.name ?? "",
                options: skillOptions(skills, t),
                failure: t("skill-choose-failed"),
                onChoose: choose,
              },
              ...(manage !== undefined ? [{ kind: "separator" } as const, { kind: "item", ...manage } as const] : []),
            ]}
          />
          <IconButton
            size="sm"
            label={t("skill-remove-label", { name: chosen?.label ?? skill })}
            onClick={() => {
              choose("");
              (plusRef.current ?? composerRef.current)?.focus();
            }}
          >
            <X {...ICON} aria-hidden="true" />
          </IconButton>
          <span id="composer-skill-d" className="dn-visually-hidden">
            {missing
              ? t("skill-missing-help", { name: skill })
              : t("skill-help", { hasDescription: chosen?.description ? "yes" : "no", description: chosen?.description ?? "" })}
          </span>
        </span>
      )}
      <span className="dn-visually-hidden" role="status" aria-live="polite" data-testid="skill-status">
        {said}
      </span>
    </>
  );
}

/** "Qwen3 8B" from "On this device · Qwen3 8B": the model's own name, for a line that says it is loading. */
function modelOnly(ref: string, catalog: ModelCatalog | null): string | undefined {
  const text = describeModel(ref, catalog)?.text;
  return text?.split(" · ").slice(1).join(" · ") || text;
}

/** What an answer needs to switch between its versions. */
interface AnswerActions {
  versions: MessageVersions;
  busy: boolean;
  focus: "previous" | "next" | undefined;
  onFocused: () => void;
  onChoose: (id: Id, via: "previous" | "next") => void;
}

export function Message({
  m,
  catalog,
  streaming,
  isLast,
  canRetry,
  onRetry,
  retryWith,
  answerVersions,
  summarising,
  activity = null,
  notes,
  tookMs,
  newChat,
  needsSize,
  sizeSaved,
  onSetContextSize,
  onReport,
  onOpenLink,
  live,
  results,
  artifacts,
  known,
  problems,
  onOpenArtifact,
  chatArtifactIds,
  onOpenToolSettings,
  onChangeLimit,
  awaitingApproval = false,
  skill,
  rateLimited,
  onChooseModel,
  onBlockAction,
  sentBlocks,
  fileVersions: versionsOfFiles,
  switched = false,
  user,
}: {
  /** For a message the person sent: its actions (time, Copy, Edit, versions). */
  user?: UserActions | undefined;
  /** Label of the skill this answer was written with. */
  skill?: string | undefined;
  m: StoredMessage;
  catalog: ModelCatalog | null;
  streaming: boolean;
  isLast: boolean;
  canRetry: boolean;
  onRetry: () => void;
  /** The models Retry can use instead, in the picker's grouping. */
  retryWith?: { groups: PickerGroup[]; keepsOld: boolean | null; onPick: (ref: string) => void } | undefined;
  /** This answer has other versions (an earlier Retry): the arrows between them. */
  answerVersions?: AnswerActions | undefined;
  /** The earlier messages are being summarised before this answer. */
  summarising: boolean;
  /** What the stream has shown so far for this answer, while it is being written. */
  activity?: RunActivity | null;
  /** The reasoning the model wrote for this answer, kept only while the chat is open here. */
  notes?: Notes | undefined;
  /** How long this answer took, when it finished while this window was watching. */
  tookMs?: number | undefined;
  /** Offered with the error when the chat is too long: start a new chat. */
  newChat: (() => void) | undefined;
  rateLimited?: { limit: RateLimit; at: number } | undefined;
  onChooseModel?: (() => void) | undefined;
  onBlockAction?: ((messageId: Id, callId: string, action: BlockAction) => Promise<boolean>) | undefined;
  /** The version of each file call of the chat that worked, by call id (ADR-0047). */
  fileVersions?: ReadonlyMap<string, FileVersion> | undefined;
  sentBlocks?: SentBlock[] | undefined;
  /** The chat has another model than this answer's (#878). */
  switched?: boolean;
  /** This failed answer's model has no known context size (design ContextSize). */
  needsSize?: string | undefined;
  sizeSaved: string[];
  onSetContextSize?: ((modelRef: string) => void) | undefined;
  onReport?: ((messageId: Id) => void) | undefined;
  onOpenLink?: ((href: string) => void) | undefined;
  live: LiveToolCall[];
  results: Map<string, ToolResult>;
  artifacts: ArtifactCardInfo[];
  known?: ArtifactCardInfo[] | undefined;
  problems?: Record<Id, string> | undefined;
  onOpenArtifact: (id: Id) => void;
  /** Ids of this chat's artifacts: a repair row is shown only for one of them. */
  chatArtifactIds?: ReadonlySet<Id> | undefined;
  /** Opens Settings → Tools, where a connected server can be reconnected. */
  onOpenToolSettings?: (() => void) | undefined;
  onChangeLimit?: (() => void) | undefined;
  /** A call of this answer waits for the person to allow or deny it. */
  awaitingApproval?: boolean;
}) {
  const t = useT("chat");
  const toast = useToast();
  const lang = useLang();
  // A stop note (#1163) is written in the person's language from its code; any other error shows as stored.
  const stop = stopView(m.error ?? "", lang, m.status);
  const stopDir = stop.note === null ? undefined : stop.dir;
  const stopText = m.error == null ? undefined : (
    // A block, so a right-to-left sentence is its own paragraph and wraps from the right.
    <div {...(stop.note === null ? {} : { lang: stop.lang, dir: stop.dir })}>{stop.text}</div>
  );
  const raw = messageText(m);
  // Stored calls (after the run) or live ones (while streaming).
  const calls =
    m.tool_calls.length > 0
      ? m.tool_calls.map((c) => ({
          call_id: c.id,
          name: c.name,
          arguments: c.arguments,
          // No stored result means the call never finished.
          status:
            results.get(c.id)?.isError === false ? ("done" as const) : ("error" as const),
          summary: results.get(c.id)?.text ?? "",
          failure: results.get(c.id)?.failure,
        }))
      : live;
  // Artifact tool calls that worked are shown as artifact cards instead of tool cards.
  // A `show_block` call that was accepted is drawn as its block, never as a tool card; one the
  // engine refused stays a tool card with its error. Only stored calls can be clicked.
  const isBlock = (c: { name: string; status: string }) =>
    c.name === SHOW_BLOCK && c.status === "done" && m.tool_calls.length > 0;
  const blocks = calls.filter(isBlock);
  // A `file_create` call is drawn as a file card in every state, never as a tool card.
  const files = calls.filter((c) => c.name === FILE_CREATE);
  const cards = orderCards<LiveToolCall>(
    calls.filter((c) => !isBlock(c) && c.name !== FILE_CREATE),
    artifacts,
    known,
    problems,
  );
  const text = raw;
  // The artifacts of this chat by id, so a reply that links one gets a button that opens it.
  const chatTitles = useMemo(
    () => new Map([...(known ?? []), ...artifacts].map((a) => [a.id.toLowerCase(), a.title] as const)),
    [known, artifacts],
  );
  const fix = m.role === "user" ? parseFixMessage(text) : null;
  if (fix !== null && chatArtifactIds?.has(fix.artifactId) === true) return <FixRow fix={fix} id={m.id} />;
  if (m.role === "user") {
    if (user !== undefined) return <UserMessage m={m} text={text} {...user} />;
    return (
      <article className="msg msg-user" aria-label={t("message-you-label")} data-testid="message-user" data-message-id={m.id}>
        <div className="bubble">{text}</div>
        <MessagePictures m={m} />
      </article>
    );
  }
  const retry = isLast && canRetry;
  return (
    <article
      className="msg msg-assistant"
      aria-label={
        m.model !== null ? t("answer-label-from", { model: describeModel(m.model, catalog)?.text ?? m.model }) : t("answer-label")
      }
      data-ai-generated="true"
      data-generator={m.model ?? undefined}
      aria-busy={streaming}
      data-testid="message-assistant"
      data-message-id={m.id}
      data-status={m.status}
    >
      {text === "" && streaming && calls.length === 0 && activity?.writing == null ? (
        <RunProgress
          summarising={summarising}
          activity={activity}
          modelName={activity?.loading != null ? modelOnly(activity.loading, catalog) : undefined}
        />
      ) : (
        text !== "" && (
          <div className="msg-body">
            <Markdown
              source={text}
              artifacts={chatTitles}
              onOpenArtifact={onOpenArtifact}
              {...(onOpenLink !== undefined ? { onOpenLink } : {})}
            />
            {streaming && <span className="caret" aria-hidden="true" />}
          </div>
        )
      )}
      {/* The answer has started (or a call is under way) and nothing shows what is happening. */}
      {streaming &&
        (text !== "" || calls.length > 0 || activity?.writing != null) &&
        (awaitingApproval || !calls.some((c) => c.status === "running")) && (
          <StreamNote activity={activity ?? null} summarising={summarising} approval={awaitingApproval} />
        )}
      {notes !== undefined && notes.text !== "" && <Reasoning notes={notes} />}
      {blocks.map((c) => (
        <InlineBlock
          key={c.call_id}
          args={c.arguments}
          used={sentBlocks?.find((s) => s.holder_id === m.id && s.call_id === c.call_id)?.values}
          picked={sentBlocks?.find((s) => s.holder_id === m.id && s.call_id === c.call_id)?.picked}
          onAction={onBlockAction === undefined ? undefined : (a) => onBlockAction(m.id, c.call_id, a)}
        />
      ))}
      <Sources messageId={m.id} />
      <WebSources citations={m.web_citations ?? []} onOpenLink={onOpenLink} />
      {m.has_search_suggestions === true ? (
        <SearchSuggestions messageId={m.id} onOpenLink={onOpenLink} />
      ) : (
        (m.model ?? "").startsWith("byok:gemini:") && (m.web_citations ?? []).length > 0 && <NoSearchSuggestions />
      )}
      {files.length > 0 && (
        <FileList>
          {files.map((c) => (
            <FileCard
              key={c.call_id}
              args={c.arguments}
              state={c.status === "running" ? "running" : c.status === "error" ? "error" : "done"}
              conversationId={m.conversation_id}
              messageId={m.id}
              callId={c.call_id}
              version={versionsOfFiles?.get(c.call_id)}
            />
          ))}
        </FileList>
      )}
      {cards.map((c) =>
        c.kind === "problem" ? (
          <InlineMessage key={`p-${c.id}`} tone="warning">
            {c.reason}
          </InlineMessage>
        ) : c.kind === "artifact" ? (
          <ArtifactCard
            key={`a-${c.artifact.id}`}
            title={c.artifact.title}
            type={c.artifact.type}
            version={c.artifact.version}
            onOpen={() => onOpenArtifact(c.artifact.id)}
          />
        ) : (
          <ToolCallCard
            // The first try's id: a retry joining the card keeps its timer and open state.
            key={(c.tries[0] ?? c.call).call_id}
            name={c.call.name}
            args={c.call.arguments}
            status={c.call.status}
            result={c.call.summary}
            tries={c.tries.map((t) => ({ args: t.arguments, result: t.summary }))}
            // i18n-ok: a failure code the card reads, not text
            failure={c.call.status === "error" ? (c.call.failure ?? "failed") : undefined}
            afterRead={c.call.afterRead}
            onRetry={retry && !streaming ? onRetry : undefined}
            onReconnect={onOpenToolSettings}
          />
        ),
      )}
      {!streaming && <WhatItDid steps={didSteps(cards)} tookMs={tookMs} />}
      {m.status === "complete" && m.finish_reason === "length" && isLast && (
        <InlineMessage
          tone="info"
          dir={stopDir}
          action={
            stop.note?.code === "token_limit" && onChangeLimit !== undefined ? (
              <Button size="sm" onClick={onChangeLimit}>
                {t("change-limit")}
              </Button>
            ) : undefined
          }
        >
          {stopText ?? t("answer-length-limit")}
        </InlineMessage>
      )}
      {m.status === "complete" && m.finish_reason === "tool_calls" && isLast && (
        <InlineMessage tone="info">{t("answer-tool-steps-limit")}</InlineMessage>
      )}
      {m.status === "cancelled" && (
        <InlineMessage
          tone="info"
          action={
            retry ? (
              <Button size="sm" icon={<RotateCcw {...ICON} aria-hidden="true" />} onClick={onRetry}>
                {t("retry")}
              </Button>
            ) : undefined
          }
        >
          {t("answer-stopped")}
        </InlineMessage>
      )}
      {m.status === "error" && needsSize !== undefined && (
        <ContextSizeWarning
          modelRef={needsSize}
          name={catalog?.models.find((x) => x.model_ref === needsSize)?.label ?? needsSize}
          message={m.error ?? t("answer-failed")}
          saved={sizeSaved.includes(needsSize)}
          retry={retry}
          onRetry={onRetry}
          onSet={onSetContextSize}
        />
      )}
      {m.status === "error" && needsSize === undefined && rateLimited !== undefined && (
        <RateLimitedMessage
          message={m.error ?? t("answer-rate-limited")}
          limit={rateLimited.limit}
          receivedAt={rateLimited.at}
          canRetry={retry}
          onRetry={onRetry}
          onChooseModel={onChooseModel}
          switched={switched}
        />
      )}
      {m.status === "error" &&
        needsSize === undefined &&
        rateLimited === undefined &&
        stop.note?.code === "model_failed" && (
          <InlineMessage
            tone="info"
            dir={stopDir}
            action={
              <>
                {onChooseModel !== undefined && (
                  <Button size="sm" onClick={onChooseModel}>
                    {t("choose-model-short")}
                  </Button>
                )}
                {retry && (
                  <Button size="sm" icon={<RotateCcw {...ICON} aria-hidden="true" />} onClick={onRetry}>
                    {t("try-again")}
                  </Button>
                )}
              </>
            }
          >
            {stopText}
          </InlineMessage>
        )}
      {m.status === "error" &&
        needsSize === undefined &&
        rateLimited === undefined &&
        stop.note?.code !== "model_failed" && (
        <InlineMessage
          tone="error"
          dir={stopDir}
          action={
            retry || newChat !== undefined ? (
              <>
                {retry && (
                  <Button size="sm" icon={<RotateCcw {...ICON} aria-hidden="true" />} onClick={onRetry}>
                    {t("retry")}
                  </Button>
                )}
                {newChat !== undefined && (
                  <Button size="sm" variant="ghost" onClick={newChat}>
                    {t("start-new-chat")}
                  </Button>
                )}
              </>
            ) : undefined
          }
        >
          {stopText ?? t("answer-failed")}
        </InlineMessage>
      )}
      {!streaming && (text !== "" || answerVersions !== undefined) && (
        <footer className="msg-footer">
          {answerVersions !== undefined && (
            <AnswerVersions {...answerVersions} modelName={describeModel(m.model, catalog)?.text} />
          )}
          {text !== "" && (
            <IconButton
              size="sm"
              label={t("copy-answer")}
              onClick={() =>
                void navigator.clipboard
                  ?.writeText(text)
                  .then(() => toast({ tone: "success", title: t("answer-copied") }))
              }
            >
              <Copy {...ICON} aria-hidden="true" />
            </IconButton>
          )}
          {retry && m.status === "complete" && (
            retryWith !== undefined ? (
              <RetryButton
                groups={retryWith.groups}
                model={m.model}
                keepsOld={retryWith.keepsOld}
                onRetry={onRetry}
                onRetryWith={retryWith.onPick}
              />
            ) : (
              <IconButton size="sm" label={t("retry")} onClick={onRetry}>
                <RotateCcw {...ICON} aria-hidden="true" />
              </IconButton>
            )
          )}
          {onReport !== undefined && (
            <IconButton size="sm" label={t("report-answer")} onClick={() => onReport(m.id)}>
              <Flag {...ICON} aria-hidden="true" />
            </IconButton>
          )}
          {skill !== undefined && (
            <span data-testid="answer-skill">
              <Badge>{t("answer-skill", { name: skill })}</Badge>
            </span>
          )}
          <ModelBadge info={describeModel(m.model, catalog)} />
        </footer>
      )}
    </article>
  );
}

/** A turn that couldn't start because nobody knows the model's context size (design
 * ContextSize): the message is kept, and once the size is saved, Retry. */
export function ContextSizeWarning({
  modelRef,
  name,
  message,
  saved,
  retry,
  onRetry,
  onSet,
}: {
  modelRef: string;
  name: string;
  message: string;
  saved: boolean;
  retry: boolean;
  onRetry: () => void;
  onSet?: ((modelRef: string) => void) | undefined;
}) {
  const t = useT("chat");
  if (saved) {
    return (
      <InlineMessage
        tone="info"
        action={
          retry ? (
            <Button size="sm" icon={<RotateCcw {...ICON} aria-hidden="true" />} onClick={onRetry}>
              {t("retry")}
            </Button>
          ) : undefined
        }
      >
        {t("context-saved", { name })}
      </InlineMessage>
    );
  }
  return (
    <InlineMessage
      tone="warning"
      action={
        onSet ? (
          <Button
            size="sm"
            aria-label={t("context-set-label", { name })}
            onClick={() => onSet(modelRef)}
          >
            {t("context-set")}
          </Button>
        ) : undefined
      }
    >
      {message}
    </InlineMessage>
  );
}

/** Where the earlier messages were summarised for the model (ADR-0020 §3, design
 * SummaryMarker). Every message stays; the summary is shown word for word on request. */
function SummaryMarker({ text }: { text: string }) {
  const t = useT("chat");
  const [open, setOpen] = useState(false);
  const id = useId();
  const label = t("summary-label");
  return (
    <div className="summary-marker" data-testid="summary-marker">
      <div className="summary-divider" role="separator" aria-label={label}>
        <span className="summary-rule" aria-hidden="true" />
        <span className="summary-label">
          <FoldVertical {...ICON} aria-hidden="true" />
          {label}
        </span>
        <Button
          size="sm"
          variant="ghost"
          aria-expanded={open}
          aria-controls={id}
          onClick={() => setOpen((o) => !o)}
        >
          {t("summary-show")}
        </Button>
        <span className="summary-rule" aria-hidden="true" />
      </div>
      {open && (
        <div id={id} className="summary-text">
          <p className="dn-help">{t("summary-help")}</p>
          <div className="summary-body">{text}</div>
        </div>
      )}
    </div>
  );
}

/** An answer written with another model than the answer before it: the chat was switched there (#878). */
function switchedBefore(shown: StoredMessage[], i: number, chatModel: string | null): boolean {
  const m = shown[i];
  if (m === undefined || m.role !== "assistant" || m.model == null || retriedWith(shown, i, chatModel)) return false;
  const prev = shown
    .slice(0, i)
    .map((x, k) => ({ x, k }))
    .reverse()
    .find(({ x, k }) => x.role === "assistant" && !retriedWith(shown, k, chatModel));
  return prev?.x.model != null && prev.x.model !== m.model;
}

/**
 * An answer that has other versions (a Retry kept the one before it) may have been written with
 * another model for that answer only: it says nothing about which model the chat has. The last
 * answer is the exception when it was written with the chat's own model: the chat's model is
 * known, so a plain Retry after a switch still shows the switch.
 */
function retriedWith(shown: StoredMessage[], i: number, chatModel: string | null): boolean {
  let first = i;
  while (first > 0 && shown[first - 1]?.role !== "user") first -= 1;
  if ((shown[first]?.versions?.count ?? 1) <= 1) return false;
  const last = !shown.slice(i + 1).some((x) => x.role === "assistant");
  return !(last && chatModel !== null && shown[i]?.model === chatModel);
}

/** The chat's model differs from its last answer's: switched since, nothing answered yet. */
function switchedSince(messages: StoredMessage[], model: string | null): boolean {
  const shown = messages.filter((x) => x.role !== "tool" && x.role !== "system");
  const at = shown.map((x) => x.role).lastIndexOf("assistant");
  const last = shown[at];
  return model !== null && last?.model != null && last.model !== model && !retriedWith(shown, at, model);
}

function SwitchLine({ model, catalog }: { model: string | null; catalog: ModelCatalog | null }) {
  const t = useT("chat");
  const name = describeModel(model, catalog)?.text ?? model ?? "";
  return <p className="model-switch">{t("switched-to", { name })}</p>;
}

/**
 * A message the app sent to have the model repair an artifact: one line, with the report folded
 * away. The report is the artifact's own text and stays untrusted; it is shown as plain text.
 */
function FixRow({ fix, id }: { fix: FixMessage; id: Id }) {
  const t = useT("chat");
  const label =
    fix.auto !== null
      ? t("fix-auto", { kind: fix.kind, n: t.num(fix.auto.n), of: t.num(fix.auto.of) })
      : t("fix-asked", { kind: fix.kind });
  return (
    <article className="msg msg-user" aria-label={t("message-you-label")} data-testid="message-user" data-message-id={id}>
      <div className="fixrow" data-testid="fix-row">
        <div className="fixrow-line">
          <Wrench {...ICON} aria-hidden="true" />
          <span>{label}</span>
        </div>
        <details className="fixrow-details">
          <summary>{t("fix-details")}</summary>
          <pre>{fix.report}</pre>
        </details>
      </div>
    </article>
  );
}
