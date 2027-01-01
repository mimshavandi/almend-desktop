import { ArrowLeft, FilePlus, FileText, Trash2 } from "lucide-react";
import { ConfirmDialog } from "./ConfirmDialog";
import { DataDefinitions } from "./DataDefinitions";
import { SearchModelNeeded } from "./BetterSearch";
import { useCallback, useEffect, useId, useRef, useState } from "react";
import type { Api } from "../ipc/commands";
import {
  errorMessage,
  PROJECT_INSTRUCTIONS_MAX,
  PROJECT_NAME_MAX,
  type Id,
  type Project,
  type ProjectFile,
} from "../ipc/types";
import { useT } from "../messages/useT";
import { formatBytes } from "./LocalModels";
import { Button, ICON, IconButton, InlineMessage, Skeleton, TextField } from "./primitives";
import type { SettingsTarget } from "./ProjectHome";
import { counted } from "./projectText";
import { useToast } from "./toast";

/** Unsaved edits of a project's name and instructions, kept while the user looks elsewhere. */
export interface ProjectDraft {
  name: string;
  instructions: string;
}

type Load<T> = { kind: "loading" } | { kind: "ready"; value: T } | { kind: "error"; message: string };

/**
 * A new project: only a name is asked for; nothing is stored until "Create project".
 */
export function NewProjectView({ api, onCreated }: { api: Api; onCreated: (p: Project) => void }) {
  const t = useT("projects");
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  useEffect(() => inputRef.current?.focus(), []);

  const create = async () => {
    const n = name.trim();
    if (n === "") {
      setError(t("projects-name-missing"));
      inputRef.current?.focus();
      return;
    }
    setBusy(true);
    try {
      onCreated(await api.createProject(n));
    } catch (e) {
      setError(errorMessage(e));
      inputRef.current?.focus();
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="settings" aria-labelledby="new-project-h">
      <div className="settings-column project-page" data-testid="new-project">
        <h1 id="new-project-h">{t("projects-new")}</h1>
        <p className="dn-help">{t("projects-what")}</p>
        <form
          className="card project-form"
          noValidate
          onSubmit={(e) => {
            e.preventDefault();
            void create();
          }}
        >
          <TextField
            ref={inputRef}
            label={t("projects-name-label")}
            value={name}
            maxLength={PROJECT_NAME_MAX}
            error={error}
            onChange={(e) => {
              setName(e.target.value);
              if (error !== null) setError(null);
            }}
          />
          <div className="project-form-actions">
            <Button type="submit" variant="primary" loading={busy} disabled={busy}>
              {t("projects-create")}
            </Button>
          </div>
        </form>
      </div>
    </section>
  );
}

/**
 * Project settings (#1141): the name and standing instructions, the files and the data
 * definitions, and deleting the project. The project's chats are on its home. Deleting acts
 * at once and offers Undo (handled by the app).
 */
export function ProjectSettings({
  api,
  project,
  draft,
  focus,
  onDraft,
  onSaved,
  onBack,
  onDelete,
  onFilesChanged,
}: {
  api: Api;
  project: Project;
  draft: ProjectDraft | null;
  /** The card the person came for: it scrolls into view and takes focus. */
  focus?: SettingsTarget | undefined;
  onDraft: (d: ProjectDraft | null) => void;
  onSaved: (p: Project) => void;
  /** Back to the project's home. */
  onBack: () => void;
  onDelete: () => void;
  onFilesChanged: () => void;
}) {
  const t = useT("projects");
  const toast = useToast();
  const name = draft?.name ?? project.name;
  const instructions = draft?.instructions ?? project.instructions;
  const dirty = draft !== null && (draft.name !== project.name || draft.instructions !== project.instructions);
  const [nameError, setNameError] = useState<string | null>(null);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const nameRef = useRef<HTMLInputElement>(null);
  const instructionsId = useId();
  const countId = useId();
  const over = instructions.length > PROJECT_INSTRUCTIONS_MAX;
  const headingRef = useRef<HTMLHeadingElement>(null);

  const cardsRef = useRef<HTMLDivElement>(null);
  const [leaving, setLeaving] = useState(false);
  const goBack = () => (dirty ? setLeaving(true) : onBack());

  // A project's settings opened: reset messages and move focus to the card asked for, or to
  // the heading (the view changed). The instructions go to their field.
  useEffect(() => {
    setNameError(null);
    setSaveError(null);
    const target =
      focus === "details"
        ? document.getElementById(instructionsId)
        : focus === undefined
          ? headingRef.current
          : cardsRef.current?.querySelector<HTMLElement>(`[data-card="${focus}"] h2`);
    if (target instanceof HTMLElement && target.tagName === "H2") target.tabIndex = -1;
    target?.focus();
    if (focus !== undefined) target?.scrollIntoView?.({ block: "start" });
  }, [project.id, focus, instructionsId]);

  const edit = (d: Partial<ProjectDraft>) => {
    setSaveError(null);
    onDraft({ name, instructions, ...d });
  };

  const save = async () => {
    if (name.trim() === "") {
      setNameError(t("projects-name-missing"));
      nameRef.current?.focus();
      return;
    }
    if (over) {
      setSaveError(t("projects-instructions-too-long", { max: t.num(PROJECT_INSTRUCTIONS_MAX, { group: true }) }));
      return;
    }
    setSaving(true);
    try {
      const p = await api.updateProject(project.id, name, instructions);
      onDraft(null);
      onSaved(p);
      toast({ tone: "success", title: t("projects-saved-toast") });
    } catch (e) {
      // The draft stays, so nothing typed is lost.
      setSaveError(errorMessage(e));
    } finally {
      setSaving(false);
    }
  };

  return (
    <section
      className="settings"
      aria-labelledby={`${instructionsId}-title`}
      onKeyDown={(e) => {
        // Escape goes back, through the same guard as the Back button. A menu or dialog that
        // takes the key has already handled it (and said so with preventDefault).
        if (e.key === "Escape" && !e.defaultPrevented && !e.nativeEvent.isComposing && !leaving) goBack();
      }}
    >
      <div className="settings-column project-page" data-testid="project-settings">
        <Button
          variant="ghost"
          size="sm"
          className="project-back"
          icon={<ArrowLeft {...ICON} aria-hidden="true" />}
          onClick={goBack}
        >
          {project.name}
        </Button>
        <div className="project-head">
          <div>
            <h1 id={`${instructionsId}-title`} className="project-title" ref={headingRef} tabIndex={-1}>
              {t("projects-settings-title")}
            </h1>
            <p className="dn-help">{project.name}</p>
          </div>
        </div>

        <div className="project-cards" ref={cardsRef}>
        <form
          className="card project-form"
          data-card="details"
          aria-labelledby={`${instructionsId}-h`}
          noValidate
          onSubmit={(e) => {
            e.preventDefault();
            void save();
          }}
        >
          <h2 id={`${instructionsId}-h`}>{t("projects-details")}</h2>
          <TextField
            ref={nameRef}
            label={t("projects-name-label")}
            value={name}
            maxLength={PROJECT_NAME_MAX}
            error={nameError}
            onChange={(e) => {
              setNameError(null);
              edit({ name: e.target.value });
            }}
          />
          <div className={`dn-field${over ? " is-invalid" : ""}`}>
            <label htmlFor={instructionsId}>{t("projects-instructions-label")}</label>
            <textarea
              id={instructionsId}
              className="project-instructions"
              rows={6}
              value={instructions}
              aria-invalid={over || undefined}
              aria-describedby={countId}
              placeholder={t("projects-instructions-example")}
              onChange={(e) => edit({ instructions: e.target.value })}
            />
            <span id={countId} className={over ? "dn-field-error" : "dn-field-help"}>
              {t("projects-instructions-count", {
                used: t.num(instructions.length, { group: true }),
                max: t.num(PROJECT_INSTRUCTIONS_MAX, { group: true }),
              })}
            </span>
          </div>
          {saveError !== null && <InlineMessage tone="error">{t("projects-save-error", { reason: saveError })}</InlineMessage>}
          <div className="project-form-actions">
            {dirty && (
              <span className="dn-help" role="status">
                {t("projects-unsaved")}
              </span>
            )}
            <Button type="submit" variant={dirty ? "primary" : "secondary"} loading={saving} disabled={saving}>
              {t("projects-save")}
            </Button>
          </div>
        </form>

        <div data-card="files">
          <ProjectFiles api={api} projectId={project.id} onChanged={onFilesChanged} />
        </div>

        <div data-card="definitions">
          <DataDefinitions api={api} projectId={project.id} />
        </div>
        </div>

        <section className="card project-danger">
          <div className="row">
            <div className="row-main">
              <span className="dn-help">
                {t("projects-delete-warning")}
              </span>
            </div>
            <div className="row-actions">
              <Button variant="danger" icon={<Trash2 {...ICON} aria-hidden="true" />} onClick={onDelete}>
                {t("projects-delete")}
              </Button>
            </div>
          </div>
        </section>
      </div>
      <ConfirmDialog
        open={leaving}
        onOpenChange={setLeaving}
        title={t("projects-leave-title")}
        confirmLabel={t("projects-leave-discard")}
        cancelLabel={t("projects-leave-keep")}
        onConfirm={() => {
          setLeaving(false);
          onDraft(null);
          onBack();
        }}
      >
        {t("projects-leave-text")}
      </ConfirmDialog>
    </section>
  );
}

function ProjectFiles({ api, projectId, onChanged }: { api: Api; projectId: Id; onChanged: () => void }) {
  const t = useT("projects");
  const toast = useToast();
  const [files, setFiles] = useState<Load<ProjectFile[]>>({ kind: "loading" });
  const [adding, setAdding] = useState(false);
  const [skipped, setSkipped] = useState<{ name: string; reason: string }[]>([]);
  // Files left out of search because they hold a key, token or password (#1244). The index
  // runs a moment after a file is added, so it is read again then.
  const [unsearchable, setUnsearchable] = useState<string[]>([]);
  const addRef = useRef<HTMLButtonElement>(null);
  const headingId = useId();

  const load = useCallback(async () => {
    setFiles({ kind: "loading" });
    try {
      setFiles({ kind: "ready", value: await api.listProjectFiles(projectId) });
    } catch (e) {
      setFiles({ kind: "error", message: errorMessage(e) });
    }
  }, [api, projectId]);

  const [unsearchableError, setUnsearchableError] = useState<string | null>(null);
  const indexTimer = useRef<number | undefined>(undefined);
  const loadUnsearchable = useCallback(async () => {
    try {
      setUnsearchable(await api.listUnsearchableFiles(projectId));
      setUnsearchableError(null);
    } catch (e) {
      setUnsearchableError(errorMessage(e));
    }
  }, [api, projectId]);

  useEffect(() => {
    setSkipped([]);
    void load();
    void loadUnsearchable();
    return () => window.clearTimeout(indexTimer.current);
  }, [load, loadUnsearchable]);

  const add = async () => {
    setAdding(true);
    setSkipped([]);
    try {
      const r = await api.addProjectFiles(projectId);
      if (r.cancelled) return;
      setSkipped(r.skipped);
      // Indexing runs after the files are added: look again once it has had a moment.
      window.clearTimeout(indexTimer.current);
      indexTimer.current = window.setTimeout(() => void loadUnsearchable(), 2000);
      if (r.added.length > 0) {
        setFiles((f) => (f.kind === "ready" ? { kind: "ready", value: [...f.value, ...r.added] } : f));
        toast({
          tone: "success",
          title: r.added.length === 1 ? t("projects-files-added-one", { name: r.added[0]?.name ?? "" }) : t("projects-files-added-many", counted(t, r.added.length)),
        });
        onChanged();
      }
    } catch (e) {
      toast({ tone: "error", title: t("projects-files-add-error", { reason: errorMessage(e) }) });
    } finally {
      setAdding(false);
      addRef.current?.focus();
    }
  };

  const remove = async (f: ProjectFile) => {
    try {
      await api.removeProjectFile(projectId, f.id);
    } catch (e) {
      toast({ tone: "error", title: t("projects-files-remove-error", { reason: errorMessage(e) }) });
      return;
    }
    setFiles((s) => (s.kind === "ready" ? { kind: "ready", value: s.value.filter((x) => x.id !== f.id) } : s));
    void loadUnsearchable();
    // The row is gone: keep focus in the section.
    addRef.current?.focus();
    onChanged();
    toast({
      tone: "info",
      title: t("projects-files-removed", { name: f.name }),
      duration: 10_000,
      action: {
        label: t("projects-files-undo"),
        onAction: () => {
          void api
            .restoreProjectFile(projectId, f.id)
            .then(() => {
              onChanged();
              return load();
            })
            .catch((e: unknown) => toast({ tone: "error", title: t("projects-files-restore-error", { reason: errorMessage(e) }) }));
        },
      },
    });
  };

  return (
    <section className="card" aria-labelledby={headingId} data-testid="project-files">
      <div className="project-section-head">
        <h2 id={headingId}>{t("projects-files-title")}</h2>
        <Button
          ref={addRef}
          icon={<FilePlus {...ICON} aria-hidden="true" />}
          loading={adding}
          disabled={adding}
          onClick={() => void add()}
        >
          {t("projects-files-add")}
        </Button>
      </div>
      <p className="dn-help">{t("projects-files-help")}</p>
      <SearchModelNeeded api={api} hasFiles={files.kind === "ready" && files.value.length > 0} />
      {unsearchableError !== null && (
        <InlineMessage tone="warning">{t("projects-files-unsearchable-error", { reason: unsearchableError })}</InlineMessage>
      )}
      {unsearchable.length > 0 && (
        <InlineMessage tone="warning">
          {t("projects-files-unsearchable", counted(t, unsearchable.length))}
          <ul className="project-skipped">
            {unsearchable.map((n) => (
              <li key={n}>{n}</li>
            ))}
          </ul>
        </InlineMessage>
      )}
      {skipped.length > 0 && (
        <InlineMessage tone="warning">
          {t("projects-files-skipped", counted(t, skipped.length))}
          <ul className="project-skipped">
            {skipped.map((s, i) => (
              <li key={`${s.name}-${i}`}>
                {t("projects-files-skipped-item", { name: s.name, reason: s.reason })}
              </li>
            ))}
          </ul>
        </InlineMessage>
      )}
      {files.kind === "loading" && (
        <ul className="project-list" aria-busy="true" aria-label={t("projects-files-loading")}>
          {[60, 45].map((w) => (
            <li key={w} className="project-file">
              <Skeleton width={`${w}%`} />
            </li>
          ))}
        </ul>
      )}
      {files.kind === "error" && (
        <InlineMessage
          tone="error"
          action={
            <Button size="sm" onClick={() => void load()}>
              {t("projects-retry")}
            </Button>
          }
        >
          {t("projects-files-load-error", { reason: files.message })}
        </InlineMessage>
      )}
      {files.kind === "ready" && files.value.length === 0 && (
        <p className="dn-help project-empty">{t("projects-files-empty")}</p>
      )}
      {files.kind === "ready" && files.value.length > 0 && (
        <ul className="project-list">
          {files.value.map((f) => (
            <li key={f.id} className="project-file" data-testid="project-file">
              <FileText {...ICON} aria-hidden="true" />
              <div className="row-main">
                <span className="project-file-name" title={f.name}>
                  {f.name}
                </span>
                <span className="dn-help" title={f.source_path ?? undefined}>
                  {formatBytes(f.size)}
                </span>
              </div>
              <IconButton size="sm" label={t("projects-files-remove", { name: f.name })} onClick={() => void remove(f)}>
                <Trash2 {...ICON} aria-hidden="true" />
              </IconButton>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
