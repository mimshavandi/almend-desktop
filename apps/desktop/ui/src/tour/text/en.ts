import { PLAN_NAME } from "../../plan";
import { AI_FIRST_RUN_NOTICE } from "../../ai";
import type { TourText } from "./types";

// The approved English: the source every other language is translated from.
export const en: TourText = {
  controls: {
    downloadModel: "Download model",
    open: "Open",
    useForChat: "Use for new chats",
    setAsDefault: "Set as default",
    chat: "New chats",
    settingsPath: "Settings › General › Help and legal",
    skillSummarize: "Summarize",
    skillWriteEmail: "Write email",
  },
  steps: {
    "get-model": {
      label: "Get a model",
      title: "Download a model for this computer",
      text: "Select {downloadModel} on the recommended model. It runs on this device: nothing you type leaves it. Downloading contacts Hugging Face; your chats are never sent there. Or add a provider key instead.",
      waiting: "Waiting for you to select {downloadModel}.",
      where: "Show models",
    },
    "choose-model": {
      label: "Choose it for chat",
      title: "Choose it for chat",
      // Used only when the control isn't on screen, so it names no control: see `chooseModel`.
      text: "Your model is ready. Almend never picks one for you, so set it as the default for {chat} to answer chats with it.",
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
      text: "That card is an artifact: something you keep, like a page, a diagram or a document. Select {open} to see it next to the chat. It runs in a sealed frame, and each change you ask for is a version you can go back to.",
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
      text: "A skill changes how Almend works in one chat, such as {skillSummarize} or {skillWriteEmail}. Manage them here, then choose one in the message box.",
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
      text: `A Node is Almend running on a machine you own. It keeps your chats in sync across your devices and runs jobs while the app is closed. It's part of ${PLAN_NAME}, with a 14-day trial. Almend works fully without it.`,
      where: "Show device settings",
    },
  },
  chooseModel: {
    button: "Your model is ready. Almend never picks one for you, so select <strong>{useForChat}</strong> to answer chats with it.",
    menu: "Your model is ready. Almend never picks one for you, so open <strong>{setAsDefault}</strong> and choose <strong>{chat}</strong> to answer chats with it.",
  },
  start: {
    title: "Welcome to Almend",
    body: "Almend is an AI workspace that runs on your computer. Your chats, projects and files stay here: there's no Almend account and no Almend server, and Almend collects no usage data.",
    tour: "Take a short tour of the real app. I'll point at a control, you try it, and the tour moves on when you do. It takes a few minutes, a download can run in the background, and you can stop any time.",
    help: `${AI_FIRST_RUN_NOTICE} Almend remembers how far you got in the tour, on this computer only.`,
    take: "Take the tour",
    notNow: "Not now",
  },
  card: {
    heading: "Getting started",
    showChecklist: "Show checklist",
    collapseChecklist: "Collapse checklist",
    hide: "Hide Getting started",
    progress: (done, of) => `${done} of ${of} essentials done`,
    allDone: "The essentials are done.",
    essentials: "Essentials",
    explore: "Explore",
    startTour: "Start the tour",
    done: "Done",
    next: "Next up",
    later: (reason) => `Later: ${reason}`,
    downloading: "Downloading",
    downloadingPercent: (percent) => `Downloading · ${percent}%`,
    reasons: { needsModel: "needs a model", needsArtifact: "needs an artifact", whenToolAsks: "when a tool asks" },
  },
  coach: {
    step: (n, of) => `Step ${n} of ${of}`,
    back: "Back",
    next: "Next",
    skipForNow: "Skip for now",
    skipTour: "Skip tour",
  },
  toasts: {
    cantRead: "Couldn't read where the tour is.",
    cantSave: "Couldn't save where the tour is.",
    stopped: "Tour stopped. Replay it in {settingsPath}. Your checklist is in the sidebar.",
    hidden: "Getting started hidden. It's in {settingsPath} if you want it back.",
    undo: "Undo",
  },
  settings: {
    take: "Take the tour",
    replay: "Replay the tour",
    about:
      "A short walk through the real app: get a model, send a message, open an artifact. It doesn't change anything for you. Almend remembers how far you got, on this computer only.",
  },
};
