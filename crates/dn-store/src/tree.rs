//! A chat's messages as a tree (ADR-0007 Amendment A): each message follows its parent,
//! and messages with the same parent are versions of one turn.
//!
//! Everything here is a pure function of the rows, read in `(created_at, id)` order, so two
//! devices holding the same rows build the same tree, whatever order the rows arrived in.
//!
//! - A row's **effective parent** is its stored `parent_id` when that row is here and sorts
//!   strictly before it; `''` is the chat's first message. Otherwise (NULL, a parent that
//!   isn't here, or one that doesn't sort before it) it is derived: the row just before it.
//!   Every effective parent sorts before its child, so the tree has no cycle.
//! - The **shown path** starts at the first message and, at each fork, takes the version
//!   chosen on this device, or else the newest. A choice naming a message that is gone ends
//!   the path there: a delete never promotes a hidden version.

use std::collections::{HashMap, HashSet};

/// The fields of one row the tree needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub id: String,
    pub created_at: i64,
    /// As stored: `None` derives it, `Some("")` is the chat's first message.
    pub parent_id: Option<String>,
}

/// The key of a fork in `store_message_choice`: the parent's id, or `''` for the first
/// message.
pub const ROOT: &str = "";

/// A chat's rows with their effective parents, in `(created_at, id)` order.
pub struct Tree {
    nodes: Vec<Node>,
    /// The effective parent of each row, by index; `None` for the first message.
    parent: Vec<Option<usize>>,
    /// Each fork's rows, oldest first, keyed by the parent's index (`None` = root).
    children: HashMap<Option<usize>, Vec<usize>>,
    at: HashMap<String, usize>,
}

impl Tree {
    pub fn new(mut nodes: Vec<Node>) -> Self {
        nodes.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
        let at: HashMap<String, usize> = nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.id.clone(), i))
            .collect();
        let parent: Vec<Option<usize>> = nodes
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let derived = i.checked_sub(1);
                match n.parent_id.as_deref() {
                    Some(ROOT) => None,
                    Some(p) => match at.get(p) {
                        Some(&j) if j < i => Some(j),
                        _ => derived,
                    },
                    None => derived,
                }
            })
            .collect();
        let mut children: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
        for (i, p) in parent.iter().enumerate() {
            children.entry(*p).or_default().push(i);
        }
        Self {
            nodes,
            parent,
            children,
            at,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    fn index(&self, id: &str) -> Option<usize> {
        self.at.get(id).copied()
    }

    /// The effective parent of `id`: `Some(ROOT)` for the first message, `None` if `id` isn't
    /// here.
    pub fn parent_of(&self, id: &str) -> Option<&str> {
        let i = self.index(id)?;
        Some(self.parent[i].map_or(ROOT, |p| self.nodes[p].id.as_str()))
    }

    /// The versions of the turn `id` belongs to, oldest first (`id` included).
    pub fn siblings(&self, id: &str) -> Vec<&str> {
        let Some(i) = self.index(id) else {
            return vec![];
        };
        self.children[&self.parent[i]]
            .iter()
            .map(|&k| self.nodes[k].id.as_str())
            .collect()
    }

    /// The rows that follow `key` (a parent id, or [`ROOT`]), oldest first.
    pub fn children_of(&self, key: &str) -> Vec<&str> {
        let p = if key == ROOT {
            None
        } else {
            match self.index(key) {
                Some(i) => Some(i),
                None => return vec![],
            }
        };
        self.children
            .get(&p)
            .map(|v| v.iter().map(|&k| self.nodes[k].id.as_str()).collect())
            .unwrap_or_default()
    }

    /// `id` and every row below it, by effective parent.
    pub fn descendants(&self, id: &str) -> Vec<&str> {
        let Some(start) = self.index(id) else {
            return vec![];
        };
        let mut out = vec![];
        let mut stack = vec![start];
        while let Some(i) = stack.pop() {
            out.push(self.nodes[i].id.as_str());
            if let Some(kids) = self.children.get(&Some(i)) {
                stack.extend(kids.iter().copied());
            }
        }
        out
    }

    /// The shown path. `choices` maps a fork's key to the version chosen there. With
    /// versions off it is every row in order, as before versions existed.
    pub fn shown_path(&self, choices: &HashMap<String, String>, versions_on: bool) -> Vec<&str> {
        if !versions_on {
            return self.nodes.iter().map(|n| n.id.as_str()).collect();
        }
        let mut out = vec![];
        let mut seen = HashSet::new();
        let mut at: Option<usize> = None;
        loop {
            let Some(kids) = self.children.get(&at) else {
                break;
            };
            let key = at.map_or(ROOT, |p| self.nodes[p].id.as_str());
            let next = match choices.get(key) {
                Some(chosen) => match kids.iter().find(|&&k| self.nodes[k].id == *chosen) {
                    Some(&k) => k,
                    // The chosen version is gone: show none rather than promote another.
                    None => break,
                },
                None => *kids.last().expect("a fork has a row"),
            };
            // Every effective parent sorts first, so this can't repeat; a backstop all the same.
            if !seen.insert(next) {
                break;
            }
            out.push(self.nodes[next].id.as_str());
            at = Some(next);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(id: &str, at: i64, parent: Option<&str>) -> Node {
        Node {
            id: id.into(),
            created_at: at,
            parent_id: parent.map(Into::into),
        }
    }

    fn none() -> HashMap<String, String> {
        HashMap::new()
    }

    #[test]
    fn rows_written_before_versions_read_as_today() {
        let t = Tree::new(vec![n("b", 2, None), n("a", 1, None), n("c", 3, None)]);
        assert_eq!(t.shown_path(&none(), true), ["a", "b", "c"]);
        assert_eq!(t.parent_of("a"), Some(ROOT));
        assert_eq!(t.parent_of("c"), Some("b"));
    }

    #[test]
    fn an_edit_is_a_sibling_and_the_newest_is_shown() {
        let t = Tree::new(vec![
            n("u1", 1, Some("")),
            n("a1", 2, Some("u1")),
            n("u2", 3, Some("a1")),
            n("a2", 4, Some("u2")),
            n("u2b", 5, Some("a1")),
            n("a2b", 6, Some("u2b")),
        ]);
        assert_eq!(t.shown_path(&none(), true), ["u1", "a1", "u2b", "a2b"]);
        assert_eq!(t.siblings("u2"), ["u2", "u2b"]);
        let chosen = HashMap::from([("a1".to_owned(), "u2".to_owned())]);
        assert_eq!(t.shown_path(&chosen, true), ["u1", "a1", "u2", "a2"]);
        // Versions off: every row in order, as before.
        assert_eq!(t.shown_path(&none(), false).len(), 6);
    }

    #[test]
    fn a_choice_of_a_deleted_version_promotes_none() {
        let t = Tree::new(vec![n("u1", 1, Some("")), n("u1b", 2, Some(""))]);
        let gone = HashMap::from([(ROOT.to_owned(), "deleted".to_owned())]);
        assert!(t.shown_path(&gone, true).is_empty());
    }

    #[test]
    fn a_stored_parent_that_doesnt_sort_first_is_derived_so_there_is_no_cycle() {
        // N (minor 10, slow clock) stores parent L, but sorts before L; L is a NULL row.
        let t = Tree::new(vec![
            n("a", 1, Some("")),
            n("n", 2, Some("l")),
            n("l", 3, None),
        ]);
        assert_eq!(t.parent_of("n"), Some("a"));
        assert_eq!(t.parent_of("l"), Some("n"));
        assert_eq!(t.shown_path(&none(), true), ["a", "n", "l"]);
    }

    #[test]
    fn devices_with_the_same_rows_agree_whatever_order_they_arrived_in() {
        let rows = vec![
            n("a", 1, None),
            n("b", 2, None),
            n("c", 3, Some("b")),
            n("d", 4, Some("b")),
            n("late", 2, None), // an old row that arrives last on one device
            n("e", 5, Some("late")),
        ];
        let mut other = rows.clone();
        other.reverse();
        let (x, y) = (Tree::new(rows), Tree::new(other));
        assert_eq!(x.shown_path(&none(), true), y.shown_path(&none(), true));
        for id in ["a", "b", "c", "d", "late", "e"] {
            assert_eq!(x.parent_of(id), y.parent_of(id), "{id}");
            assert_eq!(x.siblings(id), y.siblings(id), "{id}");
        }
    }

    #[test]
    fn descendants_follow_effective_parents_only() {
        let t = Tree::new(vec![
            n("u1", 1, Some("")),
            n("a1", 2, Some("u1")),
            n("u2", 3, Some("a1")),
            n("a2", 4, Some("u2")),
            n("u2b", 5, Some("a1")),
        ]);
        let mut d = t.descendants("u2");
        d.sort_unstable();
        assert_eq!(d, ["a2", "u2"]);
    }

    #[test]
    fn a_missing_stored_parent_is_derived() {
        let t = Tree::new(vec![n("a", 1, Some("")), n("b", 2, Some("gone"))]);
        assert_eq!(t.parent_of("b"), Some("a"));
    }
}
