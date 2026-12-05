//! Opaque continuation tokens for the workspace archive keyset.

use podway_core::{SessionId, UnixMillis, WorkspaceId};

use crate::{
    ProtocolError,
    evidence_page::{decode_base64url_v1, encode_base64url_v1, uuid_bytes_v1, uuid_text_v1},
};

pub const MAX_ARCHIVE_PAGE_LIMIT_V1: u8 = 64;
pub const DEFAULT_ARCHIVE_PAGE_LIMIT_V1: u8 = 32;
const MAX_TOKEN_BYTES: usize = 256;
const PAYLOAD_BYTES: usize = 49;
const VERSION: u8 = 1;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArchivePageTokenV1 {
    workspace_uuid: WorkspaceId,
    high_water_sequence: i64,
    archived_at_ms: i64,
    session_id: SessionId,
}

impl ArchivePageTokenV1 {
    pub fn new(
        workspace_uuid: WorkspaceId,
        high_water_sequence: i64,
        archived_at: UnixMillis,
        session_id: SessionId,
    ) -> Result<Self, ProtocolError> {
        if high_water_sequence <= 0 {
            return Err(ProtocolError::InvalidArchivePageToken);
        }
        let archived_at_ms =
            i64::try_from(archived_at.get()).map_err(|_| ProtocolError::InvalidArchivePageToken)?;
        Ok(Self {
            workspace_uuid,
            high_water_sequence,
            archived_at_ms,
            session_id,
        })
    }

    pub fn workspace_uuid(&self) -> &WorkspaceId {
        &self.workspace_uuid
    }

    pub fn high_water_sequence(&self) -> i64 {
        self.high_water_sequence
    }

    pub fn archived_at_ms(&self) -> i64 {
        self.archived_at_ms
    }

    pub fn session_id(&self) -> &SessionId {
        &self.session_id
    }

    pub fn encode(&self) -> String {
        let mut payload = [0; PAYLOAD_BYTES];
        payload[0] = VERSION;
        payload[1..17].copy_from_slice(
            &uuid_bytes_v1(self.workspace_uuid.as_str()).expect("canonical workspace UUID"),
        );
        payload[17..25].copy_from_slice(&self.high_water_sequence.to_be_bytes());
        payload[25..33].copy_from_slice(&self.archived_at_ms.to_be_bytes());
        payload[33..49].copy_from_slice(
            &uuid_bytes_v1(self.session_id.as_str()).expect("canonical session UUID"),
        );
        encode_base64url_v1(&payload)
    }

    pub fn decode(token: &str) -> Result<Self, ProtocolError> {
        let invalid = ProtocolError::InvalidArchivePageToken;
        if token.is_empty() || token.len() > MAX_TOKEN_BYTES {
            return Err(invalid);
        }
        let payload = decode_base64url_v1(token).map_err(|_| invalid.clone())?;
        if payload.len() != PAYLOAD_BYTES || payload[0] != VERSION {
            return Err(invalid);
        }
        let workspace_uuid = WorkspaceId::new(uuid_text_v1(
            payload[1..17].try_into().expect("fixed UUID width"),
        ))
        .map_err(|_| invalid.clone())?;
        let high_water_sequence =
            i64::from_be_bytes(payload[17..25].try_into().expect("fixed sequence width"));
        let archived_at_ms =
            u64::from_be_bytes(payload[25..33].try_into().expect("fixed timestamp width"));
        let session_id = SessionId::new(uuid_text_v1(
            payload[33..49].try_into().expect("fixed UUID width"),
        ))
        .map_err(|_| invalid)?;
        Self::new(
            workspace_uuid,
            high_water_sequence,
            UnixMillis::new(archived_at_ms),
            session_id,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel002_token_codec() {
        let token = ArchivePageTokenV1::new(
            WorkspaceId::new("01234567-89ab-4cde-8f00-000000000001").unwrap(),
            i64::MAX,
            UnixMillis::new(0),
            SessionId::new("fedcba98-7654-4321-8fed-cba987654321").unwrap(),
        )
        .unwrap();
        let encoded = token.encode();
        assert_eq!(encoded.len(), 66);
        assert_eq!(ArchivePageTokenV1::decode(&encoded).unwrap(), token);
        assert_eq!(token.archived_at_ms(), 0);
        assert_eq!(token.high_water_sequence(), i64::MAX);

        let payload = decode_base64url_v1(&encoded).unwrap();
        for invalid in [
            String::new(),
            "A".repeat(257),
            format!("{encoded}="),
            format!("{}B", &encoded[..65]),
            encode_base64url_v1(&payload[..48]),
            encode_base64url_v1(&[payload.as_slice(), &[0]].concat()),
        ] {
            assert_eq!(
                ArchivePageTokenV1::decode(&invalid),
                Err(ProtocolError::InvalidArchivePageToken)
            );
        }
        for (offset, bytes) in [
            (0, &[2][..]),
            (17, &[0; 8]),
            (17, &(1u64 << 63).to_be_bytes()),
            (25, &(1u64 << 63).to_be_bytes()),
        ] {
            let mut invalid = payload.clone();
            invalid[offset..offset + bytes.len()].copy_from_slice(bytes);
            assert_eq!(
                ArchivePageTokenV1::decode(&encode_base64url_v1(&invalid)),
                Err(ProtocolError::InvalidArchivePageToken)
            );
        }
    }
}
