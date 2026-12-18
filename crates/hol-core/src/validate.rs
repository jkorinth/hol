// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Input validation for new ops.
//!
//! This runs only when an op is submitted, never on replay, so limits can be
//! tightened without breaking existing logs (see ADR 0005).

use crate::model::Quantity;
use crate::op::{CategoryOp, EntryOp, ItemOp, ListOp, Op, StoreOp};

pub const MAX_NAME: usize = 200;
pub const MAX_DETAILS: usize = 2000;
pub const MAX_NOTE: usize = 500;
pub const MAX_BARCODE: usize = 64;
pub const MAX_AMOUNT: f64 = 1_000_000.0;
pub const MAX_CATEGORY_ORDER: usize = 1000;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ValidationError {
    #[error("{0} must be at most {1} characters")]
    TooLong(&'static str, usize),
    #[error("{0} must not contain control characters")]
    ControlChars(&'static str),
    #[error("barcode must be non-empty and without surrounding whitespace")]
    Barcode,
    #[error("quantity must be a positive number up to {MAX_AMOUNT}")]
    Quantity,
    #[error("category order must have at most {MAX_CATEGORY_ORDER} entries")]
    CategoryOrder,
}

fn text(field: &'static str, s: &str, max: usize) -> Result<(), ValidationError> {
    if s.chars().count() > max {
        return Err(ValidationError::TooLong(field, max));
    }
    if s.chars().any(|c| c.is_control() && c != '\n') {
        return Err(ValidationError::ControlChars(field));
    }
    Ok(())
}

fn quantity(q: Option<&Quantity>) -> Result<(), ValidationError> {
    match q {
        Some(q) if !(q.amount.is_finite() && q.amount > 0.0 && q.amount <= MAX_AMOUNT) => {
            Err(ValidationError::Quantity)
        }
        _ => Ok(()),
    }
}

fn barcode(b: Option<&str>) -> Result<(), ValidationError> {
    match b {
        Some(b) if b.is_empty() || b.trim() != b => Err(ValidationError::Barcode),
        Some(b) => text("barcode", b, MAX_BARCODE),
        None => Ok(()),
    }
}

impl Op {
    /// Checks limits that are independent of state. Empty names and
    /// references to unknown entities are rejected by [`crate::State::apply`].
    pub fn validate(&self) -> Result<(), ValidationError> {
        match self {
            Op::Category(CategoryOp::Create { name, .. } | CategoryOp::Rename { name, .. })
            | Op::Item(ItemOp::Create { name, .. } | ItemOp::SetName { name, .. })
            | Op::List(ListOp::Create { name, .. } | ListOp::Rename { name, .. })
            | Op::Store(StoreOp::Create { name, .. } | StoreOp::Rename { name, .. }) => {
                text("name", name, MAX_NAME)
            }
            Op::Item(ItemOp::SetDetails { details, .. }) => text("details", details, MAX_DETAILS),
            Op::Item(ItemOp::SetBarcode { barcode: b, .. }) => barcode(b.as_deref()),
            Op::Entry(EntryOp::Add {
                quantity: q, note, ..
            }) => {
                quantity(q.as_ref())?;
                text("note", note, MAX_NOTE)
            }
            Op::Entry(EntryOp::SetQuantity { quantity: q, .. }) => quantity(q.as_ref()),
            Op::Entry(EntryOp::SetNote { note, .. }) => text("note", note, MAX_NOTE),
            Op::Store(StoreOp::SetCategoryOrder { order, .. }) => {
                if order.len() > MAX_CATEGORY_ORDER {
                    Err(ValidationError::CategoryOrder)
                } else {
                    Ok(())
                }
            }
            Op::Category(CategoryOp::Delete { .. })
            | Op::Item(
                ItemOp::SetCategory { .. }
                | ItemOp::SetImage { .. }
                | ItemOp::SetStore { .. }
                | ItemOp::Delete { .. },
            )
            | Op::List(ListOp::Delete { .. })
            | Op::Entry(EntryOp::Check { .. } | EntryOp::Uncheck { .. } | EntryOp::Remove { .. })
            | Op::Store(StoreOp::Delete { .. }) => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EntryId, ItemId, Unit};

    fn qty(amount: f64) -> Op {
        EntryOp::SetQuantity {
            id: EntryId::new(),
            quantity: Some(Quantity {
                amount,
                unit: Unit::Piece,
            }),
        }
        .into()
    }

    fn code(b: &str) -> Op {
        ItemOp::SetBarcode {
            id: ItemId::new(),
            barcode: Some(b.into()),
        }
        .into()
    }

    #[test]
    fn quantities() {
        assert!(qty(1.5).validate().is_ok());
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY, MAX_AMOUNT * 2.0] {
            assert_eq!(qty(bad).validate(), Err(ValidationError::Quantity));
        }
    }

    #[test]
    fn barcodes() {
        assert!(code("4000000000000").validate().is_ok());
        assert_eq!(code("").validate(), Err(ValidationError::Barcode));
        assert_eq!(code(" 123").validate(), Err(ValidationError::Barcode));
        assert!(matches!(
            code(&"1".repeat(65)).validate(),
            Err(ValidationError::TooLong(..))
        ));
    }

    #[test]
    fn names() {
        let op: Op = ItemOp::SetName {
            id: ItemId::new(),
            name: "x".repeat(MAX_NAME + 1),
        }
        .into();
        assert_eq!(
            op.validate(),
            Err(ValidationError::TooLong("name", MAX_NAME))
        );
        let op: Op = ItemOp::SetName {
            id: ItemId::new(),
            name: "a\u{0}b".into(),
        }
        .into();
        assert_eq!(op.validate(), Err(ValidationError::ControlChars("name")));
    }
}
