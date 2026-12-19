// A made-up add-on for the browser mock (`npm run dev` without Tauri), so Settings › Add-ons
// and its consent dialog can be seen without an add-on build. The real app has none unless
// an add-on build adds them.

import type { Api } from "./commands";
import type { AddonJob, AddonPermissionView, AddonSummary, HeldCall, RenderedView } from "./types";

type AddonApi = Pick<
  Api,
  | "addonsList"
  | "addonsWatch"
  | "addonDetail"
  | "addonsPendingConsent"
  | "addonConsent"
  | "addonSetPermission"
  | "addonSetOriginGrant"
  | "addonSetToolAlwaysAsk"
  | "addonSetEnabled"
  | "addonCloudConsentBegin"
  | "addonSetModelsLocalOnly"
  | "addonsStartJobs"
  | "addonsPaused"
  | "addonsSetPaused"
  | "nodeAddons"
  | "nodeAddonConsent"
  | "nodeAddonsSetPaused"
  | "addonsBudget"
  | "addonsSetBudget"
  | "addonSetJobEnabled"
  | "addonSetMissedRule"
  | "addonAnswerQuestion"
  | "addonAnswerHeld"
  | "addonViews"
  | "addonViewRender"
  | "addonViewPress"
  | "addonViewsWatch"
>;

export function mockAddons(): AddonApi {
  const now = Math.floor(Date.now() / 1000);
  let watch: (() => void) | null = null;
  let paused = false;
  let nodeAllowed = false;
  let nodePaused = false;
  let budget: number | null = null;
  let enabled = true;
  let localOnly = true;
  const perms: AddonPermissionView[] = [
    { permission: "chats.read", asked: false, allowed: false, tools: [], hosts: [] },
    { permission: "tools.call", asked: false, allowed: false, tools: ["mcp.calendar.*"], hosts: [] },
    { permission: "jobs", asked: false, allowed: false, tools: [], hosts: [] },
    { permission: "models", asked: false, allowed: false, tools: [], hosts: [] },
  ];
  const job: AddonJob = {
    id: "morning",
    name: "Morning summary",
    schedule: { kind: "daily_at", hour: 7, minute: 0 },
    enabled: true,
    missed_rule: { rule: "catch_up_once", fresh_for_secs: 6 * 3600 },
    missed_rule_is_default: true,
    proposed_rule: { rule: "catch_up_once", fresh_for_secs: 6 * 3600 },
    last_success: now - 3 * 3600,
    history: [
      {
        id: "00000000-0000-7000-8000-000000000001",
        job: { plugin: "brief", job: "morning" },
        scheduled_for: now - 6 * 3600,
        started_at: now - 3 * 3600,
        finished_at: now - 3 * 3600 + 20,
        late: true,
        covers_runs: 1,
        outcome: "succeeded",
        not_fresh: false,
        error: null,
      },
    ],
    question: null,
    running: false,
    usage: [
      { day: 20_800, runs: 1, tokens: 3_100 },
      { day: 20_799, runs: 1, tokens: 5_200 },
      { day: 20_798, runs: 0, tokens: 0 },
      { day: 20_797, runs: 2, tokens: 10_100 },
      { day: 20_796, runs: 0, tokens: 0 },
      { day: 20_795, runs: 0, tokens: 0 },
      { day: 20_794, runs: 0, tokens: 0 },
    ],
  };
  let held: HeldCall[] = [
    {
      id: "00000000-0000-7000-8000-000000000002",
      job_id: "morning",
      tool: "mcp.calendar.create_event",
      summary: "Add a reminder to your calendar",
      arguments: JSON.stringify({ title: "Review the summary", at: "09:00" }),
      arguments_sha256: "mock",
      created_at: now - 600,
    },
  ];
  const summary = (): AddonSummary => ({
    id: "brief",
    name: "Daily brief",
    version: "1.2.0",
    state: enabled ? "running" : "off",
    reason: null,
    needs_consent: perms.some((p) => !p.asked),
    waiting: held.length,
    has_jobs: true,
    cloud_refused: null,
    cloud_review: false,
    budget_reached: null,
  });
  return {
    addonsList: async () => [summary()],
    addonsWatch: async (f) => {
      watch = f;
      return null;
    },
    addonDetail: async () => ({
      summary: summary(),
      permissions: perms.map((p) => ({ ...p })),
      chats_all: true,
      chats_projects: [],
      knowledge_projects: [],
      tools: [],
      jobs: [{ ...job }],
      held,
      models_local_only: localOnly,
      cloud_covers_background: false,
    }),
    addonsPendingConsent: async () =>
      perms.some((p) => !p.asked)
        ? [
            {
              id: "brief",
              name: "Daily brief",
              version: "1.2.0",
              first: perms.every((p) => !p.asked),
              permissions: perms.filter((p) => !p.asked).map((p) => ({ ...p })),
            },
          ]
        : [],
    addonConsent: async (_id, asked, answer) => {
      for (const p of perms) {
        if (asked.includes(p.permission)) {
          p.asked = true;
          p.allowed = answer.allowed.includes(p.permission);
        }
      }
      return null;
    },
    addonSetOriginGrant: async () => null,
    addonSetPermission: async (_id, permission, on) => {
      const p = perms.find((x) => x.permission === permission);
      if (p !== undefined) p.allowed = on;
      return null;
    },
    addonSetToolAlwaysAsk: async () => null,
    addonSetEnabled: async (_id, on) => {
      enabled = on;
      return null;
    },
    addonCloudConsentBegin: async () => ({
      token: "mock-consent",
      chat_provider: "OpenAI",
      background_provider: "Google Gemini",
    }),
    addonSetModelsLocalOnly: async (_id, on) => {
      localOnly = on;
      return null;
    },
    addonsStartJobs: async () => null,
    addonsPaused: async () => paused,
    addonsSetPaused: async (p) => {
      paused = p;
      return null;
    },
    nodeAddons: async () => ({
      node: "Home server",
      jobs_paused: nodePaused,
      addons: [
        {
          id: "triage",
          name: "Inbox triage",
          version: "1.0.0",
          state: "running",
          reason: null,
          needs_consent: !nodeAllowed,
          has_jobs: true,
          allowed_from: nodeAllowed ? { device: "Work laptop", removed: false, at: now } : null,
          consent: {
            id: "triage",
            name: "Inbox triage",
            version: "1.0.0",
            first: true,
            permissions: [
              { permission: "memory", asked: false, allowed: false, tools: [], hosts: [] },
              { permission: "jobs", asked: false, allowed: false, tools: [], hosts: [] },
            ],
          },
          kept: [],
          shown: {
            manifest_sha256: "a".repeat(64),
            version: "1.0.0",
            requests: [
              { permission: "memory", request_sha256: "b".repeat(64) },
              { permission: "jobs", request_sha256: "c".repeat(64) },
            ],
          },
        },
      ],
    }),
    nodeAddonsSetPaused: async (p) => {
      nodePaused = p;
      return p;
    },
    nodeAddonConsent: async () => {
      nodeAllowed = true;
      return null;
    },
    addonsBudget: async () => ({ tokens: budget, used_today: 0, suggested: 12_400, reached_at: null }),
    addonsSetBudget: async (tokens) => {
      budget = tokens;
      return null;
    },
    addonSetJobEnabled: async (_id, _job, on) => {
      if (on && budget === null) {
        throw {
          code: "budget_required",
          message: "Set a daily token budget before turning on a job, so background jobs can't use more than you planned.",
        };
      }
      job.enabled = on;
      return null;
    },
    addonSetMissedRule: async (_id, _job, rule) => {
      job.missed_rule = rule ?? job.proposed_rule;
      job.missed_rule_is_default = rule === null;
      return null;
    },
    addonAnswerQuestion: async () => null,
    addonAnswerHeld: async (id) => {
      held = held.filter((h) => h.id !== id);
      watch?.();
      return null;
    },
    addonViews: async () => [
      { addon: "brief", addon_name: "Brief", view: "today", title: "Morning brief", placement: "sidebar" },
    ],
    addonViewRender: async () => meetingBrief,
    addonViewPress: async (_addon, _view, verb) =>
      verb.verb === "choose_model"
        ? { open: "model_choice", slot: verb.slot }
        : verb.verb === "open_mail_thread"
          ? { open: "link", url: `https://mail.example/t/${verb.thread}` }
          : { open: "addon_setting", addon: "brief", key: verb.verb === "open_addon_setting" ? verb.key : "" },
    addonViewsWatch: async () => null,
  };
}

/** The morning brief as the app draws it: one meeting, as AddonView's blocks (made-up names). */
const meetingBrief: RenderedView = {
  title: "Morning brief",
  blocks: [
    {
      kind: "section",
      title: "H2 roadmap workshop",
      subtitle: "Wed 19 May \u00b7 10:00\u201313:00 \u00b7 Harbourline office",
      blocks: [
        {
          kind: "items",
          items: [
            {
              title: "Ruben Osei",
              subtitle: "Last mail: Driver app staging access \u00b7 12 May",
              reason: null,
              badges: ["Organiser"],
              actions: [
                {
                  kind: "verb",
                  verb: { verb: "open_mail_thread", server: "gmail", thread: "18c2f" },
                  label: "Open",
                  available: true,
                },
              ],
            },
            {
              title: "Anja Kowalski",
              subtitle: "No mail with them in the last 7 days",
              reason: null,
              badges: ["Not answered"],
              actions: [],
            },
          ],
        },
        {
          kind: "model_text",
          model: "local:qwen3-8b",
          local: true,
          source: "your mail",
          complete: false,
          lines: [
            ["Ruben Osei, you're waiting for", "access to the driver-app staging environment, needed by Thursday"],
            ["Anja Kowalski, waiting for you", "whether the legal changes fit into v2 before Monday"],
          ],
        },
      ],
    },
  ],
};
