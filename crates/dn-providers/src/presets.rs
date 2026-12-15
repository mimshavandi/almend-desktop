//! Providers with a free API plan (#854): ready-made entries with their free limits and
//! what each does with prompts, from the provider's own pages. This list is Almend's own
//! data; nothing here is downloaded from a third party.
//!
//! A preset only fills in what the person would otherwise type. It never picks a provider,
//! switches one or rotates keys.

use serde::Serialize;

/// When every limit and data-use line below was last checked against its source.
pub const CHECKED: &str = "2026-12-14";

/// What a preset adds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PresetTarget {
    /// An OpenAI-compatible server at `base_url`, with the person's key.
    Server {
        base_url: &'static str,
        /// Only the models whose id ends with this are kept (OpenRouter's `:free`).
        model_suffix: Option<&'static str>,
    },
    /// A built-in provider's key (`byok:<provider_id>:…`).
    Provider { provider_id: &'static str },
}

/// How a data-use label is shown. The words say it; the tone only supports them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Success,
    Neutral,
    Warning,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct DataUse {
    pub tone: Tone,
    /// The Badge text.
    pub label: &'static str,
    /// The sentence after it.
    pub detail: &'static str,
}

/// Where the person said they are, for terms that differ by region.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Region {
    /// The European Economic Area, Switzerland or the United Kingdom.
    EeaChUk,
    Elsewhere,
}

/// A preset's data use: fixed, or set by the region the person gives (never guessed).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum DataUseRule {
    Fixed {
        data_use: DataUse,
    },
    Region {
        eea_ch_uk: DataUse,
        elsewhere: DataUse,
    },
}

impl DataUseRule {
    /// `None` while a region-dependent rule has no region yet.
    pub fn for_region(&self, region: Option<Region>) -> Option<DataUse> {
        match (self, region) {
            (Self::Fixed { data_use }, _) => Some(*data_use),
            (Self::Region { eea_ch_uk, .. }, Some(Region::EeaChUk)) => Some(*eea_ch_uk),
            (Self::Region { elsewhere, .. }, Some(Region::Elsewhere)) => Some(*elsewhere),
            (Self::Region { .. }, None) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    /// One line on what it offers.
    pub summary: &'static str,
    pub target: PresetTarget,
    /// Where to create a key.
    pub key_url: &'static str,
    /// The free limits, as the provider documents them.
    pub limits: &'static str,
    pub limits_source: &'static str,
    pub data_use: DataUseRule,
    pub data_use_source: &'static str,
    pub checked: &'static str,
}

const UNCLEAR: DataUse = DataUse {
    tone: Tone::Neutral,
    label: "Unclear",
    detail: "OpenRouter doesn't say what this model's host does with prompts.",
};

/// The data use shown for one OpenRouter free model (no per-host policy is published).
pub const OPENROUTER_MODEL: DataUse = UNCLEAR;

/// In the order they're listed: Gemini last, as its free use may train on prompts.
pub const PRESETS: &[Preset] = &[
    Preset {
        id: "groq",
        name: "Groq",
        summary: "Fast open models.",
        target: PresetTarget::Server {
            base_url: "https://api.groq.com/openai/v1",
            model_suffix: None,
        },
        key_url: "https://console.groq.com/keys",
        limits: "Set per account. Groq shows yours on its limits page.",
        limits_source: "https://console.groq.com/docs/rate-limits",
        data_use: DataUseRule::Fixed {
            data_use: DataUse {
                tone: Tone::Success,
                label: "Not used for training",
                detail: "Kept up to 30 days only to look into errors or abuse.",
            },
        },
        data_use_source: "https://console.groq.com/docs/your-data",
        checked: CHECKED,
    },
    Preset {
        id: "openrouter-free",
        name: "OpenRouter, free models",
        summary: "Many models in one place; only the free ones are added.",
        target: PresetTarget::Server {
            base_url: "https://openrouter.ai/api/v1",
            model_suffix: Some(":free"),
        },
        key_url: "https://openrouter.ai/keys",
        limits: "20 requests a minute, 50 a day (1,000 a day once 10 credits were bought).",
        limits_source: "https://openrouter.ai/docs/api-reference/limits",
        data_use: DataUseRule::Fixed {
            data_use: DataUse {
                tone: Tone::Neutral,
                label: "Depends on the model's host",
                detail: "OpenRouter doesn't train on it; the host of a free model may. Each model shows its host.",
            },
        },
        data_use_source: "https://openrouter.ai/docs/guides/privacy/logging",
        checked: CHECKED,
    },
    Preset {
        id: "gemini-free",
        name: "Google Gemini, free tier",
        summary: "Gemini Flash models.",
        target: PresetTarget::Provider {
            provider_id: "gemini",
        },
        key_url: "https://aistudio.google.com/apikey",
        limits: "Per model. Google shows yours in AI Studio.",
        limits_source: "https://aistudio.google.com/docs/rate-limits",
        data_use: DataUseRule::Region {
            eea_ch_uk: DataUse {
                tone: Tone::Success,
                label: "Not used for training",
                detail: "In your region, Google applies its paid-service data terms to free use.",
            },
            elsewhere: DataUse {
                tone: Tone::Warning,
                label: "Used for training, people may read it",
                detail: "Google may use your chats to improve its products, and people may read them. Don't use it for anything private.",
            },
        },
        data_use_source: "https://aistudio.google.com/docs/terms",
        checked: CHECKED,
    },
];

pub fn preset(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id == id)
}

/// The hosts OpenRouter names for one model (`GET {base}/models/{id}/endpoints`, which
/// needs no key). An empty list means OpenRouter named none. Bounded to 5 s.
pub async fn openrouter_hosts(base_url: &str, model_id: &str) -> Result<Vec<String>, String> {
    // A model id is `author/slug[:variant]`: nothing that could leave that path.
    if model_id.is_empty()
        || model_id.contains("..")
        || !model_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._:/-".contains(c))
    {
        return Err(format!("not a model id: {model_id:?}"));
    }
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .redirect(crate::same_origin_redirects())
        .build()
        .map_err(|e| e.to_string())?;
    let url = format!(
        "{}/models/{model_id}/endpoints",
        base_url.trim_end_matches('/')
    );
    let resp = client.get(url).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    let mut resp = resp;
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        if body.len() + chunk.len() > MAX_ENDPOINTS_BODY {
            return Err("the endpoints list is too large".into());
        }
        body.extend_from_slice(&chunk);
    }
    let v: serde_json::Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    Ok(hosts_from(&v))
}

/// The most read from one endpoints answer, and the most hosts kept per model.
const MAX_ENDPOINTS_BODY: usize = 256 * 1024;
const MAX_HOSTS: usize = 10;

fn hosts_from(v: &serde_json::Value) -> Vec<String> {
    let mut hosts: Vec<String> = v["data"]["endpoints"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| e["provider_name"].as_str())
        .map(|h| h.chars().take(60).collect())
        .collect();
    hosts.sort();
    hosts.dedup();
    hosts.truncate(MAX_HOSTS);
    hosts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_is_complete_and_https() {
        for p in PRESETS {
            for url in [p.key_url, p.limits_source, p.data_use_source] {
                assert!(url.starts_with("https://"), "{}: {url}", p.id);
            }
            if let PresetTarget::Server { base_url, .. } = p.target {
                crate::check_server_url(base_url).unwrap();
            }
            assert!(!p.limits.is_empty() && p.checked == CHECKED, "{}", p.id);
        }
    }

    #[test]
    fn openrouter_hosts_come_from_the_endpoints_list() {
        let v = serde_json::json!({"data": {"endpoints": [
            {"provider_name": "DeepInfra"}, {"provider_name": "Chutes"},
            {"provider_name": "DeepInfra"}, {"tag": "no-name"}
        ]}});
        assert_eq!(hosts_from(&v), ["Chutes", "DeepInfra"]);
        assert!(hosts_from(&serde_json::json!({"data": {"endpoints": []}})).is_empty());
        let many: Vec<_> = (0..30)
            .map(|i| serde_json::json!({"provider_name": format!("H{i:02}")}))
            .collect();
        assert_eq!(
            hosts_from(&serde_json::json!({"data": {"endpoints": many}})).len(),
            MAX_HOSTS
        );
    }

    #[tokio::test]
    async fn a_model_id_cant_leave_its_path() {
        for id in ["", "../keys", "a/b?x=1", "a b"] {
            assert!(
                openrouter_hosts("https://openrouter.ai/api/v1", id)
                    .await
                    .is_err(),
                "{id}"
            );
        }
    }

    #[test]
    fn gemini_is_last_and_its_label_needs_a_region() {
        let g = PRESETS.last().unwrap();
        assert_eq!(g.id, "gemini-free");
        assert_eq!(g.data_use.for_region(None), None, "never guessed");
        assert_eq!(
            g.data_use.for_region(Some(Region::Elsewhere)).unwrap().tone,
            Tone::Warning
        );
        assert_eq!(
            g.data_use.for_region(Some(Region::EeaChUk)).unwrap().tone,
            Tone::Success
        );
    }

    #[tokio::test]
    async fn an_endpoints_answer_over_256_kb_is_refused() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut c, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 2048];
            let _ = c.read(&mut buf).await;
            let body = vec![b' '; MAX_ENDPOINTS_BODY + 1];
            let head = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n",
                body.len()
            );
            let _ = c.write_all(head.as_bytes()).await;
            let _ = c.write_all(&body).await;
        });
        let e = openrouter_hosts(&base, "a/b:free").await.unwrap_err();
        assert!(e.contains("too large"), "{e}");
    }
}
