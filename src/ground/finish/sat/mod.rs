//! The grounder's SAT stage: the backbones and equivalences a SAT solver
//! finds for the conditioning on the evidence ([`backbone`], [`solver`]),
//! and, where the program is then a CNF over its facts, the elimination of
//! the facts its clauses define ([`defined`]) outside an independent
//! support ([`support`]), once the clauses the others imply are gone
//! ([`implied`]).

pub(in crate::ground) mod backbone;
pub(in crate::ground) mod defined;
pub(in crate::ground) mod implied;
pub(in crate::ground) mod solver;
pub(in crate::ground) mod support;

/// The random CNFs the SAT stage's tests check by enumeration.
#[cfg(test)]
#[path = "tests/testing.rs"]
mod testing;
