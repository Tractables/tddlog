//! Grounding's second stage, `finish`: the passes run after the front end
//! and after each layout rewrite (the pipeline's doc, `ground/mod.rs`,
//! step 2), with the SAT preprocessing they call in `sat`.

pub(super) mod aig;
pub(super) mod condition;
pub(super) mod contexts;
pub(crate) mod cover;
pub(super) mod detach;
pub(crate) mod exclusive;
pub(super) mod inline;
pub(super) mod negation;
pub(super) mod noisy_or;
pub(super) mod propagation;
pub(super) mod renormalize;
pub(crate) mod rows;
pub(super) mod sat;
pub(super) mod simplify;
pub(super) mod values;
