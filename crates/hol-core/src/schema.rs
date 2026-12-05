// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Versioning of persisted and transmitted data.
//!
//! Ops are stored forever, so every op ever accepted must stay decodable.
//! When the JSON form of an op changes incompatibly, bump [`OP_VERSION`] and
//! append a migration to [`OP_MIGRATIONS`] that rewrites the previous version
//! into the new one. Never edit or remove an existing migration.

use serde_json::Value;

use crate::op::{Envelope, Op};

/// Current version of the op JSON format.
pub const OP_VERSION: u32 = 1;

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
    Ok(serde_json::from_value(json)?)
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
        let invalid = json!({"op_id": crate::OpId::new(), "entity": "nope"});
        assert!(matches!(
            Envelope::decode(invalid),
            Err(SchemaError::Invalid(_))
        ));
    }
}
