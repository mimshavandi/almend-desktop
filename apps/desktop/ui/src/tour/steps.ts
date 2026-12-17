// What each checklist item says and points at (design: FirstRunGuide). Almend's own static
// strings only: a coachmark never shows model output, a file name or text anyone wrote.

import { AI_FIRST_RUN_NOTICE } from "../ai";
import type { ItemId } from "./model";

export interface StepCopy {
  /** Checklist label. */
  label: string;
  /** Coachmark title. */
  title: string;
  /** Coachmark text. */
  text: string;
  /** "Waiting for you to …": set for steps the person does for real; look steps leave it out. */
  waiting?: string;
  /** Where the control is, for "Show …" when it isn't on screen. */
  where: string;
}

export const COPY: Record<ItemId, StepCopy> = {
  "get-model": {
    label: "Get a model",
    title: "Download a model for this computer",
    text: "Select Download model on the recommended model. It runs on this device: nothing you type leaves it. Downloading contacts Hugging Face; your chats are never sent there. Or add a provider key instead.",
    waiting: "Waiting for you to select Download model.",
    where: "Show models",
  },
  "choose-model": {
    label: "Choose it for chat",
    title: "Choose it for chat",
    // Used only when the control isn't on screen, so it names none: see `coachText`.
    text: "Your model is ready. Almend never picks one for you, so set it as the default for Chat to answer chats with it.",
    waiting: "Waiting for you to choose it.",
    where: "Show models",
  },
  "first-message": {
    label: "Send your first message",
    title: "Send your first message",
    text: "Type something, or try “Make a simple to-do list web page where I can add items and tick them off.” Press Enter to send. It goes to the model you chose. Almend never sends anything for you.",
    waiting: "Waiting for you to send it.",
    where: "Show the message box",
  },
  "open-artifact": {
    label: "Open the artifact",
    title: "Open the artifact",
    text: "That card is an artifact: something you keep, like a page, a diagram or a document. Select Open to see it next to the chat. It runs in a sealed frame, and each change you ask for is a version you can go back to.",
    waiting: "Waiting for you to open it.",
    where: "Show the chat",
  },
  projects: {
    label: "Chats and projects",
    title: "Chats and projects",
    text: "A project keeps related chats together, with instructions and files that apply to all of them. Every chat is saved on this computer.",
    where: "Show projects",
  },
  tools: {
    label: "Tools and approvals",
    title: "Tools and approvals",
    text: "Tools let a model do more than write, like reading a file. Almend asks before a tool acts, and you can allow it once or deny it. Add tool servers here.",
    where: "Show Tools",
  },
  approval: {
    label: "See an approval",
    title: "That was an approval",
    text: "Almend asked before the tool acted, and your choice is logged on this card.",
    where: "Show the chat",
  },
  memory: {
    label: "Memory",
    title: "Memory",
    text: "Almend can remember what matters to you, in a short list you can read and change. It never saves health details, money matters, ID numbers or passwords.",
    where: "Show Memory",
  },
  skills: {
    label: "Skills",
    title: "Skills",
    text: "A skill changes how Almend works in one chat, such as Summarize or Write email. Manage them here, then choose one in the message box.",
    where: "Show Skills",
  },
  dictate: {
    label: "Dictate",
    title: "Dictate with your voice",
    text: "Select the microphone, or use its shortcut, and speak. Your words go into the message box and nothing is sent: you read them, change them and press Enter. Speech is turned into text on this computer. The first time, Almend asks you to download a speech model.",
    where: "Show the message box",
  },
  node: {
    label: "Your Node",
    title: "Your Node",
    text: "A Node is Almend running on a machine you own. It keeps your chats in sync across your devices and runs jobs while the app is closed. It's a Pro feature, with a 14-day trial. Almend works fully without it.",
    where: "Show Node settings",
  },
};

/**
 * The text of "Choose it for chat" for the control that is really there: the row shows a button
 * ("Use for Chat") when Chat is the only task left for the model, and a menu ("Set as default")
 * when more are. The control says which it is in `data-tour-control` (SetDefault.tsx).
 * The names are bold, as in the design. driver.js sets a step's text as HTML, so these are fixed
 * strings with `<strong>` only: nothing from the app, a person or a model is ever put in them.
 */
const CHOOSE_MODEL_TEXT = {
  button: "Your model is ready. Almend never picks one for you, so select <strong>Use for Chat</strong> to answer chats with it.",
  menu: "Your model is ready. Almend never picks one for you, so open <strong>Set as default</strong> and choose <strong>Chat</strong> to answer chats with it.",
} as const;

/** The coachmark's text for `id` (HTML: see above), given the control it points at (null when it isn't on screen). */
export function coachText(id: ItemId, control: Element | null): string {
  if (id === "choose-model") {
    const form = control?.getAttribute("data-tour-control");
    if (form === "button" || form === "menu") return CHOOSE_MODEL_TEXT[form];
  }
  return COPY[id].text;
}

/** Items that need the person to do something; the rest are looks, done with Next. */
export const ACTION: ReadonlySet<ItemId> = new Set<ItemId>(["get-model", "choose-model", "first-message", "open-artifact"]);

/** The attribute a real control carries to be pointed at: `data-tour="<id>"`. */
export const target = (id: ItemId) => `[data-tour="${id}"]`;

export const START_TEXT = {
  title: "Welcome to Almend",
  body: "Almend is an AI workspace that runs on your computer. Your chats, projects and files stay here: there's no Almend account and no Almend server, and Almend collects no usage data.",
  tour: "Take a short tour of the real app. I'll point at a control, you try it, and the tour moves on when you do. It takes a few minutes, a download can run in the background, and you can stop any time.",
  help: `${AI_FIRST_RUN_NOTICE} Almend remembers how far you got in the tour, on this computer only.`,
};
