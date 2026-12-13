//! The ground program assembled from the grounding: queries, evidence
//! and the weights of the atoms.

use rustc_hash::{FxHashMap, FxHashSet};

use super::terms::{Num, Val};
use super::{GroundError, Grounder};
use crate::ground::front::normalize::{NormProgram, Weights, switch_weights};
use crate::ground::{AtomId, AtomKind, GLit, GroundProgram, Prob};
use crate::syntax::{Args, Atom, Term};

/// The weights of the switch atom `id` of head `index` of `clause`, whose
/// probabilities are flexible: the atom's last `heads` arguments are the
/// heads' probabilities in this instance of the clause
/// ([`Weights::Flexible`]). A probability that is not a number in [0, 1],
/// or that passes one with the others, is an error, as in ProbLog.
fn flexible_weights(
    g: &Grounder,
    id: AtomId,
    index: usize,
    heads: usize,
    clause: &str,
) -> Result<Prob, GroundError> {
    let (_, args) = g.args_of(id);
    let mut masses = Vec::with_capacity(heads);
    for &v in &args[args.len() - heads..] {
        let p = g.terms.num(v).ok().map(Num::float).ok_or_else(|| {
            GroundError::Unsupported(format!(
                "a probability that is not a number, in an instance of {clause}"
            ))
        })?;
        if !(0.0..=1.0 + 1e-12).contains(&p) {
            return Err(GroundError::Unsupported(format!(
                "probability {p} out of range, in an instance of {clause}"
            )));
        }
        masses.push(p);
    }
    let mut qs = Vec::with_capacity(heads);
    switch_weights(&masses, &mut qs).map_err(|total| {
        GroundError::Unsupported(format!(
            "annotated disjunction probabilities sum to {total} > 1, in an instance of {clause}"
        ))
    })?;
    Ok(qs[index])
}

type GroundAtomEntry = (Atom, Option<AtomId>, bool);

pub(super) fn resolve_queries_and_evidence(
    g: &mut Grounder,
    norm: &NormProgram,
) -> Result<(Vec<GroundAtomEntry>, Vec<GroundAtomEntry>), GroundError> {
    // The queries and the evidence, as the grounding numbered their atoms.
    let mut queries = Vec::new();
    for (q, positive) in &norm.queries {
        for (atom, id) in resolve_atom_pattern(g, q) {
            queries.push((atom, id, *positive));
        }
    }
    let mut evidence = Vec::new();
    for (e, v) in &norm.evidence {
        for (atom, id) in resolve_atom_pattern(g, e) {
            evidence.push((atom, id, *v));
        }
    }
    for d in &norm.drivers {
        // Every true instance of the driver binds the pattern's variables.
        for (instance, _) in resolve_atom_pattern(g, &d.atom) {
            let binding: FxHashMap<&Term, &Term> = d.atom.args.iter().zip(&instance.args).collect();
            let q = Atom::new(
                d.pattern.name.clone(),
                d.pattern
                    .args
                    .iter()
                    .map(|t| t.substituted(&binding))
                    .collect::<Args>(),
            );
            let asked = if d.evidence {
                &mut evidence
            } else {
                &mut queries
            };
            for (atom, id) in resolve_atom_pattern(g, &q) {
                asked.push((atom, id, d.positive));
            }
        }
    }
    if g.terms.refused {
        return Err(GroundError::OutOfMemory);
    }
    // The driver atoms themselves are not part of the output program.
    let drivers: FxHashSet<&str> = norm.drivers.iter().map(|d| &*d.atom.name).collect();
    if !drivers.is_empty() {
        let name = |a: AtomId| &**g.preds[g.atoms[a as usize].0 as usize].name;
        g.ground_rules.retain(|r| !drivers.contains(name(r.head)));
    }
    Ok((queries, evidence))
}

pub(super) fn assemble_program(
    mut g: Grounder,
    norm: &NormProgram,
    queries: Vec<GroundAtomEntry>,
    evidence: Vec<GroundAtomEntry>,
    keys: usize,
    constants: usize,
    swept: super::super::finish::aig::SweepStats,
) -> Result<GroundProgram, GroundError> {
    // Assemble the output: the atoms in the order made, those of facts
    // under a demand as it read them ([`facts_as_read`]). Of a fact's
    // atoms, only those a rule, a query or the evidence names: no other
    // reads them, and a database's are mostly read by none (a query of
    // TPC-H reads a fiftieth of its six million line items).
    let n = g.atoms.len();
    let mut named: Vec<bool> = g
        .atoms
        .iter()
        .map(|(p, _)| g.preds[*p as usize].facts.is_none())
        .collect();
    for r in &g.ground_rules {
        named[r.head as usize] = true;
        for l in &r.body {
            named[l.atom() as usize] = true;
        }
    }
    for (_, id, _) in queries.iter().chain(&evidence) {
        if let Some(a) = id {
            named[*a as usize] = true;
        }
    }
    let order: Vec<AtomId> = match norm.control.is_empty() {
        true => (0..n as AtomId).collect(),
        false => facts_as_read(&g),
    };
    let order: Vec<AtomId> = order.into_iter().filter(|&a| named[a as usize]).collect();
    let mut gp = GroundProgram::default();
    let m = order.len();
    if gp.try_reserve_atoms(m).is_err() {
        return Err(GroundError::OutOfMemory);
    }
    for &id in &order {
        let (p, _) = &g.atoms[id as usize];
        // A fact's weights, those of its own or its switch predicate's.
        let weights = match (
            g.weights.get(id as usize).copied().flatten(),
            &g.preds[*p as usize].switch,
        ) {
            (Some(q), _) => Some(q),
            (None, Some(Weights::Fixed(q))) => Some(*q),
            (
                None,
                Some(Weights::Flexible {
                    index,
                    heads,
                    clause,
                }),
            ) => Some(flexible_weights(&g, id, *index, *heads, clause)?),
            (None, None) => None,
        };
        gp.push_atom(
            g.display_atom(id),
            match weights {
                Some(q) => AtomKind::Fact(q),
                None => AtomKind::Derived,
            },
        );
    }
    *gp.rules_mut() = std::mem::take(&mut g.ground_rules);
    gp.queries = queries;
    gp.evidence = evidence;
    gp.stats.levels = keys;
    gp.stats.constants = constants;
    gp.stats.swept.add(swept);
    if m < n || order.iter().enumerate().any(|(i, &a)| a as usize != i) {
        let mut new = vec![AtomId::MAX; n];
        for (i, &a) in order.iter().enumerate() {
            new[a as usize] = i as AtomId;
        }
        let new = |a: AtomId| new[a as usize];
        let sorted = order.is_sorted();
        for r in gp.rules_mut() {
            r.head = new(r.head);
            for l in &mut r.body {
                *l = GLit::new(new(l.atom()), l.is_positive());
            }
            // Bodies in the order of their atoms, as the grounder writes
            // them.
            if !sorted {
                r.body.sort_unstable();
            }
        }
        for (_, id, _) in gp.queries.iter_mut().chain(&mut gp.evidence) {
            *id = id.map(new);
        }
    }
    Ok(gp)
}

/// The atoms of a program under a demand ([`super::super::front::magic`]) in the order
/// of the ground program: in the order made, but those of [`Facts`](crate::ground::front::normalize::Facts) as the
/// demand reaches them, by the round of evaluation that first read them
/// ([`ground_body`](super::walk::ground_body)), those one round reads in the order of their facts,
/// in the places their loading took, and those no rule reads after. A
/// predicate of facts is loaded whole, in the order of its facts, where a
/// demand made the atoms of the facts it reached in a round, in their
/// order, round after round: a search from the queries. The vtree
/// heuristics read the numbering, and a random graph of 80 edges written
/// by their sources compiled four times slower in the facts' order.
pub(super) fn facts_as_read(g: &Grounder) -> Vec<AtomId> {
    let n = g.atoms.len();
    let of_facts = |a: usize| g.preds[g.atoms[a].0 as usize].facts.is_some();
    let places: Vec<AtomId> = (0..n)
        .filter(|&a| of_facts(a))
        .map(|a| a as AtomId)
        .collect();
    let mut read = g.read.clone();
    let ends = g.read_rounds.iter().skip(1).copied().chain([read.len()]);
    for (&start, end) in g.read_rounds.iter().zip(ends) {
        read[start..end].sort_unstable();
    }
    let unread = |a: &&AtomId| g.unread.get(**a as usize).is_some_and(|&u| u);
    read.extend(places.iter().filter(unread));
    let mut order: Vec<AtomId> = (0..n as AtomId).collect();
    for (&place, &a) in places.iter().zip(&read) {
        order[place as usize] = a;
    }
    order
}

/// Ground instances of a possibly non-ground query/evidence atom among the
/// possible atoms. A ground atom that is impossible resolves to `None`. A
/// ground atom of a switch predicate is one of its independent variables
/// whether or not a rule read it (`0.5::f(_). query(f(a)).` asks for 0.5).
fn resolve_atom_pattern(g: &mut Grounder, a: &Atom) -> Vec<(Atom, Option<AtomId>)> {
    // A predicate the program does not mention has no atoms.
    let Some((p, switch)) = g.pred_id(&a.name, a.args.len()) else {
        return if a.is_ground() {
            vec![(a.clone(), None)]
        } else {
            Vec::new()
        };
    };
    if a.is_ground() {
        let args: Vec<Val> = a.args.iter().map(|t| g.terms.val(t)).collect();
        let id = match switch {
            true => Some(g.atom_id(p, &args).0),
            false => g.lookup_atom(p, &args),
        };
        return vec![(a.clone(), id)];
    }
    let rel = &g.rels[p as usize];
    let found: Vec<AtomId> = (0..rel.len())
        .filter(|&t| {
            let mut binding: FxHashMap<&str, Val> = FxHashMap::default();
            a.args
                .iter()
                .zip(rel.tuple(t))
                .all(|(pat, &v)| matches(g, pat, v, &mut binding))
        })
        .map(|t| rel.ids[t])
        .collect();
    let mut out: Vec<(Atom, Option<AtomId>)> = found
        .into_iter()
        .map(|id| (g.display_atom(id), Some(id)))
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Whether the value `v` is an instance of the pattern `pat` under
/// `binding`, which it extends.
fn matches<'t>(g: &Grounder, pat: &'t Term, v: Val, binding: &mut FxHashMap<&'t str, Val>) -> bool {
    match pat {
        Term::Var(x) => *binding.entry(x).or_insert(v) == v,
        Term::Const(s) => g.terms.syms.ids.get(s).is_some_and(|&i| v == Val::Sym(i)),
        Term::Int(i) => v == Val::Int(*i),
        Term::Float(x) => v == Val::Float(x.0.to_bits()),
        Term::Compound(c) => {
            let Val::Fn(id) = v else {
                return false;
            };
            let key = g.terms.keys.list(id as usize);
            key.len() == 1 + c.args.len()
                && g.terms
                    .syms
                    .ids
                    .get(&c.name)
                    .is_some_and(|&n| key[0] == Val::Sym(n))
                && c.args
                    .iter()
                    .zip(&key[1..])
                    .all(|(p, &a)| matches(g, p, a, binding))
        }
    }
}
