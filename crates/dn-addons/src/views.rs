//! What the app's add-on screens show and send back about consent: the dialog, its
//! permissions and the services an add-on may read. The app uses them for add-ons on this
//! computer and for add-ons on a Node.

/// The answer from the consent dialog.
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct ConsentAnswer {
    pub allowed: Vec<String>,
    #[serde(default)]
    pub chats_all: bool,
    #[serde(default)]
    pub chats_projects: Vec<dn_core::Id>,
    #[serde(default)]
    pub knowledge_projects: Vec<dn_core::Id>,
    /// A Node's dialog: the services (`mcp:<server>`) whose results the add-on may read there.
    #[serde(default)]
    pub origins: Vec<String>,
}

/// One permission on the add-on's page or in the consent dialog.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct PermissionView {
    pub permission: &'static str,
    pub asked: bool,
    pub allowed: bool,
    /// For `tools.call`: the tools the add-on listed.
    pub tools: Vec<String>,
    /// For `network`: the hosts the add-on listed.
    pub hosts: Vec<String>,
}

/// One consent dialog.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ConsentRequest {
    pub id: String,
    pub name: String,
    pub version: String,
    /// First start (true) or a new version asking for more (false).
    pub first: bool,
    pub permissions: Vec<PermissionView>,
    /// Services with data rules that its tools reach, to be asked with the rest.
    pub origins: Vec<OriginView>,
}

/// A connected service with data rules whose content an add-on may be allowed to read.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct OriginView {
    pub origin: String,
    pub service: String,
    pub granted: bool,
    /// Why a row stands as it does ("Removed from ‹Node›"), when it isn't an ordinary offer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// False for a grant in force that nothing the add-on asks for reaches any more: it is
    /// shown so it isn't dropped unseen, and it can't be kept.
    pub keepable: bool,
}

/// Whether the tool pattern `pattern` (an exact id or a prefix ending in `*`) can match a
/// tool of tool server `server`.
pub fn pattern_reaches(pattern: &str, server: &str) -> bool {
    // A tool of `server` is `mcp.<server>.<tool>`, and a tool's own name has no dot, so what
    // follows the probe must have none: `mcp.a.b.x` is a tool of `a.b`, not of `a`.
    let probe = format!("mcp.{server}.");
    let own = |rest: &str| !rest.contains('.');
    match pattern.strip_suffix('*') {
        Some(prefix) => prefix
            .strip_prefix(&probe)
            .map_or_else(|| probe.starts_with(prefix), own),
        None => pattern.strip_prefix(&probe).is_some_and(own),
    }
}
