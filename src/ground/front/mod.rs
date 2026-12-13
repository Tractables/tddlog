//! Grounding's first stage, the front end: from the program to a ground
//! program (the pipeline's doc, `ground/mod.rs`, step 1). The bottom-up
//! and top-down grounders it calls are in `engine`.

pub(super) mod chain;
pub(super) mod library;
pub(super) mod linear;
pub(crate) mod lowering;
pub(super) mod magic;
pub(super) mod modes;
pub(super) mod normalize;
pub(super) mod relevant;
pub(super) mod schedule;
pub(super) mod table_route;
pub(super) mod unread;
