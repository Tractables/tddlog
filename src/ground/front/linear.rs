//! Right-linear recursion evaluated from its bound end.
//!
//! A predicate `p` whose rules are exit rules `p(X̄,Ȳ) :- E` and right-linear
//! rules `p(X̄,Ȳ) :- L, p(Z̄,Ȳ)`, in which the arguments `Ȳ` pass through the
//! recursive call unchanged and occur nowhere else in the rule, holds
//! `p(x̄,ȳ)` exactly when a chain of `L` steps leads from `x̄` to some `w̄`
//! with `E(w̄,ȳ)`. When every use of `p` outside its own rules has ground
//! arguments `c̄` in the other positions, the chains from those `c̄` are all
//! that is asked for:
//!
//! ```text
//! r(c̄,c̄).                  for each such c̄
//! r(S̄,Z̄) :- r(S̄,X̄), L.     for each right-linear rule
//! p(S̄,Ȳ) :- r(S̄,X̄), E.     for each exit rule
//! ```
//!
//! This is the factoring of Naughton, Ramakrishnan, Sagiv and Ullman
//! ("Argument reduction by factoring", VLDB 1989). It holds in every world,
//! the switches keeping their names and arguments, so every probability is
//! preserved. A transitive closure written right-recursively and queried
//! from one node, `path(1,Y)`, needs `path(X,Y)` for every node `X` on a path
//! to a queried `Y` when grounded as written; rewritten it needs the nodes
//! reachable from 1 and one `path(1,Y)` for each. The caller grounds both
//! programs and keeps the smaller.
//!
//! Only predicates that form a recursive component of their own qualify, and
//! only when no recursive component below them has internal negation, so the
//! steps `L` and exits `E` are two-valued in every world. A predicate whose
//! rules have no variables does not: it is ground as written, and its atoms
//! on the chains from the bound ends are the ones the relevance cut keeps of
//! it. Rewritten, they would be ground again once per bound end, never fewer
//! of them; and the chain from the bound end, evaluated against rules
//! written from the other end, takes a round of the grounder's semi-naive
//! evaluation per step, each round visiting every rule (Roulette's diamond
//! of 3 000 steps took 5 s).

use rustc_hash::FxHashSet;

use super::magic::ground_clause;
use super::normalize::{NormProgram, Sig};
use super::schedule::{Order, literal_vars, schedule_body};
use crate::ground::deps::PredGraph;
use crate::syntax::{Args, Atom, Clause, Literal, Term};

/// Names the predicate of the chains from the bound arguments. Cannot clash
/// with a user predicate, whose name never contains `$`.
const REACH_PREFIX: &str = "$r";

/// The rewritten program with the predicates it rewrote, as `name/arity`
/// in name order, or `None` when no predicate qualifies.
pub(crate) fn rewrite(norm: &NormProgram) -> Option<(NormProgram, Vec<String>)> {
    let rules_of = norm.rules_by_sig();
    let own = own_components(norm);
    let plans: Vec<Plan> = rules_of
        .iter()
        .filter_map(|(sig, rules)| plan(norm, &own, sig, rules))
        .collect();
    if plans.is_empty() {
        return None;
    }
    let mut out = norm.clone();
    let rewritten: FxHashSet<Sig> = plans.iter().map(|p| p.sig).collect();
    out.retain_rules(|_, c| !rewritten.contains(&c.heads[0].atom.signature()));
    for plan in &plans {
        plan.emit(norm, &mut out.rules);
    }
    let mut names: Vec<String> = plans
        .iter()
        .map(|p| format!("{}/{}", p.sig.0, p.sig.1))
        .collect();
    names.sort_unstable();
    Some((out, names))
}

/// What the rewrite of one predicate needs: which argument positions pass
/// through, and the ground tuples its uses bind the others to.
struct Plan<'a> {
    sig: Sig<'a>,
    rules: Vec<usize>,
    /// `pass[i]`: position `i` passes through the recursive call.
    pass: Vec<bool>,
    sources: Vec<Vec<Term>>,
}

fn bound_args<'a>(args: &'a [Term], pass: &'a [bool]) -> impl Iterator<Item = &'a Term> + 'a {
    args.iter().zip(pass).filter(|(_, p)| !**p).map(|(t, _)| t)
}

impl Plan<'_> {
    fn bound<'a>(&'a self, args: &'a [Term]) -> impl Iterator<Item = &'a Term> + 'a {
        bound_args(args, &self.pass)
    }

    fn reach(&self, from: &[Term], to: impl Iterator<Item = Term>) -> Atom {
        let name = format!("{REACH_PREFIX}_{}_{}", self.sig.0, self.sig.1);
        Atom::new(name, from.iter().cloned().chain(to).collect::<Args>())
    }

    fn emit(&self, norm: &NormProgram, out: &mut Vec<Clause>) {
        let width = self.pass.iter().filter(|p| !**p).count();
        let starts: Vec<Term> = (0..width).map(|i| Term::Var(format!("$S{i}"))).collect();
        for c in &self.sources {
            out.push(Clause::rule(
                self.reach(c, c.iter().cloned()),
                Vec::new(),
                u32::MAX,
            ));
        }
        for &ri in &self.rules {
            let clause = &norm.rules[ri];
            let head = &clause.heads[0].atom;
            let from = Literal::Pos(self.reach(&starts, self.bound(&head.args).cloned()));
            match clause
                .body
                .iter()
                .position(|l| matches!(l, Literal::Pos(a) if a.signature() == self.sig))
            {
                Some(at) => {
                    let Literal::Pos(call) = &clause.body[at] else {
                        unreachable!()
                    };
                    let to = self.reach(&starts, self.bound(&call.args).cloned());
                    // The steps, read from the head's end. The literals
                    // written after the recursive call read its arguments
                    // bound; here the steps' atoms bind them, and each
                    // other literal waits for its variables, the atoms in
                    // their order ([`Order::Source`]). In the order
                    // written, `p(X, T1) :- p(X, T), \+ q(X, T), next(T,
                    // T1)` would ask `\+ q(X, T)` with `T` free, which
                    // ProbLog reads otherwise ([`super::modes`]), and the
                    // rewritten program would be resolved top-down.
                    let steps: Vec<Literal> = clause
                        .body
                        .iter()
                        .enumerate()
                        .filter(|&(i, _)| i != at)
                        .map(|(_, l)| l.clone())
                        .collect();
                    let mut bound: FxHashSet<String> = literal_vars(&from).into_iter().collect();
                    let order = schedule_body(&steps, &mut bound, |_| false, Order::Source)
                        .unwrap_or_else(|_| (0..steps.len()).collect());
                    let mut body = vec![from];
                    body.extend(order.into_iter().map(|i| steps[i].clone()));
                    out.push(Clause::rule(to, body, clause.group));
                }
                None => {
                    let mut start = starts.iter();
                    let args = head
                        .args
                        .iter()
                        .zip(&self.pass)
                        .map(|(t, &p)| {
                            if p {
                                t.clone()
                            } else {
                                start.next().unwrap().clone()
                            }
                        })
                        .collect::<Args>();
                    let mut body = vec![from];
                    body.extend(clause.body.iter().cloned());
                    out.push(Clause::rule(
                        Atom::new(head.name.clone(), args),
                        body,
                        clause.group,
                    ));
                }
            }
        }
    }
}

fn plan<'a>(
    norm: &'a NormProgram,
    own: &FxHashSet<Sig<'a>>,
    sig: &Sig<'a>,
    rules: &[usize],
) -> Option<Plan<'a>> {
    // The rules: exits and right-linear rules, at least one of the latter.
    let mut recursive: Vec<(&Atom, &Atom, &Clause)> = Vec::new();
    for &ri in rules {
        let c = &norm.rules[ri];
        let mut calls = c
            .body
            .iter()
            .filter(|l| matches!(l, Literal::Pos(a) | Literal::Neg(a) if a.signature() == *sig));
        match (calls.next(), calls.next()) {
            (None, _) => {}
            (Some(Literal::Pos(call)), None) => recursive.push((&c.heads[0].atom, call, c)),
            _ => return None,
        }
    }
    if recursive.is_empty() {
        return None;
    }
    // Rules without variables are ground as written (the module's doc).
    if rules.iter().all(|&ri| ground_clause(&norm.rules[ri])) {
        return None;
    }
    // Pass-through positions: the same variable in the head and the call, in
    // no other argument of either and nowhere else in the rule.
    let pass: Vec<bool> = (0..sig.1)
        .map(|i| {
            recursive.iter().all(
                |&(head, call, clause)| match (&head.args[i], &call.args[i]) {
                    (Term::Var(v), Term::Var(w)) if v == w => {
                        let t = &head.args[i];
                        head.args.iter().filter(|a| *a == t).count() == 1
                            && call.args.iter().filter(|a| *a == t).count() == 1
                            && clause
                                .body
                                .iter()
                                .filter(|l| !matches!(l, Literal::Pos(a) if std::ptr::eq(a, call)))
                                .all(|l| !literal_vars(l).contains(v))
                    }
                    _ => false,
                },
            )
        })
        .collect();
    if pass.iter().all(|p| *p) {
        return None;
    }
    if !own.contains(sig) {
        return None;
    }
    // Every other use binds the other positions to ground terms.
    let mut sources: Vec<Vec<Term>> = Vec::new();
    let mut used = |a: &Atom| -> bool {
        if a.signature() != *sig {
            return true;
        }
        let bound: Vec<Term> = bound_args(&a.args, &pass).cloned().collect();
        if bound.iter().any(Term::is_var) {
            return false;
        }
        if !sources.contains(&bound) {
            sources.push(bound);
        }
        true
    };
    for (i, c) in norm.rules.iter().enumerate() {
        if rules.contains(&i) {
            continue;
        }
        for l in &c.body {
            if let Literal::Pos(a) | Literal::Neg(a) = l
                && !used(a)
            {
                return None;
            }
        }
    }
    for (a, _) in norm.queries.iter().chain(&norm.evidence) {
        if !used(a) {
            return None;
        }
    }
    for pattern in norm.drivers.iter().map(|d| &d.pattern) {
        if !used(pattern) {
            return None;
        }
    }
    if sources.is_empty() {
        return None;
    }
    Some(Plan {
        sig: *sig,
        rules: rules.to_vec(),
        pass,
        sources,
    })
}

/// The predicates of `norm` that are a recursive component of their own,
/// with no recursive component through negation anywhere below them; a
/// findall makes no edge here.
pub(in crate::ground) fn own_components(norm: &NormProgram) -> FxHashSet<Sig<'_>> {
    let graph = PredGraph::of(&norm.rules, false);
    let successors = graph.successors();
    let mut inside = vec![false; graph.preds.len()];
    for h in graph.negated_inside(&graph.components()) {
        inside[h] = true;
    }
    // Whether a negation inside a component lies at or below each node,
    // each component after those it reads.
    let mut below = vec![false; graph.preds.len()];
    let mut own = FxHashSet::default();
    for comp in graph.sccs() {
        let under = comp.iter().flat_map(|&v| &successors[v]).any(|&w| below[w]);
        if let [s] = comp[..]
            && !under
        {
            own.insert(graph.preds[s]);
        }
        let at = under || comp.iter().any(|&v| inside[v]);
        for &v in &comp {
            below[v] = at;
        }
    }
    own
}

#[cfg(test)]
#[path = "tests/linear.rs"]
mod tests;
