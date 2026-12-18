// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Client-side replica with optimistic updates.
//!
//! A replica keeps the last state confirmed by the server plus the local ops
//! the server has not confirmed yet. What the user sees is the confirmed
//! state with the pending ops replayed on top. When the server's op stream
//! arrives, confirmed ops move from pending into the confirmed state, so local
//! and remote changes always end up in the server's order.

use crate::OpId;
use crate::model::Timestamp;
use crate::op::{Envelope, LoggedOp, Op};
use crate::schema::SchemaError;
use crate::state::{ApplyError, State};
use crate::validate::ValidationError;

#[derive(Debug, PartialEq, thiserror::Error)]
pub enum LocalError {
    #[error(transparent)]
    Invalid(#[from] ValidationError),
    #[error(transparent)]
    Rejected(#[from] ApplyError),
}

/// Result of feeding a server op into the replica.
#[derive(Debug, PartialEq, Eq)]
pub enum Received {
    /// Applied; the view may have changed.
    Applied,
    /// Already known; nothing changed.
    Duplicate,
    /// Ops are missing before this one. Fetch `GET /ops?since=<seq>`.
    Gap { seq: i64 },
    /// An op of a newer protocol minor; skipped. This build may be missing
    /// newer features, but shows everything it knows correctly.
    Skipped,
}

/// A server op before its envelope is decoded.
#[derive(serde::Deserialize)]
struct RawLogged {
    seq: i64,
    at: Timestamp,
    #[serde(flatten)]
    envelope: serde_json::Value,
}

#[derive(Clone, Debug)]
struct Pending {
    envelope: Envelope,
    /// Local time the op was made, used until the server assigns its own.
    at: Timestamp,
}

#[derive(Clone, Debug, Default)]
pub struct Replica {
    confirmed: State,
    seq: i64,
    pending: Vec<Pending>,
    view: State,
}

impl Replica {
    /// Starts from a server snapshot (`GET /state`).
    #[must_use]
    pub fn new(seq: i64, state: State) -> Self {
        Self {
            view: state.clone(),
            confirmed: state,
            seq,
            pending: Vec::new(),
        }
    }

    /// The state to show: confirmed plus pending ops.
    #[must_use]
    pub fn view(&self) -> &State {
        &self.view
    }

    /// Sequence number of the last confirmed op.
    #[must_use]
    pub fn seq(&self) -> i64 {
        self.seq
    }

    /// Ops not yet confirmed, oldest first. Send them (again) after
    /// reconnecting; the server ignores ops it already has.
    pub fn pending(&self) -> impl Iterator<Item = &Envelope> {
        self.pending.iter().map(|p| &p.envelope)
    }

    /// Applies a local change optimistically and returns the envelope to
    /// send to the server. Invalid ops are refused without changing anything.
    pub fn local(&mut self, op: impl Into<Op>, now: Timestamp) -> Result<Envelope, LocalError> {
        let envelope = Envelope::new(op);
        envelope.op.validate()?;
        self.view.apply(&envelope.op, now)?;
        self.pending.push(Pending {
            envelope: envelope.clone(),
            at: now,
        });
        Ok(envelope)
    }

    /// Feeds an op from the server as JSON, as clients receive it. Ops of a
    /// newer protocol minor are skipped; ops of another major are an error.
    pub fn receive_json(&mut self, json: serde_json::Value) -> Result<Received, SchemaError> {
        let raw: RawLogged = serde_json::from_value(json)?;
        match Envelope::decode(raw.envelope) {
            Ok(envelope) => Ok(self.receive(&LoggedOp {
                seq: raw.seq,
                at: raw.at,
                envelope,
            })),
            Err(SchemaError::UnknownOp(_)) => Ok(self.out_of_order(raw.seq).unwrap_or_else(|| {
                self.seq = raw.seq;
                Received::Skipped
            })),
            Err(e) => Err(e),
        }
    }

    /// `Duplicate` or `Gap` unless `seq` is the next op.
    fn out_of_order(&self, seq: i64) -> Option<Received> {
        if seq <= self.seq {
            Some(Received::Duplicate)
        } else if seq > self.seq + 1 {
            Some(Received::Gap { seq: self.seq })
        } else {
            None
        }
    }

    /// Feeds an op from the server's stream.
    pub fn receive(&mut self, logged: &LoggedOp) -> Received {
        if let Some(r) = self.out_of_order(logged.seq) {
            return r;
        }
        // The server applied it successfully, so this cannot fail on an
        // identical state. If it does, the replica is out of sync; keep the
        // sequence moving and let a reload repair it.
        let _ = self.confirmed.apply(&logged.envelope.op, logged.at);
        self.seq = logged.seq;
        self.pending
            .retain(|p| p.envelope.op_id != logged.envelope.op_id);
        self.rebuild();
        Received::Applied
    }

    /// Drops a pending op the server rejected.
    pub fn reject(&mut self, op_id: OpId) {
        let before = self.pending.len();
        self.pending.retain(|p| p.envelope.op_id != op_id);
        if self.pending.len() != before {
            self.rebuild();
        }
    }

    /// Replaces the confirmed state, e.g. after reconnecting with a large
    /// gap. Pending ops are kept and replayed on top.
    pub fn reset(&mut self, seq: i64, state: State) {
        self.confirmed = state;
        self.seq = seq;
        self.rebuild();
    }

    fn rebuild(&mut self) {
        self.view = self.confirmed.clone();
        // Pending ops that no longer apply (e.g. their list was deleted
        // remotely) will be rejected by the server; hide them now.
        let view = &mut self.view;
        self.pending
            .retain(|p| view.apply(&p.envelope.op, p.at).is_ok());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EntryId, EntryOp, ItemId, ItemOp, ListId, ListOp};

    fn logged(seq: i64, envelope: &Envelope) -> LoggedOp {
        LoggedOp {
            seq,
            at: Timestamp(seq * 1000),
            envelope: envelope.clone(),
        }
    }

    fn list(name: &str) -> (ListId, ListOp) {
        let id = ListId::new();
        (
            id,
            ListOp::Create {
                id,
                name: name.into(),
            },
        )
    }

    #[test]
    fn ops_of_a_newer_minor_are_skipped_in_order() {
        let mut r = Replica::default();
        let (id, create) = list("Weekly");
        let json = |seq: i64, env: &Envelope| serde_json::to_value(logged(seq, env)).unwrap();
        r.receive_json(json(1, &Envelope::new(create))).unwrap();
        let unknown = serde_json::json!({
            "seq": 2, "at": 2000, "v": crate::OP_VERSION, "op_id": OpId::new(),
            "entity": "list", "type": "set_colour", "id": id, "colour": "red",
        });
        assert_eq!(r.receive_json(unknown.clone()).unwrap(), Received::Skipped);
        assert_eq!(r.seq(), 2);
        assert_eq!(r.receive_json(unknown).unwrap(), Received::Duplicate);
        // The next known op follows without a gap.
        let rename = Envelope::new(ListOp::Rename {
            id,
            name: "Mine".into(),
        });
        assert_eq!(r.receive_json(json(3, &rename)).unwrap(), Received::Applied);
        assert_eq!(r.view().lists[&id].name, "Mine");

        let next_major = serde_json::json!({
            "seq": 4, "at": 4000, "v": crate::OP_VERSION + 1, "op_id": OpId::new(),
            "entity": "list", "type": "delete", "id": id,
        });
        assert!(matches!(
            r.receive_json(next_major),
            Err(SchemaError::UnsupportedVersion(_))
        ));
        assert_eq!(r.seq(), 3);
    }

    #[test]
    fn local_op_is_visible_then_confirmed() {
        let mut r = Replica::default();
        let (id, op) = list("Weekly");
        let env = r.local(op, Timestamp(1)).unwrap();
        assert!(r.view().lists.contains_key(&id));
        assert_eq!(r.pending().count(), 1);

        assert_eq!(r.receive(&logged(1, &env)), Received::Applied);
        assert_eq!(r.pending().count(), 0);
        assert_eq!(r.seq(), 1);
        assert!(r.view().lists.contains_key(&id));
        assert_eq!(r.receive(&logged(1, &env)), Received::Duplicate);
    }

    #[test]
    fn remote_ops_are_ordered_before_pending() {
        let mut r = Replica::default();
        let (id, create) = list("Weekly");
        let remote_create = Envelope::new(create);
        r.receive(&logged(1, &remote_create));

        // Local rename, then a remote rename arrives first: the server
        // order wins, and the local one is replayed on top until confirmed.
        let local = r
            .local(
                ListOp::Rename {
                    id,
                    name: "Mine".into(),
                },
                Timestamp(5),
            )
            .unwrap();
        let remote = Envelope::new(ListOp::Rename {
            id,
            name: "Theirs".into(),
        });
        r.receive(&logged(2, &remote));
        assert_eq!(r.view().lists[&id].name, "Mine");
        r.receive(&logged(3, &local));
        assert_eq!(r.view().lists[&id].name, "Mine");

        // Opposite order on the server: the remote rename wins.
        let local = r
            .local(
                ListOp::Rename {
                    id,
                    name: "Mine again".into(),
                },
                Timestamp(6),
            )
            .unwrap();
        r.receive(&logged(4, &local));
        r.receive(&logged(5, &remote));
        assert_eq!(r.view().lists[&id].name, "Theirs");
    }

    #[test]
    fn gaps_and_rejections() {
        let mut r = Replica::default();
        let (_, op) = list("Weekly");
        let env = Envelope::new(op);
        assert_eq!(r.receive(&logged(3, &env)), Received::Gap { seq: 0 });

        let (id, op) = list("Party");
        let env = r.local(op, Timestamp(1)).unwrap();
        r.reject(env.op_id);
        assert!(!r.view().lists.contains_key(&id));
    }

    #[test]
    fn invalid_or_inapplicable_local_ops_are_refused() {
        let mut r = Replica::default();
        let err = r
            .local(EntryOp::Check { id: EntryId::new() }, Timestamp(1))
            .unwrap_err();
        assert!(matches!(err, LocalError::Rejected(_)));
        let err = r
            .local(
                ItemOp::SetName {
                    id: ItemId::new(),
                    name: "x".repeat(1000),
                },
                Timestamp(1),
            )
            .unwrap_err();
        assert!(matches!(err, LocalError::Invalid(_)));
        assert_eq!(r.pending().count(), 0);
    }

    #[test]
    fn pending_op_dropped_when_remote_deletes_its_target() {
        let mut r = Replica::default();
        let (id, create) = list("Weekly");
        let create = Envelope::new(create);
        r.receive(&logged(1, &create));
        r.local(
            ListOp::Rename {
                id,
                name: "Mine".into(),
            },
            Timestamp(2),
        )
        .unwrap();
        r.receive(&logged(2, &Envelope::new(ListOp::Delete { id })));
        assert_eq!(r.pending().count(), 0);
        assert!(r.view().lists.is_empty());
    }
}
