//! Copies of facts that given atoms read in their place, each tied to what
//! it copies by observations.
//!
//! A copy is a fact of probability one half, `$sc(i)`, and its ties two
//! derived atoms, `$ct(i, 0) :- $sc(i), \+t.` and `$ct(i, 1) :- t,
//! \+$sc(i).`, which the evidence observes false. Under the ties every copy
//! equals the fact it stands for, so a formula that reads a copy where it
//! read the fact is the same function of the program's own facts, and the
//! worlds that satisfy the evidence are those of the program, each with its
//! weight times one half per copy. `P(e)` takes that factor back: the
//! program's [`GroundProgram::weight`] doubles with each copy. The answers
//! to queries, ratios over the same worlds, do not change.
//!
//! The ties are two clauses rather than one atom true where the copy and
//! what it copies differ. The evidence is the same function either way, and
//! minimized it is the same diagram; the walk, which leaves its last join
//! unreduced, does other joins and ends with other unreduced sizes. The two
//! clauses are what the layout's rule was measured with.
//!
//! The rewrite is for a vtree that places a copy elsewhere than the fact,
//! which the program as written would not let a formula read
//! ([`crate::vtree`]'s separator copies). It comes after the conditioning,
//! whose merge of facts it proves equal would take the copies back out.

use crate::syntax::{Atom, Term};

use crate::ground::{AtomId, AtomKind, GLit, GroundProgram, GroundRule, Prob};

/// The name of the copies' atoms.
const COPY_NAME: &str = "$sc";
/// The name of the ties' atoms, two per copy.
const TIE_NAME: &str = "$ct";

/// One copy to make: of `replaces`, a fact or an earlier copy of the same
/// call, which the rules of the atoms `readers` read in its place; the
/// copy is observed equal to `equals`, the same fact or another copy of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FactCopy {
    pub(crate) replaces: AtomId,
    pub(crate) equals: AtomId,
    pub(crate) readers: Vec<AtomId>,
}

/// Make `copies` in `gp`, in order: copy `i` is atom `n + i`, `n` the atoms
/// before the call, so that a later copy can name an earlier one before
/// either exists. In every rule of a reader, a literal that reads what the
/// copy replaces, or reads a copy the conditioning made of it
/// ([`GroundProgram::copies_of_facts`]), reads the new copy instead, with
/// the sign that keeps the literal's value; a reader none of whose rules
/// reads it is an error of the caller. The ties come after the copies, two
/// per copy, and the evidence observes them false. Returns how many copies
/// were made.
pub(crate) fn add_fact_copies(gp: &mut GroundProgram, copies: &[FactCopy]) -> usize {
    if copies.is_empty() {
        return 0;
    }
    let n = gp.num_atoms() as AtomId;
    let copy_of = gp.copies_of_facts();
    let by_head = gp.rules_by_head();
    for i in 0..copies.len() {
        gp.push_atom(
            Atom::new(COPY_NAME, vec![Term::Int(i as i64)]),
            AtomKind::Fact(Prob::HALF),
        );
    }
    for (i, copy) in copies.iter().enumerate() {
        let new = n + i as AtomId;
        for a in [copy.replaces, copy.equals] {
            assert!(
                a < new && gp.is_fact(a),
                "copy {i} is of a fact or a copy before it"
            );
        }
        for &reader in &copy.readers {
            let mut replaced = false;
            for &ri in &by_head[reader as usize] {
                let body = &mut gp.rules_mut()[ri].body;
                let mut changed = false;
                for l in body.iter_mut() {
                    let read = match copy_of.get(l.atom() as usize).copied().flatten() {
                        Some(f) if f.atom() == copy.replaces => {
                            Some(l.is_positive() == f.is_positive())
                        }
                        _ if l.atom() == copy.replaces => Some(l.is_positive()),
                        _ => None,
                    };
                    if let Some(positive) = read {
                        *l = GLit::new(new, positive);
                        changed = true;
                    }
                }
                if changed {
                    body.sort_unstable();
                    body.dedup();
                    replaced = true;
                }
            }
            assert!(
                replaced,
                "reader {reader} of copy {i} reads {}",
                copy.replaces
            );
        }
    }
    for (i, copy) in copies.iter().enumerate() {
        let new = n + i as AtomId;
        for (j, body) in [
            [GLit::Pos(new), GLit::Neg(copy.equals)],
            [GLit::Pos(copy.equals), GLit::Neg(new)],
        ]
        .into_iter()
        .enumerate()
        {
            let (tie, atom) = (
                gp.num_atoms() as AtomId,
                Atom::new(TIE_NAME, vec![Term::Int(i as i64), Term::Int(j as i64)]),
            );
            gp.push_atom(atom.clone(), AtomKind::Derived);
            gp.rules_mut().push(GroundRule::new(tie, body.to_vec()));
            gp.evidence.push((atom, Some(tie), false));
        }
    }
    let k = copies.len();
    gp.weight = gp.weight.shifted(k as i64);
    k
}

#[cfg(test)]
#[path = "tests/fact_copies.rs"]
mod tests;
