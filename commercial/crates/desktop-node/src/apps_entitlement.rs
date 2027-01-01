// SPDX-License-Identifier: Elastic-2.0
//! Whether this computer may install an artifact as an app (ADR-0024 §7, ADR-0013 §6).
//!
//! The answer is the licence of this computer's Node, the same one Settings › Plan shows: the
//! active Node's own licence when this computer is the Node, or the paired Node's, asked now.
//! A valid licence is entitled; anything else is not, with the reason. A computer with no
//! Node is not entitled. The check happens at install only: an app already installed keeps
//! opening if the licence later ends (ADR-0024 §7).

use crate::host::AppState;
use crate::node::NodeOverview;
use crate::node_role::RoleView;
use dn_licence::Status;
use std::sync::Arc;

/// Why an install is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotEntitled {
    /// This computer is neither a Node nor paired with one.
    NoNode,
    /// A Node is paired and didn't answer, so its licence couldn't be read.
    NodeUnreachable,
    /// The licence isn't valid: missing, ended or unusable.
    Licence(Status),
}

/// The answer, from what the two views say.
pub fn decide(role: &RoleView, overview: Option<&NodeOverview>) -> Result<(), NotEntitled> {
    if let RoleView::Active { licence, .. } = role {
        return if licence.allows_use() {
            Ok(())
        } else {
            Err(NotEntitled::Licence(licence.clone()))
        };
    }
    let Some(o) = overview.filter(|o| o.paired.is_some()) else {
        return Err(NotEntitled::NoNode);
    };
    match o.status.as_ref().and_then(|s| s.licence.as_ref()) {
        Some(l) if l.allows_use() => Ok(()),
        Some(l) => Err(NotEntitled::Licence(l.clone())),
        // The Node answered without a licence (an older Node) or didn't answer.
        None => Err(NotEntitled::NodeUnreachable),
    }
}

/// Reads the two views and decides. Rust side of the check: the screen only shows the result.
pub async fn check(state: &Arc<AppState>) -> Result<(), NotEntitled> {
    let role = crate::node_role::status(state)
        .await
        .map_err(|_| NotEntitled::NoNode)?;
    if matches!(role, RoleView::Active { .. }) {
        return decide(&role, None);
    }
    let overview = crate::node::overview(state).await.ok();
    decide(&role, overview.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::PairedNode;
    use dn_licence::Kind;
    use dn_sync::transport::NodeStatus;

    fn valid() -> Status {
        Status::Valid {
            kind: Kind::Trial,
            licensee: "a@example.com".into(),
            expires_at: Some(9),
        }
    }
    fn ended() -> Status {
        Status::Ended {
            kind: Kind::Trial,
            licensee: "a@example.com".into(),
            ended_at: 1,
        }
    }
    fn overview(paired: bool, status: Option<NodeStatus>) -> NodeOverview {
        NodeOverview {
            paired: paired.then(|| PairedNode {
                name: "n".into(),
                address: String::new(),
                paired_at: 0,
                last_reached_at: None,
            }),
            this_computer: "c".into(),
            online: status.is_some(),
            status,
            devices: Vec::new(),
            problem: None,
            sync: crate::node_sync::SyncStatus::default(),
        }
    }

    #[test]
    fn the_active_nodes_own_licence_decides() {
        assert_eq!(
            decide(
                &RoleView::Active {
                    licence: valid(),
                    network: false
                },
                None
            ),
            Ok(())
        );
        assert_eq!(
            decide(
                &RoleView::Active {
                    licence: ended(),
                    network: false
                },
                None
            ),
            Err(NotEntitled::Licence(ended()))
        );
        assert_eq!(
            decide(
                &RoleView::Active {
                    licence: Status::Missing,
                    network: false
                },
                None
            ),
            Err(NotEntitled::Licence(Status::Missing))
        );
    }

    #[test]
    fn no_node_is_not_entitled() {
        assert_eq!(decide(&RoleView::NotActive, None), Err(NotEntitled::NoNode));
        assert_eq!(
            decide(&RoleView::NotActive, Some(&overview(false, None))),
            Err(NotEntitled::NoNode)
        );
    }

    #[test]
    fn a_paired_nodes_licence_decides_and_silence_is_not_entitled() {
        let with = |l: Option<Status>| {
            overview(
                true,
                Some(NodeStatus {
                    name: "n".into(),
                    version: "0".into(),
                    secret_store: "s".into(),
                    secret_store_label: "s".into(),
                    protected_at_rest: true,
                    devices: 1,
                    reachable_from_outside: None,
                    licence: l,
                }),
            )
        };
        assert_eq!(
            decide(&RoleView::NotActive, Some(&with(Some(valid())))),
            Ok(())
        );
        assert_eq!(
            decide(&RoleView::NotActive, Some(&with(Some(ended())))),
            Err(NotEntitled::Licence(ended()))
        );
        assert_eq!(
            decide(&RoleView::NotActive, Some(&with(None))),
            Err(NotEntitled::NodeUnreachable)
        );
        assert_eq!(
            decide(&RoleView::NotActive, Some(&overview(true, None))),
            Err(NotEntitled::NodeUnreachable)
        );
    }
}
