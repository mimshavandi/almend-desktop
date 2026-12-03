import { Copy, ExternalLink, LogIn } from "lucide-react";
import { useId, useRef, useState } from "react";
import { errorMessage, type ConnectEntryView, type OwnAppInput } from "../ipc/types";
import { Dialog } from "./Dialog";
import { Button, ICON, InlineMessage, TextField } from "./primitives";

type Provider = "google" | "microsoft";

/** The same checks as the app's (`OwnClientProvider::check_client_id`). */
export function clientIdProblem(provider: Provider, id: string): string | null {
  const v = id.trim();
  if (v === "") return null;
  if (provider === "google") {
    return /^[0-9]+-[a-z0-9]+\.apps\.googleusercontent\.com$/.test(v)
      ? null
      : "That doesn't look like a Google client ID. It ends in .apps.googleusercontent.com.";
  }
  return /^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$/.test(v)
    ? null
    : "That doesn't look like an Application (client) ID. It looks like 00000000-0000-0000-0000-000000000000.";
}

/** Which step fixes a sign-in failure, from the app's message for it. */
export function stepFor(provider: Provider, message: string): number | null {
  const m = message.toLowerCase();
  if (provider === "google") {
    if (m.includes("ai-powered agent") || m.includes("desktop app")) return 4;
    if (m.includes("permission") || m.includes("scope")) return 5;
    if (m.includes("client id") || m.includes("secret")) return 6;
    return null;
  }
  if (m.includes("redirect")) return 2;
  if (m.includes("permission")) return 3;
  if (m.includes("client id")) return 4;
  return null;
}

const GOOGLE = {
  project: "https://console.cloud.google.com/projectcreate",
  library: "https://console.cloud.google.com/apis/library",
  audience: "https://console.cloud.google.com/auth/audience",
  clients: "https://console.cloud.google.com/auth/clients",
};
const ENTRA = "https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade";

/**
 * The guided setup for a service that signs in with the person's own Google or Microsoft
 * app (#478; design: OwnAppSetup). One numbered page, not a wizard: the person can read
 * ahead. Nothing is saved until Sign in; the secret goes to the keychain, never to settings.
 */
export function OwnAppSetup({
  entry,
  open,
  onOpenChange,
  onOpenLink,
  onConnect,
}: {
  entry: ConnectEntryView;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onOpenLink: (url: string) => void;
  /** Adds the server with this app (`null`: the one already set up) and signs in. */
  onConnect: (app: OwnAppInput | null) => Promise<void>;
}) {
  const provider: Provider = entry.sign_in === "microsoft" ? "microsoft" : "google";
  const google = provider === "google";
  const who = google ? "Google" : "Microsoft";
  const [clientId, setClientId] = useState("");
  const [secret, setSecret] = useState("");
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const [reuse, setReuse] = useState(entry.own_app_ready);
  const [copied, setCopied] = useState("");
  const stepRefs = useRef<Record<number, HTMLHeadingElement | null>>({});
  const whyId = useId();

  const idProblem = clientIdProblem(provider, clientId);
  const ready = reuse || (clientId.trim() !== "" && idProblem === null && (!google || secret.trim() !== ""));
  const why = reuse
    ? null
    : clientId.trim() === ""
      ? "Paste the client ID first."
      : google && secret.trim() === ""
        ? "Paste the client secret too."
        : null;

  const copy = async (text: string, what: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(`Copied ${what}.`);
    } catch {
      setCopied(`Couldn't copy ${what}. Select it and copy it yourself.`);
    }
  };

  const signIn = async () => {
    setBusy(true);
    setFailed(null);
    try {
      await onConnect(reuse ? null : { client_id: clientId.trim(), client_secret: google ? secret.trim() : null });
      onOpenChange(false);
    } catch (e) {
      setFailed(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const goTo = (n: number) => {
    const h = stepRefs.current[n];
    h?.scrollIntoView({ block: "start" });
    h?.focus();
  };

  const link = (url: string, label: string) => (
    <Button
      variant="ghost"
      size="sm"
      icon={<ExternalLink {...ICON} aria-hidden="true" />}
      aria-label={`${label} (opens in your browser)`}
      onClick={() => onOpenLink(url)}
    >
      {label}
    </Button>
  );
  const copyable = (text: string, what: string) => (
    <div className="oa-copy">
      <code>{text}</code>
      <Button variant="ghost" size="sm" icon={<Copy {...ICON} aria-hidden="true" />} aria-label={`Copy ${what}`} onClick={() => void copy(text, what)}>
        Copy
      </Button>
    </div>
  );
  const step = (n: number, title: string, body: React.ReactNode) => (
    <li key={n}>
      <h3
        tabIndex={-1}
        ref={(el) => {
          stepRefs.current[n] = el;
        }}
      >
        {title}
      </h3>
      {body}
    </li>
  );

  const scopes = entry.scopes;
  const googleSteps = [
    step(1, "Create a project", <>{copyable("Almend mail", "the project name")}{link(GOOGLE.project, "Open the Google Cloud console")}</>),
    step(2, `Turn on the ${entry.service} MCP API`, link(GOOGLE.library, "Open the API library")),
    step(
      3,
      "Set up sign-in",
      <>
        <p>
          In Google Auth Platform, choose <strong>External</strong>, then under Audience select <strong>Publish app</strong> so
          it's <strong>In production</strong>. In production keeps you signed in; in testing, Google signs you out every 7 days.
        </p>
        {link(GOOGLE.audience, "Open Audience")}
      </>,
    ),
    step(
      4,
      "Create a client",
      <>
        <p>
          Application type <strong>Desktop app</strong>, and tick <strong>Use this client for an AI-powered agent</strong>. Google
          won't let its MCP servers work with a client that isn't marked.
        </p>
        {link(GOOGLE.clients, "Open Clients")}
      </>,
    ),
    step(
      5,
      scopes.length === 1 ? "Add the permission" : "Add the permissions",
      <>
        {copyable(scopes.join(" "), scopes.length === 1 ? "the scope" : "the scopes")}
        <p className="dn-help">{scopes.length === 1 ? "This only lets it read." : "These only let it read."} Nothing can be sent or changed.</p>
      </>,
    ),
  ];
  const microsoftSteps = [
    step(
      1,
      "Register an app in Microsoft Entra",
      <>
        <p>
          For supported account types, choose <strong>Personal Microsoft accounts only</strong>.
        </p>
        {link(ENTRA, "Open Microsoft Entra")}
      </>,
    ),
    step(
      2,
      "Add a platform",
      <>
        <p>
          <strong>Mobile and desktop applications</strong>, with this redirect:
        </p>
        {copyable("http://127.0.0.1", "the redirect address")}
      </>,
    ),
    step(
      3,
      "Add permissions",
      <p>
        Delegated <strong>Mail.Read</strong> and <strong>Calendars.Read</strong>. Read only: nothing can be sent or changed.
      </p>,
    ),
  ];
  const pasteStep = step(
    google ? 6 : 4,
    google ? "Paste the client here" : "Paste the Application (client) ID",
    <>
      <TextField
        label={google ? "Client ID" : "Application (client) ID"}
        value={clientId}
        onChange={(ev) => setClientId(ev.currentTarget.value)}
        error={idProblem}
        autoComplete="off"
        spellCheck={false}
        placeholder={google ? "…apps.googleusercontent.com" : "00000000-0000-0000-0000-000000000000"}
      />
      {google && (
        <TextField
          label="Client secret"
          aria-label="Google client secret, hidden"
          type="password"
          value={secret}
          onChange={(ev) => setSecret(ev.currentTarget.value)}
          autoComplete="off"
          help="Google calls this a secret, but for a desktop app it isn't one; it's saved in your keychain anyway."
        />
      )}
    </>,
  );

  const failedStep = failed === null ? null : stepFor(provider, failed);

  return (
    <Dialog
      open={open}
      onOpenChange={(o) => !busy && onOpenChange(o)}
      title={`Connect ${entry.service} with your own ${who} app`}
      testId="own-app-setup"
    >
      {reuse ? (
        <>
          <p className="dn-help">
            You set up a {who} app for another service. {entry.service} can use the same one once its API and permissions are
            added.
          </p>
          <div className="oa-actions">
            <Button variant="ghost" size="sm" onClick={() => setReuse(false)}>
              Set up another app
            </Button>
          </div>
          <ol className="oa-steps">
            {google ? [googleSteps[1], googleSteps[4]] : microsoftSteps[2]}
          </ol>
        </>
      ) : (
        <>
          <p className="dn-help">
            {who} doesn't let apps sign up on their own, so you'll make a small app in your own {who} account. It takes about 10
            minutes, once. It stays yours: your mail goes between {who} and this computer; Almend's servers never see it (your
            chat provider does, if you chat with a cloud one).
            {!google && " This needs a free Azure account: Microsoft asks for one before you can create an app."}
          </p>
          <ol className="oa-steps">
            {google ? googleSteps : microsoftSteps}
            {pasteStep}
          </ol>
        </>
      )}
      {google && (
        <InlineMessage tone="info">
          {`Google will say “Google hasn't verified this app”. That's expected: it's your own app, and Google only reviews apps that other people use. Select Advanced, then Go to your app's name. You'll see this once.`}
        </InlineMessage>
      )}
      {failed !== null && (
        <InlineMessage tone="error">
          {failed}{" "}
          {failedStep !== null && (
            <Button variant="ghost" size="sm" onClick={() => goTo(failedStep)}>
              Go to step {failedStep}
            </Button>
          )}
        </InlineMessage>
      )}
      <div className="oa-actions">
        {busy && (
          <span className="dn-help" role="status">
            Finish signing in to {who} in your browser.
            {google && " Expect “Google hasn't verified this app”: choose Advanced, then go to your app."}
          </span>
        )}
        <Button
          variant="primary"
          icon={<LogIn {...ICON} aria-hidden="true" />}
          disabled={!ready}
          loading={busy}
          aria-describedby={why !== null ? whyId : undefined}
          onClick={() => void signIn()}
        >
          {reuse ? `Use the ${who} app you set up` : `Sign in with ${who}`}
        </Button>
        {why !== null && (
          <span id={whyId} className="dn-help">
            {why}
          </span>
        )}
      </div>
      <div className="dn-visually-hidden" role="status" aria-live="polite">
        {copied}
      </div>
    </Dialog>
  );
}
