//! Data origin and retention in the app (ADR-0022): which rule an origin has, where the
//! chat model runs, and whether content may go to it.

use crate::settings::Settings;
use dn_core::model::ModelRef;
use dn_core::origin::{Locality, OriginId, Origins, Rule, rule_named};

/// The rule saved for `origin` (from its Connect entry's `data_rules`), if any.
pub fn rule_for(settings: &Settings, origin: &OriginId) -> Option<Rule> {
    settings
        .data_rules
        .get(origin.as_str())
        .and_then(|name| rule_named(name))
}

/// Where `model` runs: in this app, on a server on this computer or the local network
/// (an endpoint `dn_providers::is_local_host` accepts), or in the cloud.
pub fn locality(settings: &Settings, model: &ModelRef) -> Locality {
    match model {
        ModelRef::Local { .. } => Locality::OnDevice,
        ModelRef::Remote { endpoint_id, .. } => settings
            .remote_servers
            .iter()
            .find(|s| &s.id == endpoint_id)
            .and_then(|s| url::Url::parse(&s.base_url).ok())
            .and_then(|u| u.host_str().map(str::to_owned))
            .filter(|h| dn_providers::is_local_host(h))
            .map_or(Locality::Cloud, |_| Locality::LocalNetwork),
        ModelRef::Byok { .. } => Locality::Cloud,
    }
}

/// The first origin of `origins` whose content needs consent to go to a model at
/// `locality` and doesn't have it.
pub fn missing_consent(
    settings: &Settings,
    origins: &Origins,
    locality: Locality,
) -> Option<OriginId> {
    if !locality.needs_consent() {
        return None;
    }
    origins
        .iter()
        .map(|(id, _)| id)
        .find(|id| {
            rule_for(settings, id).is_some_and(|r| r.cloud_consent)
                && !settings.cloud_consent.contains(id.as_str())
        })
        .cloned()
}

/// The service's name for the person: the tool server's name, or the connector's.
pub fn service_name(settings: &Settings, origin: &OriginId) -> String {
    let id = origin.as_str();
    if let Some(server) = id.strip_prefix("mcp:")
        && let Some(s) = settings.mcp_servers.iter().find(|s| s.id == server)
    {
        return s.display_name.clone().unwrap_or_else(|| s.id.clone());
    }
    match id {
        "plugin:outlook" => "Outlook".into(),
        _ => id.split_once(':').map_or(id, |(_, rest)| rest).to_owned(),
    }
}

/// What the person sees when content can't go to their cloud model.
pub fn consent_message(settings: &Settings, origin: &OriginId) -> String {
    let name = service_name(settings, origin);
    format!(
        "This chat has content from {name}. Allow {name}'s content to go to your cloud \
         model in its settings under Tools, or choose a local model."
    )
}

/// The origins of a chat's stored content (messages not yet removed, and a generated
/// title): what a turn in it puts in front of the model.
pub fn chat_origins(
    db: &dn_store::Connection,
    conversation_id: dn_core::Id,
) -> dn_store::Result<Origins> {
    let mut all = dn_store::chat::get_conversation(db, conversation_id)?.title_origins;
    for m in dn_store::chat::list_messages(db, conversation_id)? {
        if !m.redacted {
            all = all.union(&m.origins);
        }
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_core::origin::Stamp;

    fn tagged(id: &str) -> Origins {
        Origins::one(
            OriginId::new(id).unwrap(),
            Stamp {
                generation: 1,
                first_at_ms: 1,
            },
        )
    }

    #[test]
    fn consent_is_needed_only_for_ruled_origins_on_a_cloud_model() {
        let mut s = Settings::default();
        let gmail = tagged("mcp:gmail");
        assert_eq!(
            missing_consent(&s, &gmail, Locality::Cloud),
            None,
            "no rule: nothing to ask"
        );
        s.data_rules
            .insert("mcp:gmail".into(), "provider_mail".into());
        assert_eq!(
            missing_consent(&s, &gmail, Locality::Cloud).map(|o| o.to_string()),
            Some("mcp:gmail".into())
        );
        assert_eq!(missing_consent(&s, &gmail, Locality::OnDevice), None);
        assert_eq!(missing_consent(&s, &gmail, Locality::LocalNetwork), None);
        s.cloud_consent.insert("mcp:gmail".into());
        assert_eq!(missing_consent(&s, &gmail, Locality::Cloud), None);
        assert!(consent_message(&s, &OriginId::new("mcp:gmail").unwrap()).contains("gmail"));
    }

    #[test]
    fn where_a_model_runs() {
        let mut s = Settings::default();
        s.remote_servers.push(
            serde_json::from_value(serde_json::json!({
                "id": "ollama", "name": "Ollama", "base_url": "http://localhost:11434/v1"
            }))
            .unwrap(),
        );
        let m = |r: &str| r.parse::<ModelRef>().unwrap();
        assert_eq!(locality(&s, &m("local:qwen")), Locality::OnDevice);
        assert_eq!(
            locality(&s, &m("remote:ollama:llama")),
            Locality::LocalNetwork
        );
        assert_eq!(locality(&s, &m("remote:gone:llama")), Locality::Cloud);
        assert_eq!(locality(&s, &m("byok:openai:gpt")), Locality::Cloud);
    }
}
