//! Immutable session-scoped correlation ref persistence for Store generation 17 (ADR-0046).
//!
//! Context refs live outside every record digest, survive session archival, and cascade-delete
//! when their owning `successor_sessions` row is removed.

use podway_core::{
    ContextRefListV1, ContextRefV1, MAX_CONTEXT_REF_BYTES_V1, MAX_CONTEXT_REFS_V1, SessionId,
};
use rusqlite::{Connection, Transaction, params};

use super::{Result, bounded_text, corrupt};
use crate::direct_store::DirectStoreErrorV1;

/// Inserts ordered, immutable correlation refs for a newly created session inside its creation
/// transaction without altering any `record_json` or `record_digest` column.
pub(crate) fn insert_session_context_refs_v1(
    transaction: &Transaction<'_>,
    session: &SessionId,
    refs: &ContextRefListV1,
) -> Result<()> {
    let existing: i64 = transaction.query_row(
        "SELECT COUNT(*) FROM successor_session_context_refs WHERE session_id = ?1",
        [session.as_str()],
        |row| row.get(0),
    )?;
    if existing != 0 {
        return Err(DirectStoreErrorV1::InvalidInput {
            reason: "session correlation refs are immutable once recorded",
        }
        .into());
    }
    if refs.is_empty() {
        return Ok(());
    }
    if refs.len() > MAX_CONTEXT_REFS_V1 {
        return Err(DirectStoreErrorV1::InvalidInput {
            reason: "session correlation refs exceed the maximum of 16",
        }
        .into());
    }
    let mut statement = transaction.prepare(
        "INSERT INTO successor_session_context_refs (session_id, ordinal, ref_value)
         VALUES (?1, ?2, ?3)",
    )?;
    for (index, context_ref) in refs.iter().enumerate() {
        let ordinal = i64::try_from(index + 1)
            .map_err(|_| corrupt("session correlation ref ordinal exceeds SQLite range"))?;
        statement.execute(params![session.as_str(), ordinal, context_ref.as_str()])?;
    }
    Ok(())
}

/// Loads ordered correlation refs for a current or archived session, failing closed on any
/// non-contiguous ordinal, invalid grammar, byte-bound violation, or duplicate value.
pub fn load_session_context_refs_v1(
    connection: &Connection,
    session: &SessionId,
) -> Result<ContextRefListV1> {
    let mut statement = connection.prepare(
        "SELECT ordinal, ref_value
         FROM successor_session_context_refs
         WHERE session_id = ?1
         ORDER BY ordinal ASC",
    )?;
    let mut rows = statement.query([session.as_str()])?;
    let mut parsed = Vec::new();
    while let Some(row) = rows.next()? {
        if parsed.len() >= MAX_CONTEXT_REFS_V1 {
            return Err(corrupt("retained session correlation refs exceed maximum"));
        }
        let ordinal: i64 = row.get(0)?;
        let expected = i64::try_from(parsed.len() + 1)
            .map_err(|_| corrupt("retained session correlation ref ordinal exceeds range"))?;
        if ordinal != expected {
            return Err(corrupt(
                "retained session correlation ref ordinals are not contiguous",
            ));
        }
        let raw = bounded_text(row, 1, MAX_CONTEXT_REF_BYTES_V1)?;
        let value = ContextRefV1::parse(raw)
            .map_err(|_| corrupt("retained session correlation ref violates grammar"))?;
        parsed.push(value);
    }
    ContextRefListV1::try_from(parsed)
        .map_err(|_| corrupt("retained session correlation refs violate uniqueness or bounds"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::direct_store::DIRECT_STORE_DDL_V1;
    use crate::successor_store::{CandidateStoreError, digest};

    #[test]
    fn insert_session_context_refs_is_immutable_once_recorded() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(DIRECT_STORE_DDL_V1).unwrap();
        let base_digest = digest("{}");
        let session = SessionId::new("00000000-0000-4000-8000-000000000055").unwrap();
        conn.execute(
            "INSERT INTO successor_definitions VALUES (?1, 'base', '{}')",
            [base_digest.as_str()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO successor_sessions (session_id, base_digest, record_json, record_digest, archived)
             VALUES (?1, ?2, '{}', ?3, 0)",
            params![session.as_str(), base_digest.as_str(), base_digest.as_str()],
        )
        .unwrap();

        let first =
            ContextRefListV1::from_explicit(["aq:gul:task:T-1", "aq:gul:epic:E-1"]).unwrap();
        {
            let tx = conn.transaction().unwrap();
            insert_session_context_refs_v1(&tx, &session, &first).unwrap();
            tx.commit().unwrap();
        }
        assert_eq!(
            load_session_context_refs_v1(&conn, &session).unwrap(),
            first
        );

        let second = ContextRefListV1::from_explicit(["aq:gul:task:T-2"]).unwrap();
        {
            let tx = conn.transaction().unwrap();
            let err = insert_session_context_refs_v1(&tx, &session, &second).unwrap_err();
            assert!(matches!(
                err,
                CandidateStoreError::Direct(DirectStoreErrorV1::InvalidInput { .. })
            ));
        }
        assert_eq!(
            load_session_context_refs_v1(&conn, &session).unwrap(),
            first
        );
    }
}
