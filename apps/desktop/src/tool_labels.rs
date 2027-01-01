//! Plain names for the built-in tools, for the skill list: "Tools: Artifacts, Contrast check"
//! instead of "artifact.*, contrast.check". One map; a built-in without a label fails a test.
//! A tool server's tools keep the server's own names (`mcp.*` patterns are shown as they are).

use serde::Serialize;

/// Capability id (or pattern) → what the person reads. Keep sorted by id.
pub const LABELS: &[(&str, &str)] = &[
    ("artifact.*", "Artifacts"),
    ("artifact.create", "Create artifacts"),
    ("artifact.rewrite", "Rewrite artifacts"),
    ("artifact.update", "Update artifacts"),
    ("artifact.view", "View artifacts"),
    ("blocks.show", "Show blocks"),
    ("contrast.check", "Contrast check"),
    ("data.aggregate", "Data figures"),
    ("data.profile", "Data profile"),
    ("files.create", "Make files"),
    ("memory.recall", "Look up memories"),
    ("memory.search_chats", "Search chats"),
];

/// The plain name of a built-in tool id or pattern, when it has one.
pub fn label(id: &str) -> Option<&'static str> {
    LABELS.iter().find(|(k, _)| *k == id).map(|(_, v)| *v)
}

/// A tool a skill allows: the id as written in the skill, and what to show for it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SkillTool {
    pub id: String,
    pub label: String,
}

/// An allowed-tools list as the list shows it: a built-in's plain name, else the id itself.
pub fn skill_tools(ids: &[String]) -> Vec<SkillTool> {
    ids.iter()
        .map(|id| SkillTool {
            id: id.clone(),
            label: label(id).unwrap_or(id).to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn labelled(id: &str) -> bool {
        label(id).is_some()
    }

    /// Ids a tool server or add-on owns are named by their owner.
    fn owned_elsewhere(id: &str) -> bool {
        id.starts_with("mcp.") || id.starts_with("plugin.")
    }

    #[test]
    fn the_map_is_sorted_and_has_no_duplicates() {
        let ids: Vec<_> = LABELS.iter().map(|(k, _)| *k).collect();
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(ids, sorted);
    }

    #[test]
    fn every_built_in_capability_has_a_label() {
        for id in [
            dn_tools::contrast::CAPABILITY_ID,
            dn_data::tool::CAPABILITY_ID,
            dn_data::tool::AGGREGATE_CAPABILITY_ID,
            crate::chat_search::CAPABILITY_ID,
            crate::recall::CAPABILITY_ID,
            "artifact.create",
            "artifact.update",
            "artifact.rewrite",
        ] {
            assert!(
                labelled(id),
                "{id} needs a plain name in tool_labels::LABELS"
            );
        }
    }

    #[test]
    fn every_tool_the_default_assistant_and_the_bundled_skills_name_has_a_label() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills");
        let agent =
            std::fs::read_to_string(root.join("agents/assistant.default/agent.yaml")).unwrap();
        let mut in_tools = false;
        let mut agent_ids = 0;
        for line in agent.lines() {
            if line.starts_with("tools:") {
                in_tools = true;
            } else if in_tools && !line.starts_with(' ') && !line.is_empty() {
                in_tools = false;
            } else if in_tools && let Some(id) = line.trim().strip_prefix("- ") {
                let id = id
                    .split('#')
                    .next()
                    .unwrap_or(id)
                    .trim()
                    .trim_matches(['"', '\'']);
                agent_ids += 1;
                assert!(
                    owned_elsewhere(id) || labelled(id),
                    "agent.yaml tool {id} has no label"
                );
            }
        }
        assert!(agent_ids > 0, "agent.yaml lists tools one `- id` per line");
        let mut seen = 0;
        for dir in std::fs::read_dir(root.join("library")).unwrap() {
            let file = dir.unwrap().path().join("SKILL.md");
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            let mut in_list = false;
            for line in text.lines().skip(1).take_while(|l| *l != "---") {
                if line.starts_with("allowed-tools:") {
                    in_list = true;
                } else if in_list && let Some(id) = line.trim().strip_prefix("- ") {
                    seen += 1;
                    assert!(
                        owned_elsewhere(id) || labelled(id),
                        "{} names {id}, which has no label",
                        file.display()
                    );
                } else if in_list && !line.starts_with(' ') {
                    in_list = false;
                }
            }
        }
        assert!(seen > 0, "the bundled skills name tools");
    }

    #[test]
    fn a_skill_shows_plain_names_and_keeps_the_ids_for_everything_else() {
        let t = skill_tools(&[
            "artifact.*".into(),
            "contrast.check".into(),
            "mcp.files.read".into(),
        ]);
        let shown: Vec<_> = t.iter().map(|x| x.label.as_str()).collect();
        assert_eq!(shown, ["Artifacts", "Contrast check", "mcp.files.read"]);
        assert_eq!(t[0].id, "artifact.*");
        assert!(skill_tools(&[]).is_empty());
    }
}
