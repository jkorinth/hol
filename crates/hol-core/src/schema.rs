// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Versioning of persisted and transmitted data.
//!
//! Ops are stored forever, so every op ever accepted must stay decodable.
//! When the JSON form of an op changes incompatibly, bump [`OP_VERSION`] and
//! append a migration to [`OP_MIGRATIONS`] that rewrites the previous version
//! into the new one. Never edit or remove an existing migration.
//!
//! [`OP_VERSION`] is also the major version of the sync protocol. Ops and
//! fields that older clients can skip without showing wrong state only bump
//! [`PROTOCOL_MINOR`]; see ADR 0005.

use serde_json::Value;

use crate::op::{Envelope, Op};

/// Current version of the op JSON format.
pub const OP_VERSION: u32 = 1;

/// Minor version of the sync protocol, whose major is [`OP_VERSION`].
pub const PROTOCOL_MINOR: u32 = 1;

/// Response header with the server's protocol version, `major.minor`.
pub const PROTOCOL_HEADER: &str = "hol-protocol";

/// This build's protocol version, `major.minor`.
#[must_use]
pub fn protocol() -> String {
    format!("{OP_VERSION}.{PROTOCOL_MINOR}")
}

/// Whether ops can be exchanged with a peer of another protocol version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compat {
    /// Same major. A newer minor may send ops this build skips.
    Compatible,
    /// Different major; `newer` if the peer's is higher.
    Incompatible { newer: bool },
}

/// Compares the peer's [`PROTOCOL_HEADER`] with this build. A missing or
/// unreadable header counts as compatible: servers before the header spoke
/// 1.0, and a proxy mangling it should not stop syncing.
#[must_use]
pub fn compat(peer: Option<&str>) -> Compat {
    let major = peer
        .and_then(|p| p.split('.').next())
        .and_then(|m| m.trim().parse::<u32>().ok());
    match major {
        Some(m) if m != OP_VERSION => Compat::Incompatible {
            newer: m > OP_VERSION,
        },
        _ => Compat::Compatible,
    }
}

/// Current version of the serialized [`crate::State`]. Snapshots with another
/// version are discarded and rebuilt from the op log.
pub const STATE_VERSION: u32 = 1;

/// `OP_MIGRATIONS[n]` upgrades an op from version `n + 1` to `n + 2`.
const OP_MIGRATIONS: &[fn(Value) -> Value] = &[];

const _: () = assert!(OP_MIGRATIONS.len() + 1 == OP_VERSION as usize);

#[derive(Debug, thiserror::Error)]
pub enum SchemaError {
    #[error("unsupported op version {0}, this build supports up to {OP_VERSION}")]
    UnsupportedVersion(u32),
    /// An op of a newer protocol minor that this build does not know.
    #[error("unknown op: {0}")]
    UnknownOp(String),
    #[error("invalid op: {0}")]
    Invalid(#[from] serde_json::Error),
}

/// Upgrades op JSON of version `v` to the current version and decodes it.
pub fn decode_op(v: u32, mut json: Value) -> Result<Op, SchemaError> {
    if v == 0 || v > OP_VERSION {
        return Err(SchemaError::UnsupportedVersion(v));
    }
    for migrate in &OP_MIGRATIONS[(v as usize - 1)..] {
        json = migrate(json);
    }
    let tags = [json["entity"].clone(), json["type"].clone()];
    serde_json::from_value(json).map_err(|e| {
        // An unknown `entity` or `type` is a newer minor. Unknown values of
        // other enums need a major bump, so they stay invalid.
        let msg = e.to_string();
        let unknown_tag = tags
            .iter()
            .filter_map(Value::as_str)
            .any(|t| msg.starts_with(&format!("unknown variant `{t}`")));
        if unknown_tag {
            SchemaError::UnknownOp(msg)
        } else {
            SchemaError::Invalid(e)
        }
    })
}

impl Envelope {
    /// Wraps `op` in a new envelope with a fresh `op_id`.
    pub fn new(op: impl Into<Op>) -> Self {
        Self {
            v: OP_VERSION,
            op_id: crate::OpId::new(),
            op: op.into(),
        }
    }

    /// Decodes an envelope of any supported version, upgrading its op.
    /// A missing `v` means version 1.
    pub fn decode(mut json: Value) -> Result<Self, SchemaError> {
        let v = match json.as_object_mut().and_then(|o| o.remove("v")) {
            None => 1,
            Some(v) => serde_json::from_value(v)?,
        };
        let op_id = serde_json::from_value(
            json.as_object_mut()
                .and_then(|o| o.remove("op_id"))
                .unwrap_or(Value::Null),
        )?;
        Ok(Self {
            v: OP_VERSION,
            op_id,
            op: decode_op(v, json)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ListId, ListOp};
    use serde_json::json;

    #[test]
    fn decode_current_and_unversioned() {
        let env = Envelope::new(ListOp::Create {
            id: ListId::new(),
            name: "Weekly".into(),
        });
        let json = serde_json::to_value(&env).unwrap();
        assert_eq!(json["v"], OP_VERSION);
        assert_eq!(Envelope::decode(json.clone()).unwrap(), env);

        let mut unversioned = json;
        unversioned.as_object_mut().unwrap().remove("v");
        assert_eq!(Envelope::decode(unversioned).unwrap(), env);
    }

    #[test]
    fn rejects_future_and_invalid() {
        let future = json!({"v": OP_VERSION + 1, "op_id": crate::OpId::new(), "entity": "list"});
        assert!(matches!(
            Envelope::decode(future),
            Err(SchemaError::UnsupportedVersion(_))
        ));
        let unknown_unit = json!({
            "op_id": crate::OpId::new(), "entity": "entry", "type": "set_quantity",
            "id": crate::EntryId::new(), "quantity": {"amount": 12.0, "unit": "dozen"},
        });
        for invalid in [
            json!({"op_id": crate::OpId::new(), "entity": "list", "type": "create"}),
            unknown_unit,
        ] {
            assert!(matches!(
                Envelope::decode(invalid),
                Err(SchemaError::Invalid(_))
            ));
        }
    }

    #[test]
    fn unknown_entity_or_type_is_an_unknown_op() {
        for op in [
            json!({"op_id": crate::OpId::new(), "entity": "recipe", "type": "create"}),
            json!({"op_id": crate::OpId::new(), "entity": "item", "type": "set_frobnicate"}),
        ] {
            assert!(matches!(
                Envelope::decode(op),
                Err(SchemaError::UnknownOp(_))
            ));
        }
    }

    #[test]
    fn only_another_major_is_incompatible() {
        let next = format!("{}.0", OP_VERSION + 1);
        let minor = format!("{OP_VERSION}.{}", PROTOCOL_MINOR + 7);
        assert_eq!(compat(Some(&protocol())), Compat::Compatible);
        assert_eq!(compat(Some(&minor)), Compat::Compatible);
        assert_eq!(compat(None), Compat::Compatible);
        assert_eq!(compat(Some("garbage")), Compat::Compatible);
        assert_eq!(compat(Some(&next)), Compat::Incompatible { newer: true });
        assert_eq!(compat(Some("0.9")), Compat::Incompatible { newer: false });
    }
}
