//! A stratum grounded level by level.

use std::collections::BTreeMap;

use rustc_hash::FxHashMap;

use super::compile::{Arg, IExpr, ILit};
use super::terms::{ArithFn, Val};
use super::walk::eval_rule;
use super::{Grounder, PredId, lens, rounds, rules_of};
use crate::ground::{AtomId, GLit, GroundRule};
use crate::syntax::Term;

/// A level and a rank within it: the place of an atom of a stratum
/// grounded level by level.
pub(super) type Key = (i64, u32);

/// A rule instance: its head's predicate and arguments, and its body.
type Instance = (PredId, Vec<Val>, Vec<GLit>);

/// The state of a stratum grounded level by level.
pub(super) struct ByLevel {
    rank: FxHashMap<PredId, u32>,
    /// The last key completed, and the key being grounded.
    done: Option<Key>,
    current: Key,
    /// The rule instances whose heads are at later keys
    /// ([`ByLevel::put_off`]).
    deferred: BTreeMap<Key, Vec<Instance>>,
}

impl ByLevel {
    /// The key of the atom `p(.., last)` where `p` is of the stratum.
    pub(super) fn key(&self, p: PredId, last: Option<&Val>) -> Option<Key> {
        Some((level_of(last), *self.rank.get(&p)?))
    }

    /// Whether the atom `p(.., last)` is of the stratum and its key is
    /// done.
    pub(super) fn done_with(&self, p: PredId, last: Option<&Val>) -> bool {
        self.key(p, last)
            .is_some_and(|k| self.done.is_some_and(|d| k <= d))
    }

    /// Puts the instance `p(args) :- body` off where `p` is of the stratum
    /// and its head is at a key after the one being grounded; gives
    /// `args` back otherwise, for the instance to be kept now.
    pub(super) fn put_off(
        &mut self,
        p: PredId,
        args: Vec<Val>,
        body: &[GLit],
    ) -> Result<(), Vec<Val>> {
        let Some(key) = self.key(p, args.last()).filter(|&k| k != self.current) else {
            return Err(args);
        };
        debug_assert!(self.done.is_none_or(|d| key > d), "a head at a key done");
        self.deferred
            .entry(key)
            .or_default()
            .push((p, args, body.to_vec()));
        Ok(())
    }
}

/// The level of an atom whose last argument is `v`: an integer, the
/// lowest level for any other value.
pub(super) fn level_of(v: Option<&Val>) -> i64 {
    match v {
        Some(Val::Int(i)) => *i,
        _ => i64::MIN,
    }
}

/// The levels of a recursive stratum, an XY-stratification (Zaniolo, Arni
/// and Ong, DOOD 1993): the last argument of each of its predicates is a
/// level that no rule lowers. Each literal of the stratum is read at its
/// head's level (the same variable, or constant levels h >= b) or below it
/// (`H is B + c`, c >= 1), and some literal below it. Within a level the
/// components of the graph of the literals read at their head's level rank
/// the predicates, the lower ranks read by the higher. Grounded in the
/// order of their keys (level, rank), a key's atoms are complete when it
/// is done: no later key derives one.
pub(super) struct Levels {
    pub(super) rank: FxHashMap<PredId, u32>,
    /// Each rank's predicates, and whether they read each other at their
    /// own level.
    groups: Vec<Vec<PredId>>,
    cyclic: Vec<bool>,
    /// How far below its head's level each literal of the stratum is read,
    /// by rule and literal.
    offset: FxHashMap<(usize, usize), i64>,
}

pub(super) fn levels(g: &Grounder, stratum: &[PredId]) -> Option<Levels> {
    let local: FxHashMap<PredId, usize> =
        stratum.iter().enumerate().map(|(s, &p)| (p, s)).collect();
    if stratum
        .iter()
        .any(|&p| g.preds[p as usize].arity == 0 || g.preds[p as usize].control)
    {
        return None;
    }
    let mut deps: Vec<Vec<usize>> = vec![Vec::new(); stratum.len()];
    let mut self_loop = vec![false; stratum.len()];
    let mut offset = FxHashMap::default();
    for &p in stratum {
        let h = local[&p];
        for &r in &g.preds[p as usize].rules {
            let rule = &g.rules[r];
            for (i, l) in rule.body.iter().enumerate() {
                let (ILit::Pos(q, args) | ILit::Neg(q, args)) = l else {
                    continue;
                };
                let Some(&b) = local.get(q) else { continue };
                let off = match (rule.head.1.last(), args.last()) {
                    (Some(Arg::Var(vh)), Some(Arg::Var(vb))) if vh == vb => 0,
                    (Some(Arg::Var(vh)), Some(Arg::Var(vb))) => {
                        step_of(g, &local, &rule.body, *vh, *vb)?
                    }
                    (Some(Arg::Val(Val::Int(h))), Some(Arg::Val(Val::Int(b)))) if h >= b => h - b,
                    _ => return None,
                };
                offset.insert((r, i), off);
                if off == 0 {
                    deps[h].push(b);
                    self_loop[h] |= h == b;
                }
            }
        }
    }
    if !offset.values().any(|&o| o > 0) {
        return None;
    }
    let (mut rank, mut groups, mut cyclic) = (FxHashMap::default(), Vec::new(), Vec::new());
    super::super::deps::tarjan(
        stratum.len(),
        0..stratum.len(),
        |v, (k, _)| {
            let w = *deps[v].get(*k)?;
            *k += 1;
            Some(w)
        },
        |comp| {
            for &s in comp {
                rank.insert(stratum[s], groups.len() as u32);
            }
            cyclic.push(comp.len() > 1 || self_loop[comp[0]]);
            groups.push(comp.iter().map(|&s| stratum[s]).collect::<Vec<_>>());
        },
    );
    Some(Levels {
        rank,
        groups,
        cyclic,
        offset,
    })
}

/// c >= 1 where `body` sets `vh` c or more above `vb`: `vh is vb + c` or
/// `vh is c + vb`, or a literal of a predicate outside the stratum (in
/// `local`) whose clauses all rise by c or more from `vb`'s argument to
/// `vh`'s, a successor relation given by its facts, as `next(T, T1)` in
/// the event calculus's `holds(F, T1) :- next(T, T1), holds(F, T), ...`.
fn step_of(
    g: &Grounder,
    local: &FxHashMap<PredId, usize>,
    body: &[ILit],
    vh: u32,
    vb: u32,
) -> Option<i64> {
    let rises = |q: PredId, args: &[Arg]| {
        let at = |v| {
            args.iter()
                .position(|a| matches!(a, Arg::Var(x) if *x == v))
        };
        let (b, h) = (at(vb)?, at(vh)?);
        // The least step over the predicate's facts or its rules' heads.
        let least = |steps: &mut dyn Iterator<Item = (Option<i64>, Option<i64>)>| {
            steps
                .map(|step| match step {
                    (Some(b), Some(h)) if h - b >= 1 => Some(h - b),
                    _ => None,
                })
                .try_fold(i64::MAX, |m, c| Some(m.min(c?)))
                .filter(|&c| c < i64::MAX)
        };
        let int = |a: &Arg| match a {
            Arg::Val(Val::Int(i)) => Some(*i),
            _ => None,
        };
        let term = |t: &Term| match t {
            Term::Int(i) => Some(*i),
            _ => None,
        };
        let pred = &g.preds[q as usize];
        match pred.facts {
            Some(f) => least(&mut f.tuples().map(|(args, _)| (term(&args[b]), term(&args[h])))),
            None => least(&mut pred.rules.iter().map(|&r| {
                let head = &g.rules[r].head.1;
                (int(&head[b]), int(&head[h]))
            })),
        }
    };
    body.iter().find_map(|l| match l {
        ILit::Pos(q, args) if !local.contains_key(q) => rises(*q, args),
        ILit::Is(Arg::Var(v), IExpr::Op(ArithFn::Add, ab)) if *v == vh => match (&ab[0], &ab[1]) {
            (IExpr::Arg(Arg::Var(x)), IExpr::Arg(Arg::Val(Val::Int(c))))
            | (IExpr::Arg(Arg::Val(Val::Int(c))), IExpr::Arg(Arg::Var(x)))
                if *x == vb && *c >= 1 =>
            {
                Some(*c)
            }
            _ => None,
        },
        _ => None,
    })
}

/// The literals that read each predicate positively, at a constant level
/// or at any, as places (rule, literal).
type Reads = FxHashMap<(PredId, Option<i64>), Vec<(usize, usize)>>;

/// The literals of `reads` that read `p` at `level`: those at any level
/// and those at that constant level.
fn read_at(reads: &Reads, p: PredId, level: i64) -> impl Iterator<Item = (usize, usize)> + '_ {
    [None, Some(level)]
        .into_iter()
        .flat_map(move |at| reads.get(&(p, at)).into_iter().flatten().copied())
}

/// Grounds a stratum with levels key by key, in their order. A rule
/// instance whose head is at a later key waits for it in
/// [`ByLevel::deferred`], and a cyclic group reads its own key's atoms in
/// [`rounds`], so that a key's atoms are complete before a rule reads them
/// at a later key. As each acyclic key completes, `pruner` builds its
/// atoms' gates over those of the keys before, in one and-inverter graph,
/// and its sweep proves some of them constant: the readers grounded after
/// pass over an atom proved false and drop one proved true from their
/// bodies, which on a loop over a time index leaves the steps' dead
/// branches ungrounded. A cyclic key's atoms are inputs of the graph.
/// Returns the number of keys.
pub(super) fn evaluate_by_levels(
    g: &mut Grounder,
    stratum: &[PredId],
    lv: Levels,
    pruner: &mut super::super::finish::aig::Pruner,
) -> usize {
    let rule_ids = rules_of(g, stratum);
    // The rules, as places in `rule_ids`, and the literals that read each
    // predicate positively: within, at their heads' keys, and later, at
    // later keys.
    let (mut within, mut later) = (Reads::default(), Reads::default());
    for (k, &r) in rule_ids.iter().enumerate() {
        let hr = lv.rank[&g.rules[r].head.0];
        for (i, l) in g.rules[r].body.iter().enumerate() {
            if let ILit::Pos(q, args) = l
                && let Some(&qr) = lv.rank.get(q)
            {
                let at = match args.last() {
                    Some(Arg::Val(Val::Int(c))) => Some(*c),
                    _ => None,
                };
                let reads = if lv.offset[&(r, i)] == 0 && qr == hr {
                    &mut within
                } else {
                    &mut later
                };
                reads.entry((*q, at)).or_default().push((k, i));
            }
        }
    }
    g.by_level = Some(ByLevel {
        rank: lv.rank,
        done: None,
        current: (i64::MIN, u32::MAX),
        deferred: BTreeMap::new(),
    });
    // Round 0 defers every head to its key.
    for &r in &rule_ids {
        eval_rule(g, r, None);
    }
    let mut keys = 0;
    while !g.over() {
        let b = g.by_level.as_mut().expect("grounding by levels");
        let Some((key, instances)) = b.deferred.pop_first() else {
            break;
        };
        b.current = key;
        keys += 1;
        let (group, cyclic) = (&lv.groups[key.1 as usize], lv.cyclic[key.1 as usize]);
        let start = lens(g, group);
        let r0 = g.ground_rules.len();
        for (p, args, body) in instances {
            emit(g, key, p, args, body);
        }
        if cyclic {
            let mut from = start.clone();
            rounds(g, &rule_ids, group, &mut from, |_, s, _, due| {
                due.extend(read_at(&within, group[s], key.0))
            });
        }
        g.by_level.as_mut().expect("grounding by levels").done = Some(key);
        prune_key(g, pruner, key.0, group, &start, r0, cyclic);
        for (s, &p) in group.iter().enumerate() {
            let e = g.rels[p as usize].len();
            if e > start[s] {
                for (k, i) in read_at(&later, p, key.0).collect::<Vec<_>>() {
                    eval_rule(g, rule_ids[k], Some((i, (start[s], e))));
                }
            }
        }
    }
    g.by_level = None;
    keys
}

fn prune_key(
    g: &mut Grounder,
    pruner: &mut super::super::finish::aig::Pruner,
    level: i64,
    group: &[PredId],
    start: &[usize],
    r0: usize,
    cyclic: bool,
) {
    let atoms: Vec<AtomId> = group
        .iter()
        .zip(start)
        .flat_map(|(&p, &s)| g.rels[p as usize].ids[s..].to_vec())
        .collect();
    pruner.level(level);
    if cyclic {
        for a in atoms {
            pruner.input(a);
        }
        return;
    }
    let mut bodies: FxHashMap<AtomId, Vec<&[GLit]>> = FxHashMap::default();
    for r in &g.ground_rules[r0..] {
        bodies.entry(r.head).or_default().push(&r.body);
    }
    // An atom true in every world, a deterministic fact or derived from
    // them alone, is true; an atom of the stratum read but never derived
    // is false: its key is done. A loop's count read as a fact,
    // `step(T1) :- step(T), steps(N), T1 is T + 1, T1 < N`, left its steps
    // inputs of the graph, which kept the sweep from proving the steps'
    // dead branches at the loop's end (pmc1 at 150 steps grounded 46 903
    // atoms where its count written as a number grounds 32 845).
    let known = |x: AtomId| {
        if g.is_certain(x) {
            Some(true)
        } else if g.key_of(x).is_some() && !g.derived(x) {
            Some(false)
        } else {
            None
        }
    };
    let values: Vec<(AtomId, bool)> = atoms
        .iter()
        .filter_map(|&a| {
            let b = bodies.get(&a).map_or(&[][..], |b| &b[..]);
            pruner.gate(a, b, &known).map(|v| (a, v))
        })
        .collect();
    for (a, v) in values {
        if g.fixed.len() <= a as usize {
            g.fixed.resize(a as usize + 1, None);
        }
        g.fixed[a as usize] = Some(v);
    }
}

/// The rule instance `p(args) :- body` deferred to `key`, now grounded: a
/// negated atom of a key before, read before its key was done, is
/// resolved.
fn emit(g: &mut Grounder, key: Key, p: PredId, args: Vec<Val>, body: Vec<GLit>) {
    let mut lits = Vec::with_capacity(body.len());
    for l in body {
        if let GLit::Neg(x) = l
            && g.key_of(x).is_some_and(|k| k < key)
        {
            match (g.derived(x), g.proved_value(x)) {
                (false, _) | (true, Some(false)) => continue,
                (true, Some(true)) => return,
                (true, None) => {}
            }
        }
        lits.push(l);
    }
    let (head, _) = g.atom_id(p, &args);
    lits.sort_unstable();
    lits.dedup();
    g.keep_rule(GroundRule::new(head, lits));
}
