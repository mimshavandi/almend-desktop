// SPDX-License-Identifier: Elastic-2.0
//! How many devices a Node's licence lets it pair, and whether one more fits.
//!
//! The limits come from the licence's binding, never from constants: a licence without one
//! (formats 1 and 2) names no limit, so nothing is refused for room. The Node counts as one of
//! the computers; a phone counts only against the phones. The same decision serves `dn node
//! pair`, a desktop's pairing and a pairing through a Relay: it is made here, on the Node, so
//! it works with no internet.

use dn_sync::devices::DeviceKind;
use dn_sync::transport::PairProgress;
use serde::{Deserialize, Serialize};

/// What a licence allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    pub computers: u32,
    pub phones: u32,
}

/// What is paired now, the Node itself counted as a computer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    pub computers: u32,
    pub phones: u32,
}

impl Counts {
    /// Counts `kinds`, the members of the device list.
    pub fn of(kinds: impl IntoIterator<Item = DeviceKind>) -> Self {
        let mut counts = Self::default();
        for kind in kinds {
            match kind {
                DeviceKind::Desktop | DeviceKind::Node => counts.computers += 1,
                DeviceKind::Phone => counts.phones += 1,
            }
        }
        counts
    }
}

/// What a device is, for the limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    Computer,
    Phone,
}

impl Class {
    pub fn of(kind: DeviceKind) -> Self {
        match kind {
            DeviceKind::Desktop | DeviceKind::Node => Self::Computer,
            DeviceKind::Phone => Self::Phone,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Computer => "computer",
            Self::Phone => "phone",
        }
    }
}

/// The paired devices and the licence's limits, read together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Room {
    pub counts: Counts,
    /// `None` for a licence that names none.
    pub limits: Option<Limits>,
}

/// A pairing the licence has no room for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Full {
    /// What would have been added.
    pub class: Class,
    pub counts: Counts,
    pub limits: Limits,
}

impl Room {
    /// Whether a device of `class` fits.
    pub fn check(&self, class: Class) -> Result<(), Full> {
        let Some(limits) = self.limits else {
            return Ok(());
        };
        let fits = match class {
            Class::Computer => self.counts.computers < limits.computers,
            Class::Phone => self.counts.phones < limits.phones,
        };
        if fits {
            Ok(())
        } else {
            Err(Full {
                class,
                counts: self.counts,
                limits,
            })
        }
    }

    /// Whether no device of any kind fits: a code shown then could never be used.
    pub fn nothing_fits(&self) -> Option<Full> {
        match (self.check(Class::Computer), self.check(Class::Phone)) {
            (Err(full), Err(_)) => Some(full),
            _ => None,
        }
    }
}

impl Full {
    /// What `dn node pair` and the log say. The screens use the numbers, not this.
    pub fn message(&self) -> String {
        let (word, have, max) = match self.class {
            Class::Computer => ("computer", self.counts.computers, self.limits.computers),
            Class::Phone => ("phone", self.counts.phones, self.limits.phones),
        };
        if max == 0 {
            // Removing a device can't help: this licence has none of this kind.
            return format!("This licence doesn't include {}.", plural(word, 0));
        }
        format!(
            "This licence has room for {} {} and {} {}: {have} of {max} {} paired. Remove a \
             device with `dn node remove-device`, then pair again.",
            self.limits.computers,
            plural("computer", self.limits.computers),
            self.limits.phones,
            plural("phone", self.limits.phones),
            plural(word, max),
        )
    }

    /// The same as the pairing progress the screens read.
    pub fn progress(&self) -> PairProgress {
        PairProgress::Full {
            kind: self.class.name().into(),
            computers: self.counts.computers,
            max_computers: self.limits.computers,
            phones: self.counts.phones,
            max_phones: self.limits.phones,
        }
    }
}

fn plural(word: &str, n: u32) -> String {
    if n == 1 {
        word.into()
    } else {
        format!("{word}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use DeviceKind::{Desktop, Node, Phone};

    fn room(kinds: &[DeviceKind], limits: Option<(u32, u32)>) -> Room {
        Room {
            counts: Counts::of(kinds.iter().copied()),
            limits: limits.map(|(computers, phones)| Limits { computers, phones }),
        }
    }

    /// The Node is a computer; a phone is only a phone.
    #[test]
    fn the_node_counts_as_a_computer_and_a_phone_only_as_a_phone() {
        let c = Counts::of([Node, Desktop, Phone, Phone]);
        assert_eq!((c.computers, c.phones), (2, 2));
        assert_eq!(Counts::of([]), Counts::default());
    }

    /// 0, 1, the limit and over it, for each kind.
    #[test]
    fn a_device_fits_until_its_kind_is_full() {
        let l = Some((2, 1));
        // Only the Node: a second computer and a phone fit.
        let r = room(&[Node], l);
        assert!(r.check(Class::Computer).is_ok());
        assert!(r.check(Class::Phone).is_ok());
        // Two computers: a third is refused, a phone still fits.
        let r = room(&[Node, Desktop], l);
        let full = r.check(Class::Computer).unwrap_err();
        assert_eq!((full.counts.computers, full.limits.computers), (2, 2));
        assert!(r.check(Class::Phone).is_ok());
        assert_eq!(r.nothing_fits(), None);
        // Everything in use: nothing fits, and a code would be pointless.
        let r = room(&[Node, Desktop, Phone], l);
        assert!(r.check(Class::Computer).is_err());
        assert!(r.check(Class::Phone).is_err());
        assert!(r.nothing_fits().is_some());
        // Over the limit (a licence that lost room after devices were paired): still refused.
        let r = room(&[Node, Desktop, Desktop, Phone, Phone], l);
        assert!(r.check(Class::Computer).is_err());
        assert!(r.nothing_fits().is_some());
    }

    /// A licence that names no limit refuses nothing for room.
    #[test]
    fn a_licence_without_limits_refuses_nothing() {
        let r = room(&[Node, Desktop, Desktop, Desktop, Phone, Phone], None);
        assert!(r.check(Class::Computer).is_ok());
        assert!(r.check(Class::Phone).is_ok());
        assert_eq!(r.nothing_fits(), None);
    }

    /// The words, for the terminal and the log, in singular and plural.
    #[test]
    fn the_message_says_what_is_full_and_what_to_do() {
        let full = room(&[Node, Desktop, Phone], Some((2, 1)))
            .check(Class::Computer)
            .unwrap_err();
        assert_eq!(
            full.message(),
            "This licence has room for 2 computers and 1 phone: 2 of 2 computers paired. Remove a \
             device with `dn node remove-device`, then pair again."
        );
        let full = room(&[Node, Phone], Some((1, 1)))
            .check(Class::Phone)
            .unwrap_err();
        assert_eq!(
            full.message(),
            "This licence has room for 1 computer and 1 phone: 1 of 1 phone paired. Remove a \
             device with `dn node remove-device`, then pair again."
        );
    }

    /// When the licence has none of a kind, removing a device can't help: the words say so.
    #[test]
    fn a_kind_the_licence_doesnt_include_is_not_fixed_by_removing_a_device() {
        let full = room(&[Node], Some((2, 0))).check(Class::Phone).unwrap_err();
        assert_eq!(full.message(), "This licence doesn't include phones.");
        assert!(!full.message().contains("Remove"));
    }

    /// What the Node sends for a refusal names the kind and the numbers, and is never the
    /// catch-all a reader uses for a state it doesn't know.
    #[test]
    fn a_refusal_is_a_full_progress_never_unknown() {
        for class in [Class::Computer, Class::Phone] {
            let full = Full {
                class,
                counts: Counts {
                    computers: 2,
                    phones: 1,
                },
                limits: Limits {
                    computers: 2,
                    phones: 1,
                },
            };
            let progress = full.progress();
            assert_ne!(progress, PairProgress::Unknown);
            let json = serde_json::to_value(&progress).unwrap();
            assert_eq!(json["state"], "full");
            assert_eq!(json["kind"], class.name());
            // And it reads back as itself.
            assert_eq!(
                serde_json::from_value::<PairProgress>(json).unwrap(),
                progress
            );
        }
    }
}
