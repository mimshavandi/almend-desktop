//! What an artifact's model calls used on a day (ADR-0024 §4.2), and the daily limit.
//!
//! The limit is checked and counted in one transaction before the call, so concurrent calls
//! can't all pass before any of them counts; a call's real cost is added after it.

use crate::error::{ArtifactError, Result};
use dn_core::Id;
use rusqlite::{Connection, OptionalExtension, params};

/// Calls an artifact may make a day (ADR-0024 §4.2, D-074).
pub const DAILY_CALLS: u32 = 50;
/// Tokens an artifact's calls may use a day, input and output together.
pub const DAILY_TOKENS: u64 = 50_000;

/// What an artifact used on one day.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Use {
    pub calls: u32,
    pub tokens: u64,
}

/// Why a call isn't started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    Calls,
    Tokens,
}

/// What `artifact` used on local day `day`.
pub fn used(conn: &Connection, artifact: Id, day: i64) -> Result<Use> {
    let row = conn
        .query_row(
            "SELECT calls, tokens FROM artifact_model_use WHERE artifact_id = ?1 AND day = ?2",
            params![artifact.to_string(), day],
            |r| Ok((r.get::<_, u32>(0)?, r.get::<_, i64>(1)?)),
        )
        .optional()
        .map_err(ArtifactError::from)?;
    Ok(row.map_or(
        Use {
            calls: 0,
            tokens: 0,
        },
        |(calls, tokens)| Use {
            calls,
            tokens: u64::try_from(tokens).unwrap_or(0),
        },
    ))
}

/// Counts one call that may use up to `tokens` (the input and `max_tokens`), or refuses it
/// when the day's calls or tokens wouldn't fit. The caller holds the connection, so the check
/// and the count are one step.
pub fn reserve(
    conn: &Connection,
    artifact: Id,
    day: i64,
    tokens: u64,
) -> Result<std::result::Result<(), Refused>> {
    let tx = conn.unchecked_transaction().map_err(ArtifactError::from)?;
    let now = used(&tx, artifact, day)?;
    if now.calls >= DAILY_CALLS {
        return Ok(Err(Refused::Calls));
    }
    if now.tokens.saturating_add(tokens) > DAILY_TOKENS {
        return Ok(Err(Refused::Tokens));
    }
    tx.execute(
        "INSERT INTO artifact_model_use (artifact_id, day, calls, tokens) VALUES (?1, ?2, 1, ?3)
         ON CONFLICT (artifact_id, day) DO UPDATE SET calls = calls + 1, tokens = tokens + ?3",
        params![
            artifact.to_string(),
            day,
            i64::try_from(tokens).unwrap_or(i64::MAX)
        ],
    )
    .map_err(ArtifactError::from)?;
    tx.commit().map_err(ArtifactError::from)?;
    Ok(Ok(()))
}

/// Sets a finished call's cost to what it really used: less than it reserved gives the
/// difference back, more (the estimate was low) counts the excess, so the day's total is true
/// and the next call is refused sooner.
pub fn settle(conn: &Connection, artifact: Id, day: i64, reserved: u64, actual: u64) -> Result<()> {
    conn.execute(
        "UPDATE artifact_model_use SET tokens = MAX(0, tokens - ?3 + ?4)
         WHERE artifact_id = ?1 AND day = ?2",
        params![
            artifact.to_string(),
            day,
            i64::try_from(reserved).unwrap_or(i64::MAX),
            i64::try_from(actual).unwrap_or(i64::MAX)
        ],
    )
    .map_err(ArtifactError::from)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> (Connection, Id) {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        for m in crate::store::migrations() {
            c.execute_batch(m).unwrap();
        }
        let id = Id::new();
        c.execute(
            "INSERT INTO artifact_artifacts (id, conversation_id, artifact_type, title, created_at, updated_at)
             VALUES (?1, ?2, '{\"kind\":\"react\"}', 'A', 'now', 'now')",
            params![id.to_string(), Id::new().to_string()],
        )
        .unwrap();
        (c, id)
    }

    #[test]
    fn counts_calls_and_refuses_the_fifty_first() {
        let (c, id) = conn();
        for _ in 0..DAILY_CALLS {
            assert_eq!(reserve(&c, id, 7, 10).unwrap(), Ok(()));
        }
        assert_eq!(reserve(&c, id, 7, 10).unwrap(), Err(Refused::Calls));
        // A new day starts again.
        assert_eq!(reserve(&c, id, 8, 10).unwrap(), Ok(()));
        assert_eq!(
            used(&c, id, 7).unwrap(),
            Use {
                calls: 50,
                tokens: 500
            }
        );
    }

    #[test]
    fn refuses_a_call_whose_tokens_wouldnt_fit_and_settles_the_difference() {
        let (c, id) = conn();
        assert_eq!(reserve(&c, id, 1, 40_000).unwrap(), Ok(()));
        assert_eq!(reserve(&c, id, 1, 20_000).unwrap(), Err(Refused::Tokens));
        // The first call used 1,000 of the 40,000 it reserved.
        settle(&c, id, 1, 40_000, 1_000).unwrap();
        assert_eq!(reserve(&c, id, 1, 20_000).unwrap(), Ok(()));
        assert_eq!(
            used(&c, id, 1).unwrap(),
            Use {
                calls: 2,
                tokens: 21_000
            }
        );
    }

    #[test]
    fn a_call_that_used_more_than_it_reserved_counts_what_it_used() {
        let (c, id) = conn();
        reserve(&c, id, 1, 100).unwrap().unwrap();
        settle(&c, id, 1, 100, 5_000).unwrap();
        assert_eq!(used(&c, id, 1).unwrap().tokens, 5_000);
    }
}
