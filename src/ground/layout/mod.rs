//! Grounding's third stage: the rewrites a layout asks for, each finished
//! again (the pipeline's doc, `ground/mod.rs`, step 3).

pub(crate) mod eliminate;
pub(super) mod fact_copies;
pub(crate) mod guards;
pub(crate) mod shape;
pub(super) mod steps;
