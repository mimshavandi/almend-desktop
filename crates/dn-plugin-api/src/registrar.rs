//! What an add-on registers (ADR-0013 §2): tools, skills, background jobs and a settings
//! panel. Everything is declared once, in `Plugin::register`; nothing is added later.

use crate::error::{ErrorKind, PluginError};
use crate::host::Host;
use crate::id::check_name;
use crate::manifest::{Permission, PluginManifest, risk_floor};
use crate::schedule::{LocalNow, MissedRunRule, Schedule};
use crate::settings::SettingsPanel;
use crate::view::{ViewDecl, ViewHandler};
use crate::{BoxFuture, Id, RiskTier, ToolResult, Untrusted};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The longest a job may run, in seconds, whatever it declares.
pub const MAX_JOB_BUDGET_SECS: u64 = 60 * 60;

/// A tool the add-on offers, as the model and the approval prompt see it.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolDecl {
    /// The tool's name within the add-on, `[a-z][a-z0-9_]*`. Its capability id is
    /// `plugin.<add-on id>.<name>`.
    pub name: String,
    /// A short title for approval prompts and Settings.
    pub title: String,
    /// What the tool does, for the model and for the user.
    pub description: String,
    /// JSON Schema of the arguments.
    pub input_schema: serde_json::Value,
    /// JSON Schema of structured output, if any.
    pub output_schema: Option<serde_json::Value>,
    /// The tier the add-on declares (at least [`risk_floor`], which is `read` for every
    /// tool, ADR-0013 §9.1). Its handler's `Host` is limited to this tier: a `read` tool
    /// can't write or reach the network, a `low_write` tool can write only the add-on's own
    /// data. The user can make the tool ask more often; that never widens its access.
    pub risk: RiskTier,
    /// An argument whose value makes a write idempotent, so a retry replays the first
    /// result instead of repeating the side effect.
    pub idempotency_key_field: Option<String>,
    /// The tool always needs a fresh approval (ADR-0013 §9.4), for tools that act for the
    /// user in a way that can't be taken back: sending a message, answering an invitation,
    /// paying. The host then offers no standing permission for it, always holds a job's
    /// call to it, and runs it only after a person allowed that one call. No setting can
    /// remove the mark. Set it with [`ToolDecl::requiring_approval`].
    #[serde(default)]
    pub approval_required: bool,
}

impl ToolDecl {
    /// A tool taking an object of arguments described by `input_schema`.
    pub fn new(
        name: impl Into<String>,
        title: impl Into<String>,
        description: impl Into<String>,
        input_schema: serde_json::Value,
        risk: RiskTier,
    ) -> Self {
        Self {
            name: name.into(),
            title: title.into(),
            description: description.into(),
            input_schema,
            output_schema: None,
            risk,
            idempotency_key_field: None,
            approval_required: false,
        }
    }

    /// Marks the tool as always needing a fresh approval (see
    /// [`ToolDecl::approval_required`]).
    pub fn requiring_approval(mut self) -> Self {
        self.approval_required = true;
        self
    }
}

/// What a tool handler gets for one call.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct ToolInput {
    /// The arguments. The model wrote them, so they are untrusted.
    pub arguments: Untrusted<serde_json::Value>,
    /// Cancelled when the user stops the run.
    pub cancel: CancelToken,
}

impl ToolInput {
    /// The input for one call (built by the host).
    pub fn new(arguments: serde_json::Value, cancel: CancelToken) -> Self {
        Self {
            arguments: Untrusted::new(arguments),
            cancel,
        }
    }
}

/// Runs calls of one tool. The `Host` it gets is limited to the tool's tier.
pub trait ToolHandler: Send + Sync {
    /// Runs one call.
    fn call<'a>(
        &'a self,
        host: &'a Host,
        input: ToolInput,
    ) -> BoxFuture<'a, Result<ToolResult, PluginError>>;
}

/// A background job, as the add-on declares it.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobDecl {
    /// The job's id within the add-on, `[a-z][a-z0-9_]*`.
    pub id: String,
    /// Its name in Settings and in held-approval prompts.
    pub name: String,
    /// When it runs.
    pub schedule: Schedule,
    /// The missed-run rule the add-on proposes; the user can change it.
    pub missed_run: MissedRunRule,
    /// The longest one run may take, in seconds (at most [`MAX_JOB_BUDGET_SECS`]). The
    /// host stops the job when it runs out.
    pub budget_secs: u64,
    /// The job's tier (ADR-0013 §9.1). Its `Host` is limited like a tool handler's of the
    /// same tier: a `read` job can't write or reach the network, a `low_write` job can
    /// write only its own data. Set it with [`JobDecl::with_tier`].
    ///
    /// `None` keeps the access jobs had before tiers: read and write, the network, and
    /// tools up to `sensitive`. That allowance ends at the next major version (#300); the
    /// conformance kit warns about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<RiskTier>,
}

impl JobDecl {
    /// A job with the default missed-run rule (`catch_up_once`, fresh for `fresh_for_secs`).
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        schedule: Schedule,
        fresh_for_secs: u64,
        budget_secs: u64,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            schedule,
            missed_run: MissedRunRule::CatchUpOnce { fresh_for_secs },
            budget_secs,
            tier: None,
        }
    }

    /// Declares the job's tier (see [`JobDecl::tier`]).
    pub fn with_tier(mut self, tier: RiskTier) -> Self {
        self.tier = Some(tier);
        self
    }

    /// Proposes another missed-run rule.
    pub fn with_missed_run(mut self, rule: MissedRunRule) -> Self {
        self.missed_run = rule;
        self
    }
}

/// A cancel flag shared between the host and a running handler or job. The host sets it
/// when the user stops the run, pauses all jobs, the time budget ends, or data is deleted;
/// the host also stops waiting for the handler then.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    /// A token that isn't cancelled.
    pub fn new() -> Self {
        Self::default()
    }

    /// Cancels it (host side).
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// True once cancelled. A long job should check this between steps.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// What a job knows about the run it is in.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct JobContext {
    /// The job's id.
    pub job_id: String,
    /// This run.
    pub run: Id,
    /// The scheduled time this run is for, Unix seconds.
    pub scheduled_for: i64,
    /// When the job last finished successfully, Unix seconds, if ever. A late run should
    /// cover everything since then ("since Tuesday 07:00").
    pub last_success: Option<i64>,
    /// True when this run catches up on missed runs.
    pub late: bool,
    /// How many runs this one covers (1 when it is on time).
    pub covers_runs: u64,
    /// When the time budget ends, Unix seconds.
    pub deadline: i64,
    /// Cancelled when the run must stop.
    pub cancel: CancelToken,
    /// The scheduler's time when the run started, Unix seconds: the same clock that decided
    /// the run was due. A job uses it for "now" rather than reading its own.
    pub now: i64,
    /// The person's time zone as an IANA name (`Europe/Berlin`), the one the scheduler and
    /// the usage by local day follow: on desktop this computer's, on a Node its configured
    /// zone. `None` when the system's zone has no IANA name.
    pub time_zone: Option<String>,
    /// `now` on the person's clock: local date, weekday and time of day, computed by the
    /// host with its time zone database exactly as the scheduler computes due times. Known
    /// even when the zone has no IANA name (its rules are still known). `None` only when the
    /// host gave no time ([`JobContext::with_time`]).
    pub local: Option<LocalNow>,
}

impl JobContext {
    /// The context of one run (built by the host).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        job_id: impl Into<String>,
        run: Id,
        scheduled_for: i64,
        last_success: Option<i64>,
        late: bool,
        covers_runs: u64,
        deadline: i64,
        cancel: CancelToken,
    ) -> Self {
        Self {
            job_id: job_id.into(),
            run,
            scheduled_for,
            last_success,
            late,
            covers_runs,
            deadline,
            cancel,
            now: scheduled_for,
            time_zone: None,
            local: None,
        }
    }

    /// With the scheduler's time, the person's time zone and the local time (set by the
    /// host; until then `now` is the scheduled time and the zone and local time unknown).
    pub fn with_time(mut self, now: i64, time_zone: Option<String>, local: LocalNow) -> Self {
        self.now = now;
        self.time_zone = time_zone;
        self.local = Some(local);
        self
    }
}

/// How a job's run ended, when it didn't fail.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobOutcome {
    /// It did its work.
    Done,
    /// "Not now": the job couldn't do its work yet (the mail it waits for hasn't arrived,
    /// say). It isn't a run and isn't a failure. The same scheduled time runs again, late,
    /// at `until` (Unix seconds), or as soon as quiet hours and pause-all allow after it.
    /// The host moves `until` to at least a minute from now, and never past the job's next
    /// scheduled time: that one runs instead.
    Defer {
        /// When to try again, Unix seconds.
        until: i64,
    },
}

/// Runs a background job.
pub trait JobHandler: Send + Sync {
    /// Runs once. A job reports to the user only through notifications.
    fn run<'a>(
        &'a self,
        host: &'a Host,
        ctx: &'a JobContext,
    ) -> BoxFuture<'a, Result<JobOutcome, PluginError>>;
}

/// A skill, as `SKILL.md` text. The host parses it with the same parser and rules as the
/// user's own skills: `allowed-tools` only narrows, and it can't take a built-in skill's
/// name. Its source shows as the add-on's name.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillDecl {
    /// The whole `SKILL.md`, front matter included.
    pub skill_md: String,
}

impl SkillDecl {
    /// A skill from its `SKILL.md` text.
    pub fn new(skill_md: impl Into<String>) -> Self {
        Self {
            skill_md: skill_md.into(),
        }
    }
}

/// A registered tool.
#[derive(Clone)]
pub struct RegisteredTool {
    /// `plugin.<add-on id>.<name>`.
    pub capability_id: String,
    /// The declaration.
    pub decl: ToolDecl,
    /// The handler.
    pub handler: Arc<dyn ToolHandler>,
}

/// A registered job.
#[derive(Clone)]
pub struct RegisteredJob {
    /// The declaration.
    pub decl: JobDecl,
    /// The handler.
    pub handler: Arc<dyn JobHandler>,
}

/// A registered view.
#[derive(Clone)]
pub struct RegisteredView {
    /// The declaration.
    pub decl: ViewDecl,
    /// The handler, run at the `read` tier.
    pub handler: Arc<dyn ViewHandler>,
}

/// The most views one add-on can register.
pub const MAX_VIEWS: usize = 10;

/// The most kept time records ([`Registrar::kept_time`]) one add-on can declare.
pub const MAX_KEPT_TIMES: usize = 4;

/// The latest time a kept time record may hold: the end of the year 9999, Unix seconds.
pub const MAX_KEPT_TIME: i64 = 253_402_300_799;

/// Whether `value` is something a kept time record may hold: a Unix time in seconds, as
/// plain decimal digits, from 0 to [`MAX_KEPT_TIME`]. Anything else is deleted like any
/// other secret.
pub fn is_kept_time(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 12
        && value.bytes().all(|b| b.is_ascii_digit())
        && value.parse::<i64>().is_ok_and(|t| t <= MAX_KEPT_TIME)
}

/// Everything one add-on registered.
#[derive(Clone, Default)]
pub struct Registrations {
    /// Its tools.
    pub tools: Vec<RegisteredTool>,
    /// Its skills.
    pub skills: Vec<SkillDecl>,
    /// Its background jobs.
    pub jobs: Vec<RegisteredJob>,
    /// Its settings panel, if any.
    pub settings: Option<SettingsPanel>,
    /// Its views (ADR-0013 §9.3).
    pub views: Vec<RegisteredView>,
    /// Its secrets that hold only a time and that "Delete all local data" keeps
    /// ([`Registrar::kept_time`]).
    pub kept_times: Vec<String>,
}

/// Collects an add-on's registrations, checking each one as it comes.
pub struct Registrar {
    manifest: PluginManifest,
    floor: RiskTier,
    out: Registrations,
}

impl Registrar {
    /// A registrar for an add-on with this (already validated) manifest. Built by the host.
    pub fn new(manifest: &PluginManifest) -> Self {
        Self {
            floor: risk_floor(manifest),
            manifest: manifest.clone(),
            out: Registrations::default(),
        }
    }

    /// The lowest tier this add-on's tools may declare ([`risk_floor`]).
    pub fn risk_floor(&self) -> RiskTier {
        self.floor
    }

    /// Registers a tool and returns its capability id. Refuses a bad or repeated name, an
    /// empty description, a schema that isn't an object schema, and a tier below the floor.
    pub fn tool(
        &mut self,
        decl: ToolDecl,
        handler: Arc<dyn ToolHandler>,
    ) -> Result<String, PluginError> {
        check_name("tool name", &decl.name)?;
        if self.out.tools.iter().any(|t| t.decl.name == decl.name) {
            return Err(PluginError::invalid(format!(
                "The tool `{}` is registered twice",
                decl.name
            )));
        }
        if decl.title.trim().is_empty() || decl.description.trim().is_empty() {
            return Err(PluginError::invalid(format!(
                "The tool `{}` needs a title and a description",
                decl.name
            )));
        }
        if decl.input_schema.get("type").and_then(|t| t.as_str()) != Some("object") {
            return Err(PluginError::invalid(format!(
                "The tool `{}` needs an input schema of type `object`",
                decl.name
            )));
        }
        if decl.risk < self.floor {
            return Err(PluginError::invalid(format!(
                "The tool `{}` declares the `{}` tier, but {} holds permissions that make \
                 every tool at least `{}`",
                decl.name,
                tier_name(decl.risk),
                self.manifest.name,
                tier_name(self.floor)
            )));
        }
        if let Some(f) = &decl.idempotency_key_field {
            check_name("idempotency field", f)?;
        }
        let capability_id = self.manifest.id.tool_capability_id(&decl.name);
        self.out.tools.push(RegisteredTool {
            capability_id: capability_id.clone(),
            decl,
            handler,
        });
        Ok(capability_id)
    }

    /// Registers a skill. The host parses it when it loads the add-on.
    pub fn skill(&mut self, skill: SkillDecl) -> Result<(), PluginError> {
        if skill.skill_md.trim().is_empty() {
            return Err(PluginError::invalid("A skill can't be empty"));
        }
        self.out.skills.push(skill);
        Ok(())
    }

    /// Registers a background job. Needs the `jobs` permission in the manifest; the job is
    /// still off until the user turns it on.
    pub fn job(&mut self, decl: JobDecl, handler: Arc<dyn JobHandler>) -> Result<(), PluginError> {
        if !self.manifest.asks_for(Permission::Jobs) {
            return Err(PluginError::new(
                ErrorKind::PermissionDenied,
                format!(
                    "{} registers the job `{}` without asking for the `jobs` permission",
                    self.manifest.name, decl.id
                ),
            ));
        }
        check_name("job id", &decl.id)?;
        if self.out.jobs.iter().any(|j| j.decl.id == decl.id) {
            return Err(PluginError::invalid(format!(
                "The job `{}` is registered twice",
                decl.id
            )));
        }
        if decl.name.trim().is_empty() {
            return Err(PluginError::invalid(format!(
                "The job `{}` has no name",
                decl.id
            )));
        }
        decl.schedule.validate()?;
        decl.missed_run.validate()?;
        if decl.budget_secs == 0 || decl.budget_secs > MAX_JOB_BUDGET_SECS {
            return Err(PluginError::invalid(format!(
                "The job `{}` needs a time budget between 1 and {MAX_JOB_BUDGET_SECS} seconds",
                decl.id
            )));
        }
        self.out.jobs.push(RegisteredJob { decl, handler });
        Ok(())
    }

    /// Registers the settings panel. An add-on has at most one.
    pub fn settings(&mut self, panel: SettingsPanel) -> Result<(), PluginError> {
        if self.out.settings.is_some() {
            return Err(PluginError::invalid("An add-on has one settings panel"));
        }
        panel.validate()?;
        self.out.settings = Some(panel);
        Ok(())
    }

    /// Registers a view (ADR-0013 §9.3). Its handler runs at the `read` tier. Refuses a bad
    /// or repeated id, an empty or long title, and more than [`MAX_VIEWS`] views.
    pub fn view(
        &mut self,
        decl: ViewDecl,
        handler: Arc<dyn ViewHandler>,
    ) -> Result<(), PluginError> {
        check_name("view id", &decl.id)?;
        if self.out.views.iter().any(|v| v.decl.id == decl.id) {
            return Err(PluginError::invalid(format!(
                "The view `{}` is registered twice",
                decl.id
            )));
        }
        if decl.title.trim().is_empty()
            || decl.title.chars().count() > 60
            || decl.title.chars().any(crate::view::hidden)
        {
            return Err(PluginError::invalid(format!(
                "The view `{}` needs a title of 1 to 60 characters, with no control or \
                 text-direction characters",
                decl.id
            )));
        }
        if self.out.views.len() >= MAX_VIEWS {
            return Err(PluginError::invalid(format!(
                "An add-on can register at most {MAX_VIEWS} views"
            )));
        }
        self.out.views.push(RegisteredView { decl, handler });
        Ok(())
    }

    /// Declares the secret `name` as a time record that "Delete all local data" keeps: for a
    /// licence's latest time seen, so a clock set back after Delete all can't bring an ended
    /// licence back. It must hold nothing personal: only a Unix time in seconds. The host keeps
    /// it only while its value passes [`is_kept_time`], and deletes it like any other secret
    /// otherwise. Refuses a bad or repeated name and more than [`MAX_KEPT_TIMES`].
    pub fn kept_time(&mut self, name: &str) -> Result<(), PluginError> {
        check_name("secret name", name)?;
        if self.out.kept_times.iter().any(|k| k == name) {
            return Err(PluginError::invalid(format!(
                "The kept time `{name}` is declared twice"
            )));
        }
        if self.out.kept_times.len() >= MAX_KEPT_TIMES {
            return Err(PluginError::invalid(format!(
                "An add-on can keep at most {MAX_KEPT_TIMES} time records through Delete all"
            )));
        }
        self.out.kept_times.push(name.to_owned());
        Ok(())
    }

    /// What was registered (host side, after `Plugin::register` returned).
    pub fn finish(self) -> Registrations {
        self.out
    }
}

fn tier_name(t: RiskTier) -> &'static str {
    match t {
        RiskTier::Read => "read",
        RiskTier::LowWrite => "low_write",
        RiskTier::ExternalWrite => "external_write",
        RiskTier::Destructive => "destructive",
        RiskTier::Sensitive => "sensitive",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ErrorKind, PluginId};

    fn registrar() -> Registrar {
        Registrar::new(&PluginManifest::new(
            PluginId::new("clock").unwrap(),
            "Clock",
            "1.0.0",
        ))
    }

    #[test]
    fn kept_times_are_checked_names_once_each_and_few() {
        let mut r = registrar();
        r.kept_time("licence_seen").unwrap();
        for bad in ["", "Seen", "licence.seen", "licence_seen"] {
            assert_eq!(
                r.kept_time(bad).unwrap_err().kind,
                ErrorKind::InvalidInput,
                "{bad}"
            );
        }
        for n in ["a", "b", "c"] {
            r.kept_time(n).unwrap();
        }
        let e = r.kept_time("d").unwrap_err();
        assert!(e.message.contains("at most 4"), "{e:?}");
        assert_eq!(r.finish().kept_times, ["licence_seen", "a", "b", "c"]);
    }

    #[test]
    fn a_kept_time_holds_plain_digits_up_to_the_year_9999() {
        for ok in ["0", "1800000000", "253402300799"] {
            assert!(is_kept_time(ok), "{ok}");
        }
        for not in [
            "",
            " 1800000000",
            "1800000000\n",
            "+1800000000",
            "-1",
            "1.5",
            "253402300800",
            "0000000000001",
            "jo@example.com",
        ] {
            assert!(!is_kept_time(not), "{not:?}");
        }
    }
}
