import { FileArchive, FolderInput, FolderOpen, Plus, RefreshCw } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import type { Api } from "../ipc/commands";
import { errorMessage, type SkillInfo, type SkillRefusal, type SkillReview, type SkillsOverview } from "../ipc/types";
import { ConfirmDialog } from "./ConfirmDialog";
import { DropdownMenu } from "./DropdownMenu";
import { Badge, Button, EmptyState, ICON, InlineMessage, SearchField, Skeleton } from "./primitives";
import { SkillRefusalDialog, SkillReviewDialog } from "./SkillImport";
import { useToast } from "./toast";

/**
 * Settings › General › Skills (T-SKL-02): the built-in and the user's own skills, the
 * user's files that didn't load with their error. Add skill (top right) imports a folder, opens
 * the skills folder or reloads; the search filters by name and description.
 */
export function SkillsCard({ api, onChanged }: { api: Api; onChanged?: () => void }) {
  const toast = useToast();
  const [overview, setOverview] = useState<SkillsOverview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [reloading, setReloading] = useState(false);
  const [query, setQuery] = useState("");
  const [reviewing, setReviewing] = useState<SkillReview | null>(null);
  const [refused, setRefused] = useState<SkillRefusal | null>(null);
  const [adding, setAdding] = useState(false);
  const [source, setSource] = useState<"folder" | "zip">("folder");
  const [replacing, setReplacing] = useState(false);
  const [replaceName, setReplaceName] = useState("");
  const [importing, setImporting] = useState(false);
  const addRef = useRef<HTMLElement | null>(null);
  const [replaceBusy, setReplaceBusy] = useState(false);

  useEffect(() => {
    let alive = true;
    api
      .skillsOverview()
      .then((o) => alive && setOverview(o))
      .catch((e: unknown) => alive && setError(errorMessage(e)));
    return () => {
      alive = false;
    };
  }, [api]);

  const reload = useCallback(async () => {
    setReloading(true);
    setError(null);
    try {
      const o = await api.reloadSkills();
      setOverview(o);
      onChanged?.();
      toast({
        tone: o.problems.length > 0 ? "warning" : "success",
        title:
          o.problems.length > 0
            ? `Skills reloaded. ${o.problems.length} ${o.problems.length === 1 ? "file has" : "files have"} a problem.`
            : "Skills reloaded",
      });
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setReloading(false);
    }
  }, [api, onChanged, toast]);

  const openFolder = async () => {
    try {
      await api.openSkillsFolder();
    } catch (e) {
      toast({ tone: "error", title: errorMessage(e) });
    }
  };

  const imported = (name: string, o: SkillsOverview) => {
    setOverview(o);
    onChanged?.();
    const s = o.skills.find((x) => x.name === name);
    toast(
      s !== undefined
        ? { tone: "success", title: `Imported ${s.label}` }
        : { tone: "warning", title: `Imported ${name}, but it didn't load. See below.` },
    );
  };

  // The app holds the pick; the page never names a path. Choosing a folder checks it and shows
  // the review (or why it can't be imported); nothing is saved until Add skill.
  const importFrom = async (kind: "folder" | "zip") => {
    if (importing) return;
    setImporting(true);
    try {
      const picked = await (kind === "zip" ? api.pickSkillZip() : api.pickSkillFolder());
      if (picked === null) return;
      setSource(kind);
      if (picked.status === "refused") setRefused(picked.refusal);
      else setReviewing(picked.review);
    } finally {
      setImporting(false);
    }
  };

  const cancelReview = () => {
    setReviewing(null);
    void api.cancelSkillImport().catch((e: unknown) => toast({ tone: "error", title: errorMessage(e) }));
  };

  // Add skill in the review. A skill of the same name asks first (Replace dialog); the app
  // says so with the "exists" code and keeps the pick for the answer.
  const addSkill = async () => {
    if (reviewing === null) return;
    if (reviewing.exists) {
      // The person already has one: ask before replacing it, without a call that would only say so.
      setReplaceName(reviewing.name);
      setReviewing(null);
      setReplacing(true);
      return;
    }
    setAdding(true);
    try {
      const r = await api.importPickedSkill(false);
      setReviewing(null);
      imported(r.name, r.overview);
    } catch (e) {
      if (typeof e === "object" && e !== null && (e as { code?: string }).code === "exists") {
        setReplaceName(reviewing.name);
        setReviewing(null);
        setReplacing(true);
      } else {
        setReviewing(null);
        toast({ tone: "error", title: errorMessage(e) });
      }
    } finally {
      setAdding(false);
    }
  };

  const confirmReplace = async () => {
    setReplaceBusy(true);
    try {
      const r = await api.importPickedSkill(true);
      setReplacing(false);
      imported(r.name, r.overview);
    } catch (e) {
      // The app has used up the pick; the question is over, so say why and close it.
      setReplacing(false);
      toast({ tone: "error", title: `Couldn't replace the skill. ${errorMessage(e)}` });
    } finally {
      setReplaceBusy(false);
    }
  };

  // A built-in tool by its plain name, with the id as a tooltip; a tool server's tools by their own names.
  const tools = (t: SkillInfo["tools"]) =>
    t.length === 0 ? (
      "No tools"
    ) : (
      <>
        Tools:{" "}
        {t.map((x, i) => (
          <span key={x.id}>
            {i > 0 && ", "}
            <span title={x.id}>{x.label}</span>
          </span>
        ))}
      </>
    );

  const q = query.trim().toLowerCase();
  const all = overview?.skills ?? [];
  const shown = q === "" ? all : all.filter((s) => `${s.label} ${s.name} ${s.description}`.toLowerCase().includes(q));

  return (
    <section className="card" aria-labelledby="skills-h" data-testid="skills-card">
      <div className="card-head">
        <h2 id="skills-h">Skills</h2>
        <DropdownMenu
          label="Add skill"
          text="Add skill"
          triggerRef={addRef}
          trigger={<Plus {...ICON} aria-hidden="true" />}
          entries={[
            { kind: "item", label: "Import a skill folder…", icon: <FolderInput {...ICON} aria-hidden="true" />, failure: "Couldn't import the skill", ...(importing ? { disabled: "Importing…" } : {}), run: () => importFrom("folder") },
            { kind: "item", label: "Import a skill .zip file…", icon: <FileArchive {...ICON} aria-hidden="true" />, failure: "Couldn't import the skill", ...(importing ? { disabled: "Importing…" } : {}), run: () => importFrom("zip") },
            { kind: "item", label: "Open skills folder", icon: <FolderOpen {...ICON} aria-hidden="true" />, failure: "Couldn't open the folder", run: openFolder },
            {
              kind: "item",
              label: "Reload",
              icon: <RefreshCw {...ICON} aria-hidden="true" />,
              failure: "Couldn't reload the skills",
              ...(reloading ? { disabled: "Reloading…" } : {}),
              run: reload,
            },
          ]}
        />
      </div>
      <p className="dn-help">
        Pick a skill in the message box to change how the assistant works in that chat. A skill can only limit tools; tools
        still ask for your OK.
      </p>
      <details className="skills-how">
        <summary>How to add your own</summary>
        <p className="dn-help">
          Use Add skill, or put a folder with a <code>SKILL.md</code> in {overview?.folder ?? "your skills folder"}. The
          folder name and the <code>name</code> in the file must match.
        </p>
      </details>
      {error !== null && <InlineMessage tone="error">{error}</InlineMessage>}
      {overview === null && error === null && <Skeleton />}
      {overview !== null && overview.problems.length > 0 && (
        <div role="group" aria-labelledby="skills-problems-h" data-testid="skill-problems">
          <h3 id="skills-problems-h" className="card-subhead">
            {overview.problems.length === 1 ? "1 skill didn't load" : `${overview.problems.length} skills didn't load`}
          </h3>
          {overview.problems.map((p) => (
            <InlineMessage key={`${p.source}:${p.file}`} tone={p.source === "builtin" ? "error" : "warning"}>
              {p.source === "builtin" && "Built-in skill, please report this problem: "}
              <strong>{p.file}</strong>: {p.message}
            </InlineMessage>
          ))}
        </div>
      )}
      {overview !== null && (
        <>
          <div className="filter-bar">
            <SearchField
              label="Search skills"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape") setQuery("");
              }}
            />
          </div>
          <p className="dn-help" role="status" aria-live="polite" data-testid="skills-count">
            {q === "" ? `${all.length} ${all.length === 1 ? "skill" : "skills"}` : `${shown.length} of ${all.length} match`}
          </p>
          {shown.length === 0 && q !== "" && (
            <EmptyState
              title="No skills match"
              action={
                <Button variant="ghost" onClick={() => setQuery("")}>
                  Clear search
                </Button>
              }
            >
              Try fewer words.
            </EmptyState>
          )}
          {shown.map((s) => (
            <div className="row" key={s.name} data-testid="skill-row">
              <div className="row-main">
                <span className="row-title">
                  {s.label} <Badge>{s.source === "user" ? "Yours" : "Built in"}</Badge>
                </span>
                <span className="dn-help">{s.description}</span>
                <span className="dn-help">{tools(s.tools)}</span>
              </div>
            </div>
          ))}
        </>
      )}
      <ConfirmDialog
        open={replacing}
        onOpenChange={(o) => {
          if (!o && !replaceBusy) {
            setReplacing(false);
            void api.cancelSkillImport().catch((e: unknown) => toast({ tone: "error", title: errorMessage(e) }));
          }
        }}
        title={`Replace “${replaceName}”?`}
        confirmLabel="Replace"
        busy={replaceBusy}
        returnFocusTo={addRef}
        onConfirm={() => void confirmReplace()}
      >
        <p>
          You already have a skill with this name. Importing replaces its files with the ones in the folder you chose. The new
          files are checked the same way as any skill.
        </p>
      </ConfirmDialog>
      <SkillReviewDialog
        review={reviewing}
        source={source === "zip" ? "From a .zip file on this computer" : "From a folder on this computer"}
        busy={adding}
        onAdd={() => void addSkill()}
        onCancel={cancelReview}
        returnFocusTo={addRef}
      />
      <SkillRefusalDialog
        refusal={refused}
        onClose={() => setRefused(null)}
        onChooseAnother={() => {
          setRefused(null);
          void importFrom(source);
        }}
        returnFocusTo={addRef}
      />
    </section>
  );
}
