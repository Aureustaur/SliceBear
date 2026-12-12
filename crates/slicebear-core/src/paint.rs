//! Paint labels for support enforcers and blockers.
//!
//! The UI stores one label per mesh triangle. The slicing entry point turns the
//! labels into world-space faces, so the support pass does not need to know which
//! model or transform produced them.

use crate::mesh::Tri;

/// What a painted face asks the support pass to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaintKind {
    /// Force support below this face, even when the automatic classifier skips it.
    Support,
    /// Keep support out of the vertical column below this face.
    Block,
}

/// A painted triangle in plate coordinates.
#[derive(Clone, Copy, Debug)]
pub struct PaintedFace {
    pub triangle: Tri,
    pub kind: PaintKind,
}
