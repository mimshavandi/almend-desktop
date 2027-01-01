// SPDX-License-Identifier: Elastic-2.0
//! A desktop's signed answer to a held call (`dn-held-answer v1`, protocol minor 5; design
//! note "Connect on the Node" §3a). The connection loop has already checked that the sender
//! is a current member.
//!
//! The answer is checked (`dn_sync_engine::held_answer::verify`), then applied by
//! [`dn_sync_engine::signed::apply`] in one transaction: the signer's membership again, the nonce
//! spent, and the call moved held → approved or denied. So a nonce answers once, a removed
//! device's answer applies nothing, and two answers for one call settle it once.

use super::{Shared, lock, now_secs};
use dn_jobs::JobsError;
use dn_sync::b64;
use dn_sync::transport::Message;
use dn_sync_engine::held_answer::{self, HeldAnswer, call_sha256};
use dn_sync_engine::node_wire;
use dn_sync_engine::signed::{self, ApplyRefusal, Ctx, Nonce, signer_holds};

/// A refused answer: its code, the sentence sent with it (none for `unavailable`), and what
/// the Node's log says.
struct Refused {
    code: &'static str,
    detail: Option<String>,
    log: String,
}

impl Refused {
    fn unavailable(cause: String) -> Self {
        Self {
            code: node_wire::UNAVAILABLE,
            detail: None,
            log: cause,
        }
    }

    fn said(code: &'static str, why: impl std::fmt::Display) -> Self {
        let why = why.to_string();
        Self {
            code,
            detail: Some(why.clone()),
            log: why,
        }
    }
}

impl From<signed::Refusal> for Refused {
    fn from(r: signed::Refusal) -> Self {
        use signed::Refusal as R;
        let code = match &r {
            R::Malformed(_) => "malformed",
            R::WrongNode => "wrong_node",
            R::NotAMember => "not_a_member",
            R::SignerKind(_) => "not_a_desktop",
            R::BadSignature => "bad_signature",
            R::BeforePairing { .. } => "before_pairing",
            R::Clock { .. } => "clock",
            R::Unavailable(e) => return Self::unavailable(e.clone()),
        };
        Self::said(code, r)
    }
}

/// Why the transaction didn't apply the answer.
enum Failed {
    Apply(ApplyRefusal),
    Held(JobsError),
}

impl From<ApplyRefusal> for Failed {
    fn from(r: ApplyRefusal) -> Self {
        Self::Apply(r)
    }
}

impl From<Failed> for Refused {
    fn from(f: Failed) -> Self {
        match f {
            Failed::Apply(r) => match r.code() {
                Some(code) => Self::said(code, r),
                None => Self::unavailable(r.to_string()),
            },
            Failed::Held(e) => {
                let code = match &e {
                    JobsError::UnknownApproval => "unknown_call",
                    JobsError::NotHeld => "not_held",
                    JobsError::Withdrawn { .. } => "withdrawn",
                    JobsError::Expired => "expired",
                    JobsError::ArgumentsChanged => "call_changed",
                    _ => return Self::unavailable(e.to_string()),
                };
                Self::said(code, e)
            }
        }
    }
}

/// `HeldAnswer` from `from`. Refused, nothing changes.
pub(super) fn apply(
    shared: &Shared,
    from: &dn_sync::Device,
    message: &str,
    signature: &str,
) -> Message {
    match checked_and_applied(shared, message, signature) {
        Ok((state, signer, approval)) => {
            eprintln!(
                "dn node: {signer} answered a held call: {state} (sent by {} ({}))",
                from.name, from.id
            );
            // An allowed call runs now, once, with this answer as its approval.
            if state == "approved"
                && let Ok(id) = dn_jobs::parse_id(&approval)
            {
                tokio::spawn(shared.tools.clone().run_held(id));
            }
            Message::HeldAnswered { state }
        }
        Err(r) => {
            eprintln!(
                "dn node: a held-call answer sent by {} ({}) was refused ({}): {}",
                from.name, from.id, r.code, r.log
            );
            Message::HeldAnswerRefused {
                reason: r.code.to_owned(),
                detail: r.detail,
            }
        }
    }
}

fn checked_and_applied(
    shared: &Shared,
    message: &str,
    signature: &str,
) -> Result<(String, String, String), Refused> {
    let (Some(message), Some(signature)) = (b64::decode(message), b64::decode(signature)) else {
        return Err(Refused::said(
            "malformed",
            "the message or the signature isn't base64url",
        ));
    };
    // Too big is refused before the database is locked.
    if message.len() > held_answer::MAX_MESSAGE {
        return Err(Refused::said(
            "malformed",
            format!(
                "it's {} bytes; the most is {}",
                message.len(),
                held_answer::MAX_MESSAGE
            ),
        ));
    }
    let now_ms = dn_store::now_ms();
    let conn = lock(&shared.db);
    let ctx = Ctx {
        node: shared.keys.id(),
        devices: &conn,
        now_ms,
    };
    let (envelope, answer) = held_answer::verify(&message, &signature, &ctx)?;
    let signer = envelope.signer.to_hex();
    let mut state = None;
    let mut unreadable = None;
    signed::apply::<Failed>(
        &conn,
        &Nonce {
            signer: &signer,
            nonce: envelope.nonce,
            replaces: None,
        },
        now_ms,
        |tx| match signer_holds::<HeldAnswer>(tx, envelope.signer, envelope.signed_at) {
            Ok(holds) => holds,
            Err(e) => {
                unreadable = Some(e);
                false
            }
        },
        |_| Ok(None),
        |tx| {
            let settled = dn_jobs::held::answer_checked(
                tx,
                &answer.approval,
                answer.allow,
                |h| {
                    call_sha256(
                        &h.id.to_string(),
                        &h.tool,
                        &h.arguments,
                        &super::held_origins(&h.origins),
                    ) == answer.call_sha256
                },
                &signer,
                Some(&signature),
                now_secs(),
            )
            .map_err(Failed::Held)?;
            state = Some(settled);
            Ok(())
        },
        || {},
    )
    .map_err(|f| match (f, unreadable) {
        // A device list that couldn't be read isn't a signer who left.
        (Failed::Apply(ApplyRefusal::NotAMember), Some(e)) => Refused::unavailable(e),
        (f, _) => Refused::from(f),
    })?;
    let state = state.ok_or_else(|| Refused::unavailable("the answer wrote nothing".into()))?;
    Ok((
        format!("{state:?}").to_lowercase(),
        signer,
        answer.approval.clone(),
    ))
}
