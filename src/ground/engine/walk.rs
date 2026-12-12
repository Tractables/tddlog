//! A rule's body walked against the relations, a semi-naive round's delta
//! first, and the instances it derives.

use std::rc::Rc;
use std::sync::LazyLock;

use rustc_hash::{FxHashMap, FxHashSet};

use super::builtins::solutions;
use super::compile::{
    Arg, Counted, ICollect, IExpr, ILit, IRule, arg_val, bound_at, eval_num, keys, side,
};
use super::levels::level_of;
use super::relation::keyed;
use super::terms::{NoValue, Val, compare};
use super::{Derivation, GroundError, Grounder, Part, PredId, lists};
use crate::ground::normalize::Weights;
use crate::ground::schedule::{Order, literal_vars, schedule_keyed};
use crate::ground::{AtomId, GLit, GroundRule, Prob};
use crate::syntax::{Builtin, CmpOp, Literal, Name, Term};

/// Binds the unbound variables of `args` to `vals`, recording them in
/// `bound`; false where a bound one, or a constant, differs.
fn unify_args(args: &[Arg], vals: &[Val], subst: &mut [Option<Val>], bound: &mut Vec<u32>) -> bool {
    for (a, &v) in args.iter().zip(vals) {
        match a {
            Arg::Val(c) if *c != v => return false,
            Arg::Val(_) => {}
            Arg::Var(x) => match subst[*x as usize] {
                None => {
                    subst[*x as usize] = Some(v);
                    bound.push(*x);
                }
                Some(b) if b != v => return false,
                Some(_) => {}
            },
        }
    }
    true
}

/// The lists of the template values of the solutions of a findall's goal
/// whose shared variables have the values `shared`, each with the literal
/// of the worlds where it is the list ([`lists::collect`]); `None` where the
/// grounding is given up.
pub(super) fn collect(
    g: &mut Grounder,
    c: &ICollect,
    shared: &[Val],
) -> Option<Vec<lists::Listed>> {
    let k = shared.len();
    let bound: Vec<(usize, Val)> = shared.iter().copied().enumerate().collect();
    let candidates = {
        let rel = &mut g.rels[c.aux as usize];
        let all = (0, rel.len());
        rel.candidates(&bound, None, all)
    };
    let rel = &g.rels[c.aux as usize];
    let answers: Vec<(Val, u32)> = candidates
        .into_iter()
        .filter(|&t| rel.tuple(t)[..k] == *shared)
        .map(|t| (rel.tuple(t)[k], rel.ids[t]))
        .collect();
    match lists::collect(g, &answers, c.gather, &c.text) {
        Ok(l) => Some(l),
        Err(e) => {
            g.terms.fail(e);
            None
        }
    }
}

/// The atoms of a findall's proofs: a switch is a leaf but where it is
/// certain or impossible, an atom of a counted predicate is derived by its
/// derivations, and the atoms of its lists by the rules they were given.
impl lists::Source for Grounder<'_> {
    fn node(&mut self, a: u32) -> lists::Node {
        if let Some(t) = self.truth(a) {
            return if t {
                lists::Node::True
            } else {
                lists::Node::False
            };
        }
        let pred = &self.preds[self.atoms[a as usize].0 as usize];
        if pred.switch.is_some() {
            return lists::Node::Leaf;
        }
        let derivations = self.derivations.remove(&a).unwrap_or_default();
        lists::Node::Derived(
            derivations
                .into_iter()
                .map(|d| {
                    let steps = d
                        .parts
                        .iter()
                        .filter_map(|p| match *p {
                            Part::Atom(b) => Some(lists::Step::Pos(b)),
                            Part::Neg(b) => Some(lists::Step::Neg(b)),
                            Part::Rank(r) => Some(lists::Step::Rank(r)),
                            Part::None => None,
                        })
                        .collect();
                    (d.group, steps)
                })
                .collect(),
        )
    }

    fn truth(&mut self, a: u32) -> Option<bool> {
        let pred = &self.preds[self.atoms[a as usize].0 as usize];
        match &pred.switch {
            Some(Weights::Fixed(q)) if *q == Prob::TRUE => Some(true),
            Some(Weights::Fixed(q)) if *q == Prob::FALSE => Some(false),
            Some(_) => None,
            None => self.fixed(a).or(self.certain(a).then_some(true)),
        }
    }

    fn known(&mut self) -> &mut FxHashMap<u32, Rc<[lists::Proof]>> {
        &mut self.proofs
    }

    fn list(&mut self, items: &[Val]) -> Val {
        let (nil, _) = self.terms.list_syms();
        self.terms.make_list(items, Val::Sym(nil))
    }

    fn show(&mut self, a: u32) -> String {
        self.display_atom(a).to_string()
    }

    fn fresh(&mut self) -> Result<u32, GroundError> {
        static STATES: LazyLock<Name> = LazyLock::new(|| Name::from(lists::LISTS));
        let (p, n) = match self.states {
            Some(s) => s,
            None => (self.pred(&STATES, 1, None), 0),
        };
        self.states = Some((p, n + 1));
        match self.atom_id(p, &[Val::Int(n)]) {
            (AtomId::MAX, _) => Err(GroundError::OutOfMemory),
            (id, _) => Ok(id),
        }
    }

    fn rule(&mut self, head: u32, body: &[lists::Lit]) -> Result<(), GroundError> {
        let lits: Vec<GLit> = body
            .iter()
            .map(|&(pos, a)| if pos { GLit::Pos(a) } else { GLit::Neg(a) })
            .collect();
        let parts = body
            .iter()
            .map(|&(pos, a)| if pos { Part::Atom(a) } else { Part::Neg(a) })
            .collect();
        self.derivations.entry(head).or_default().push(Derivation {
            body: lits.clone(),
            group: 0,
            stamp: self.stamp,
            parts,
        });
        let mut lits = lits;
        lits.sort_unstable();
        lits.dedup();
        self.keep_rule(GroundRule::new(head, lits));
        self.check()
    }
}

/// Evaluate rule `r`. With `delta = Some((i, range))`, body literal `i` ranges
/// only over tuples in `range` of its relation, and the walk joins the rest
/// of the body to them where that pays ([`from_delta`], [`from_pays`]).
pub(super) fn eval_rule(g: &mut Grounder, r: usize, delta: Option<(usize, (usize, usize))>) {
    // A rule without variables, every rule of a ground program, is walked
    // in its own order: each of its atoms is a lookup, so the walk from the
    // round's atom reaches no fewer, and the one case [`from_pays`] takes it
    // (the atom first of the rule's atoms, the next one's relation empty)
    // orders the body as the rule's own order does. Building that order for
    // each of a million rules and rounds cost more than their walks.
    if let Some((i, range)) = delta
        && i > 0
        && g.rules[r].num_vars > 0
    {
        let variant = match g.from_delta.remove(&(r, i)) {
            Some(variant) => variant,
            None => from_delta(g, r, i),
        };
        let pays = from_pays(g, &variant, range);
        if pays {
            walk_rule(g, &variant.rule, Some((variant.at, range)));
        }
        g.from_delta.insert((r, i), variant);
        if pays {
            return;
        }
    }
    // Grounding a rule adds atoms and ground rules but never rules, so the
    // rule is lent out for the walk and put back.
    let rule = std::mem::take(&mut g.rules[r]);
    walk_rule(g, &rule, delta);
    g.rules[r] = rule;
}

/// Grounds `rule`, its body walked in order, literal `i` of `delta` over
/// the tuples in its range.
fn walk_rule(g: &mut Grounder, rule: &IRule, delta: Option<(usize, (usize, usize))>) {
    if rule.counted.is_some() {
        g.stamp += 1;
        g.parts.clear();
        g.parts.resize(rule.body.len(), Part::None);
    }
    let mut w = std::mem::take(&mut g.walk);
    w.subst.clear();
    w.subst.resize(rule.num_vars as usize, None);
    w.body_atoms.clear();
    w.trail.clear();
    w.choices.clear();
    w.deferred.clear();
    ground_body(g, rule, delta, &mut w);
    g.walk = w;
}

/// A rule as a semi-naive round walks it from one of its atoms
/// ([`from_delta`]).
pub(super) struct FromDelta {
    rule: IRule,
    /// The place of the atom in the body.
    at: usize,
    /// The positive atoms the rule's own order joins before the atom, and
    /// their arguments bound there.
    before: Vec<(PredId, Vec<usize>)>,
    /// The positive atom joined after it, its arguments bound there, and
    /// the expression of its key ([`IsKey`](super::compile::IsKey)) where the value the key's test
    /// compares with is bound there too.
    next: Option<(PredId, Vec<usize>, Option<IExpr>)>,
}

/// Rule `r` with its body ordered from literal `i`, a positive atom: that
/// atom first, the others joined to it ([`Order::From`]). A semi-naive
/// round walks it with the round's new tuples in that atom, so that the
/// walk starts from them. In the rule's own order the round would walk
/// every binding of the atoms before it to find the few that meet a new
/// tuple: pcfg's `state(W, [s|S])` comes after its demand
/// `'$m_state_bb'(W, [o, m|S])`, and each of pcfg24's 43 rounds walked its
/// 368 518 demands. The atoms and rules are those of the rule's own order;
/// the order in which the walk makes them is another.
pub(super) fn from_delta(g: &Grounder, r: usize, i: usize) -> FromDelta {
    let clause = &g.clauses[r];
    let switch = |j: usize| match &clause.body[j] {
        Literal::Pos(a) | Literal::Neg(a) => g
            .pred_id(&a.name, a.args.len())
            .is_some_and(|(_, switch)| switch),
        _ => false,
    };
    let schedule = |order| {
        let keys = |j: usize| g.keys_of(&clause.body[j]);
        schedule_keyed(&clause.body, &mut FxHashSet::default(), switch, keys, order)
            .expect("a compiled rule's body is scheduled from any of its atoms")
    };
    // The rule's body is compiled in this order ([`compile_rule`]).
    let own = schedule(Order::Join);
    let ordered = schedule(Order::From(own[i]));
    let rule = &g.rules[r];
    let mut place = vec![0; own.len()];
    for (k, &c) in own.iter().enumerate() {
        place[c] = k;
    }
    let body: Vec<ILit> = ordered
        .iter()
        .map(|&c| rule.body[place[c]].clone())
        .collect();
    let counted = rule
        .counted
        .as_ref()
        .map(|c| Counted::new(c.group, &ordered));
    let at = ordered
        .iter()
        .position(|&c| c == own[i])
        .expect("the atom is in the body");
    // The positive atom at place `k` of `lits`, in the order `order` of
    // the clause's literals, and its arguments bound by the literals before.
    let atom_at = |lits: &[ILit], order: &[usize], k: usize| {
        let ILit::Pos(p, _) = &lits[k] else {
            return None;
        };
        let Literal::Pos(a) = &clause.body[order[k]] else {
            unreachable!("a positive atom of the rule is one of the clause")
        };
        let bound: FxHashSet<String> = order[..k]
            .iter()
            .flat_map(|&c| literal_vars(&clause.body[c]))
            .collect();
        let at_bound = (0..a.args.len())
            .filter(|&pos| match &a.args[pos] {
                Term::Var(v) => bound.contains(v),
                _ => true,
            })
            .collect();
        Some((*p, at_bound))
    };
    let before = (0..i)
        .filter_map(|k| atom_at(&rule.body, &own, k))
        .collect();
    let keys = keys(&body);
    let next = (at + 1..body.len()).find_map(|k| {
        let (p, bound) = atom_at(&body, &ordered, k)?;
        let key = keys[k]
            .as_ref()
            .filter(|key| bound_at(&body, k, &key.result))
            .map(|key| key.expr.clone());
        Some((p, bound, key))
    });
    FromDelta {
        rule: IRule {
            head: rule.head.clone(),
            keys,
            body,
            source: ordered,
            num_vars: rule.num_vars,
            counted,
        },
        at,
        before,
        next,
    }
}

/// Whether a round with the new tuples `range` in the atom `v` starts
/// from walks `v` rather than rule `r` in its own order: where the new
/// tuples, times the tuples the atom joined next is expected to match for
/// each, are fewer than the bindings the own order is expected to walk to
/// reach the atom, the product of the tuples each atom before it is
/// expected to match. A relation is expected to hold as many tuples for a
/// value of an argument as it holds for each of the values there, the
/// fewest over the arguments bound, or as many as it holds for each value
/// of the atom's key where the key's test is bound ([`IsKey`](super::compile::IsKey)): a loop
/// written from its end, `s(T) :- T > 0, J is T - 1, s(J), route(J)`,
/// reaches its demand `s(T)` from each new `s(J)` through `J is T - 1`
/// alone, and in its own order walked every demand each round. The walk
/// from the new tuples pays
/// where it reaches the next atom by a value that few of its tuples share,
/// pcfg's demand by its whole state, and where the own order reaches the
/// atom only after a join, as PSouffle's side-channel analyses do after
/// the demand `'$m_rand_f'`, which binds nothing, through each of
/// `xor_assign_left(TO, FROM1)`'s tuples. The own order pays where the
/// walk from the new tuples can reach the next atom by none of its values,
/// or by one that all share: the label of DeepProbLog's handwritten
/// formulas, the same in each demand of `parse(Symbols, Label)`, as each
/// demand of `parse([N1, *, N2|T], R)` meets the new tuple
/// `parse([N3|T], R)` only through `N3 is N1 * N2`.
fn from_pays(g: &mut Grounder, v: &FromDelta, (s, e): (usize, usize)) -> bool {
    let expected = |g: &mut Grounder, p: PredId, bound: &[usize]| {
        let rel = &mut g.rels[p as usize];
        let n = rel.len();
        if bound.is_empty() || n == 0 {
            return n;
        }
        // Every argument bound: a lookup, which matches one tuple at most
        // and needs no index. An index built only to tell it would hold a
        // key per tuple: pcfg's demand of a state, bound whole, from each
        // of its tens of millions of demands.
        if bound.len() == rel.arity {
            return 1;
        }
        for &pos in bound {
            rel.ensure_index(pos);
        }
        bound
            .iter()
            .map(|&pos| n.div_ceil(rel.index[pos].len().max(1)))
            .min()
            .unwrap_or(n)
    };
    let from = match &v.next {
        Some((q, bound, key)) => {
            let mut each = expected(g, *q, bound);
            // A key's list holds as many tuples as each of its values.
            if let Some(expr) = key {
                let k = keyed(g, *q, expr);
                let rel = &g.rels[*q as usize];
                let values = rel.keyed[k].1.as_ref().map_or(1, |l| l.len());
                each = each.min(rel.len().div_ceil(values.max(1)));
            }
            (e - s).saturating_mul(each)
        }
        None => e - s,
    };
    let mut own = 1usize;
    for (p, bound) in &v.before {
        own = own.saturating_mul(expected(g, *p, bound));
    }
    from < own
}

fn resolve(args: &[Arg], subst: &[Option<Val>]) -> Vec<Val> {
    args.iter()
        .map(|a| match a {
            Arg::Var(v) => subst[*v as usize].expect("variable bound by schedule"),
            Arg::Val(v) => *v,
        })
        .collect()
}

/// `f` of the values of `args`, resolved on the stack where they fit, for a
/// lookup that keeps no key.
fn with_resolved<R>(args: &[Arg], subst: &[Option<Val>], f: impl FnOnce(&[Val]) -> R) -> R {
    const ON_STACK: usize = 8;
    if args.len() > ON_STACK {
        return f(&resolve(args, subst));
    }
    let mut vals = [Val::Int(0); ON_STACK];
    for (slot, a) in vals.iter_mut().zip(args) {
        *slot = match a {
            Arg::Var(v) => subst[*v as usize].expect("variable bound by schedule"),
            Arg::Val(v) => *v,
        };
    }
    f(&vals[..args.len()])
}

/// Records what body literal `i` of a counted rule contributes to the
/// derivation being walked ([`Part`]).
fn part(g: &mut Grounder, rule: &IRule, i: usize, p: Part) {
    if rule.counted.is_some() {
        g.parts[i] = p;
    }
}

/// Records body literal `i`'s ground literal (if any) in both [`part`] and
/// `body_atoms`.
fn push_body_lit(
    g: &mut Grounder,
    rule: &IRule,
    i: usize,
    lit: Option<GLit>,
    body_atoms: &mut Vec<GLit>,
) {
    let p = match lit {
        None => Part::None,
        Some(GLit::Pos(a)) => Part::Atom(a),
        Some(GLit::Neg(a)) => Part::Neg(a),
    };
    part(g, rule, i, p);
    body_atoms.extend(lit);
}

/// Records the derivation of `head :- body` by a counted rule: another
/// clause's derivation of a ground rule, or another substitution's in the
/// same walk, is another proof; the same clause's in a later walk is the
/// same proof walked again.
fn derive(g: &mut Grounder, head: AtomId, body: &[GLit], c: &Counted) {
    let stamp = g.stamp;
    let derivations = g.derivations.entry(head).or_default();
    if derivations
        .iter()
        .any(|d| d.body == body && d.group == c.group && d.stamp != stamp)
    {
        return;
    }
    let parts: Vec<Part> = c
        .order
        .iter()
        .map(|&k| g.parts[k])
        .filter(|&p| p != Part::None)
        .collect();
    derivations.push(Derivation {
        body: body.to_vec(),
        group: c.group,
        stamp,
        parts,
    });
}

/// A rule's walk ([`ground_body`]): the substitution, the body literals
/// kept so far, the variables bound in the order they were (the trail), and
/// a choice for each body literal entered.
#[derive(Default)]
pub(super) struct Walk {
    subst: Vec<Option<Val>>,
    body_atoms: Vec<GLit>,
    trail: Vec<u32>,
    choices: Vec<Choice>,
    /// The arithmetic errors taken back ([`defer`]), innermost last.
    pub(super) deferred: Vec<Deferred>,
}

/// An arithmetic error that a literal raised before the walk read every
/// literal written before it, which ProbLog reads first: the walk goes on
/// over those literals alone, and raises the error where they all hold.
pub(super) struct Deferred {
    /// The number of choices made when it was raised: backtracking to an
    /// earlier one drops it.
    choices: usize,
    /// The place in the clause of the literal that raised it.
    at: usize,
    error: GroundError,
}

/// Body literal `i` as a walk entered it: its alternatives not yet taken,
/// and the lengths of the trail and of the body literals before it, to
/// which the walk returns before it takes the next.
struct Choice {
    i: usize,
    alts: Alts,
    trail: usize,
    atoms: usize,
}

/// The alternatives of a body literal that a walk has not taken yet.
pub(super) enum Alts {
    /// The literal, not tried yet, which has one alternative or none.
    Once,
    /// None left.
    Spent,
    /// A positive literal's tuples from candidate `next` on, `bound` its
    /// arguments bound as the walk entered it.
    Tuples {
        candidates: Vec<usize>,
        next: usize,
        bound: Vec<(usize, Val)>,
    },
    /// The values from `next` to `hi` of `between(lo, hi, X)`.
    Range { lo: i64, next: Option<i64>, hi: i64 },
    /// A built-in's solutions from `next` on.
    Solutions { sols: Vec<Vec<Val>>, next: usize },
    /// A findall's lists from `next` on, each with the literal of the
    /// worlds where it is the list ([`collect`]).
    Lists {
        lists: Vec<lists::Listed>,
        next: usize,
    },
}

/// Unbinds the variables the trail holds past `mark`.
fn unbind(subst: &mut [Option<Val>], trail: &mut Vec<u32>, mark: usize) {
    for x in trail.drain(mark..) {
        subst[x as usize] = None;
    }
}

/// Binds `x`, which is free, to `v`, on the trail.
fn bind(subst: &mut [Option<Val>], trail: &mut Vec<u32>, x: u32, v: Val) {
    subst[x as usize] = Some(v);
    trail.push(x);
}

/// Walks `rule`'s body depth first, each literal's alternatives in turn,
/// and keeps a ground rule for each way through it ([`keep_walked`]). The walk
/// keeps its choices in `w`, not on the call stack: a body of thousands of
/// literals (a comparison of two numbers of 30000 bits, bit by bit) took a
/// stack frame for each and overflowed the stack.
pub(super) fn ground_body(
    g: &mut Grounder,
    rule: &IRule,
    delta: Option<(usize, (usize, usize))>,
    w: &mut Walk,
) {
    let mut i = 0;
    loop {
        if g.over() {
            return;
        }
        let checking = w.deferred.last().map(|d| d.at);
        if i == rule.body.len() {
            match checking {
                // The literals before the one that raised it all hold.
                Some(_) => {
                    let d = w.deferred.pop().expect("an error deferred");
                    g.terms.fail(d.error);
                    return;
                }
                None => keep_walked(g, rule, &w.subst, &w.body_atoms),
            }
        } else if checking.is_some_and(|at| unchecked(g, rule, i, at, &w.subst)) {
            i += 1;
            continue;
        } else {
            let clean = g.terms.error.is_none();
            let alts = enter(g, rule, i, delta, &w.subst, checking.is_some());
            if clean && defer(g, rule, i, w.choices.len(), &mut w.deferred) {
                i += 1;
                continue;
            }
            w.choices.push(Choice {
                i,
                alts,
                trail: w.trail.len(),
                atoms: w.body_atoms.len(),
            });
        }
        // The innermost choice's next alternative, the choices with none
        // left dropped.
        loop {
            let n = w.choices.len();
            let Some(c) = w.choices.last_mut() else {
                return;
            };
            unbind(&mut w.subst, &mut w.trail, c.trail);
            w.body_atoms.truncate(c.atoms);
            while w.deferred.last().is_some_and(|d| d.choices >= n) {
                w.deferred.pop();
            }
            let clean = g.terms.error.is_none();
            let took = take(
                g,
                rule,
                c.i,
                &mut c.alts,
                &mut w.subst,
                &mut w.trail,
                &mut w.body_atoms,
            );
            // A literal whose error is deferred passes, as one that held.
            let at = c.i;
            if (clean && defer(g, rule, at, n, &mut w.deferred)) || took {
                i = at + 1;
                break;
            }
            w.choices.pop();
        }
    }
}

/// Takes back the arithmetic error that literal `i` of `rule` raised,
/// with `choices` choices made, where a literal written before it is
/// walked after it: ProbLog, which reads the body in the clause's order,
/// raises it only for a binding that every literal before it accepts, and
/// the walk checks those first ([`Deferred`]). In the rule of a demand,
/// which keeps of the literals before it only those that bear on what it
/// demands, the error is not raised: the rule the demand was made from
/// raises it, where its literals before it hold.
pub(super) fn defer(
    g: &mut Grounder,
    rule: &IRule,
    i: usize,
    choices: usize,
    deferred: &mut Vec<Deferred>,
) -> bool {
    if !matches!(g.terms.error, Some(GroundError::Arithmetic(_))) {
        return false;
    }
    let demand = g.preds[rule.head.0 as usize].control;
    let at = rule.source[i];
    // A switch rejects no binding, whatever its place.
    let read = |k: usize| {
        rule.source[k] > at || matches!(rule.body[k], ILit::Switch(..) | ILit::NegSwitch(..))
    };
    if !demand && (i + 1..rule.body.len()).all(read) {
        return false;
    }
    let error = g.terms.error.take().expect("an arithmetic error");
    if demand {
        // The literal fails.
        return false;
    }
    deferred.push(Deferred { choices, at, error });
    true
}

/// Whether the walk that checks the literals written before the one at
/// place `at` of the clause ([`Deferred`]) passes over literal `i`: a
/// literal written after it, a switch, which rejects no binding, and a
/// negation of an atom of the recursive component being ground whose
/// possibility is not known yet, which ProbLog reads as possible.
fn unchecked(g: &Grounder, rule: &IRule, i: usize, at: usize, subst: &[Option<Val>]) -> bool {
    rule.source[i] >= at
        || match &rule.body[i] {
            ILit::Switch(..) | ILit::NegSwitch(..) => true,
            ILit::Neg(p, args) => g.current_stratum.contains(p) && !g.complete(*p, args, subst),
            _ => false,
        }
}

/// Keeps the ground rule of `rule` that a walk found, its body literals
/// `body_atoms` under `subst`.
fn keep_walked(g: &mut Grounder, rule: &IRule, subst: &[Option<Val>], body_atoms: &[GLit]) {
    let head_args = resolve(&rule.head.1, subst);
    if let Some(b) = &mut g.by_level
        && let Some(&r) = b.rank.get(&rule.head.0)
    {
        let key = (level_of(head_args.last()), r);
        if key != b.current {
            debug_assert!(b.done.is_none_or(|d| key > d), "a head at a key done");
            b.deferred
                .entry(key)
                .or_default()
                .push((rule.head.0, head_args, body_atoms.to_vec()));
            return;
        }
    }
    // The atoms of facts read for the first time, under a demand.
    if !g.unread.is_empty() {
        for l in body_atoms {
            let a = l.atom() as usize;
            if g.unread.get(a).is_some_and(|&u| u) {
                g.unread[a] = false;
                g.read.push(a as AtomId);
            }
        }
    }
    let (head, new) = g.atom_id(rule.head.0, &head_args);
    if g.preds[rule.head.0 as usize].control {
        g.demands += new as usize;
        return; // control atoms exist only to drive grounding
    }
    // A rule whose body atoms are all true in every world makes its
    // head so, and the head's other derivations say nothing: a closure
    // of deterministic facts, PSouffle's `equal_assign`, derives each
    // of its atoms once per atom between, and kept a rule for each.
    let counted = rule.counted.is_some();
    if !counted && g.certain(head) {
        return;
    }
    let mut body = body_atoms.to_vec();
    body.sort_unstable();
    body.dedup();
    if let Some(c) = &rule.counted {
        derive(g, head, &body, c);
    }
    if !counted
        && body
            .iter()
            .all(|l| matches!(*l, GLit::Pos(a) if g.certain(a)))
    {
        if g.certain.len() <= head as usize {
            g.certain.resize(head as usize + 1, false);
        }
        g.certain[head as usize] = true;
    }
    g.keep_rule(GroundRule::new(head, body));
}

/// The alternatives of body literal `i`, entered under `subst`: the tuples
/// of a positive literal with a free argument (or walked over `delta`'s
/// range), the values of `between/3` and the solutions of another built-in;
/// any other literal has one alternative or none ([`Alts::Once`]).
pub(super) fn enter(
    g: &mut Grounder,
    rule: &IRule,
    i: usize,
    delta: Option<(usize, (usize, usize))>,
    subst: &[Option<Val>],
    checking: bool,
) -> Alts {
    g.walked += 1;
    match &rule.body[i] {
        ILit::Pos(p, args) => {
            let range = match delta {
                Some((j, range)) if j == i => Some(range),
                _ => None,
            };
            // Every argument bound, as in every literal of a ground program:
            // the tuple is the atom, looked up at once, and walked over a
            // range it is there where its place is. Its candidates from the
            // posting lists were the same one tuple, after an index of every
            // position of the relation.
            if args.iter().all(|a| {
                matches!(a, Arg::Val(_)) || matches!(a, Arg::Var(v) if subst[*v as usize].is_some())
            }) {
                let Some((s, e)) = range else {
                    return Alts::Once;
                };
                let rel = &g.rels[*p as usize];
                return match with_resolved(args, subst, |vals| rel.place(vals)) {
                    Some(t) if s <= t && t < e => Alts::Once,
                    _ => Alts::Spent,
                };
            }
            // Candidate tuple indices, from the bound arguments' posting
            // lists, in the delta range where there is one. Scanning the
            // whole delta range instead would visit fifty times the
            // candidates on cora500, each of whose facts of `haswordtitle`
            // is a rule guarded by its magic atom, grounded against the many
            // new magic tuples of a round.
            let bound: Vec<(usize, Val)> = args
                .iter()
                .enumerate()
                .filter_map(|(pos, a)| match a {
                    Arg::Val(v) => Some((pos, *v)),
                    Arg::Var(v) => subst[*v as usize].map(|val| (pos, val)),
                })
                .collect();
            // And by the value of the expression a later test computes
            // over the tuple, where the value it is tested against is bound
            // ([`IsKey`](super::compile::IsKey)), but where the walk checks the literals before
            // an error ([`Deferred`]), which may not reach the test.
            let key = rule.keys[i]
                .as_ref()
                .filter(|_| !checking)
                .and_then(|key| Some((&key.expr, arg_val(&key.result, subst)?)))
                .map(|(expr, x)| (keyed(g, *p, expr), x));
            let rel = &mut g.rels[*p as usize];
            let range = range.unwrap_or((0, rel.len()));
            let candidates = rel.candidates(&bound, key, range);
            Alts::Tuples {
                candidates,
                next: 0,
                bound,
            }
        }
        ILit::Builtin(b, args, false) => {
            let vals: Vec<Option<Val>> = args.iter().map(|a| arg_val(a, subst)).collect();
            // The range of `between/3`, walked without listing it.
            if *b == Builtin::Between && vals[2].is_none() {
                return match (vals[0], vals[1]) {
                    (Some(Val::Int(lo)), Some(Val::Int(hi))) => Alts::Range {
                        lo,
                        next: (lo <= hi).then_some(lo),
                        hi,
                    },
                    _ => Alts::Spent,
                };
            }
            Alts::Solutions {
                sols: solutions(&mut g.terms, *b, &vals),
                next: 0,
            }
        }
        ILit::Collect(c) => {
            if let Some(v) = arg_val(&c.result, subst)
                && g.terms.items(v).is_none()
            {
                let result = g.terms.term_of(v);
                g.terms.fail(lists::not_a_list(&c.text, &result));
                return Alts::Spent;
            }
            let shared = resolve(&c.shared, subst);
            match collect(g, c, &shared) {
                Some(lists) => Alts::Lists { lists, next: 0 },
                None => Alts::Spent,
            }
        }
        _ => Alts::Once,
    }
}

/// Takes literal `i`'s next alternative left in `alts`: binds its
/// variables, on the trail, and adds its body literal. False where none is
/// left.
fn take(
    g: &mut Grounder,
    rule: &IRule,
    i: usize,
    alts: &mut Alts,
    subst: &mut [Option<Val>],
    trail: &mut Vec<u32>,
    body_atoms: &mut Vec<GLit>,
) -> bool {
    match alts {
        Alts::Spent => false,
        Alts::Once => {
            *alts = Alts::Spent;
            take_once(g, rule, i, subst, trail, body_atoms)
        }
        Alts::Tuples {
            candidates,
            next,
            bound,
        } => {
            let ILit::Pos(p, args) = &rule.body[i] else {
                unreachable!("tuples of a positive literal")
            };
            let p = *p as usize;
            let control = g.preds[p].control;
            while let Some(&t) = candidates.get(*next) {
                *next += 1;
                let rel = &g.rels[p];
                let tuple = rel.tuple(t);
                if !bound.iter().all(|(pos, v)| tuple[*pos] == *v) {
                    continue;
                }
                let mark = trail.len();
                let id = rel.ids[t];
                let fixed = g.fixed(id);
                if !unify_args(args, tuple, subst, trail) || fixed == Some(false) {
                    unbind(subst, trail, mark);
                    continue;
                }
                let lit = (!control && fixed != Some(true)).then_some(GLit::Pos(id));
                push_body_lit(g, rule, i, lit, body_atoms);
                return true;
            }
            false
        }
        Alts::Range { lo, next, hi } => {
            let ILit::Builtin(_, args, _) = &rule.body[i] else {
                unreachable!("the range of between/3")
            };
            while let Some(x) = next.take() {
                *next = (x < *hi).then(|| x + 1);
                let mark = trail.len();
                if unify_args(&args[2..], &[Val::Int(x)], subst, trail) {
                    part(g, rule, i, Part::Rank((x - *lo) as u32));
                    return true;
                }
                unbind(subst, trail, mark);
            }
            false
        }
        Alts::Solutions { sols, next } => {
            let ILit::Builtin(_, args, _) = &rule.body[i] else {
                unreachable!("the solutions of a built-in")
            };
            while let Some(sol) = sols.get(*next) {
                let rank = *next;
                *next += 1;
                let mark = trail.len();
                if unify_args(args, sol, subst, trail) {
                    part(g, rule, i, Part::Rank(rank as u32));
                    return true;
                }
                unbind(subst, trail, mark);
            }
            false
        }
        Alts::Lists { lists, next } => {
            let ILit::Collect(c) = &rule.body[i] else {
                unreachable!("the lists of a findall")
            };
            while let Some(&(list, cond)) = lists.get(*next) {
                *next += 1;
                let mark = trail.len();
                if !unify_args(std::slice::from_ref(&c.result), &[list], subst, trail) {
                    unbind(subst, trail, mark);
                    continue;
                }
                let lit = cond.map(|(pos, a)| GLit::new(a, pos));
                push_body_lit(g, rule, i, lit, body_atoms);
                return true;
            }
            false
        }
    }
}

/// Takes the one alternative of literal `i` ([`Alts::Once`]), if it has
/// one. Where it has none the walk unbinds what this bound.
fn take_once(
    g: &mut Grounder,
    rule: &IRule,
    i: usize,
    subst: &mut [Option<Val>],
    trail: &mut Vec<u32>,
    body_atoms: &mut Vec<GLit>,
) -> bool {
    match &rule.body[i] {
        ILit::Pos(p, args) => {
            let p = *p;
            let Some(id) = with_resolved(args, subst, |vals| g.lookup_atom(p, vals)) else {
                return false;
            };
            let fixed = g.fixed(id);
            if fixed == Some(false) {
                return false;
            }
            let lit =
                (!g.preds[p as usize].control && fixed != Some(true)).then_some(GLit::Pos(id));
            push_body_lit(g, rule, i, lit, body_atoms);
            true
        }
        ILit::Neg(p, args) => {
            if g.current_stratum.contains(p) && !g.complete(*p, args, subst) {
                // Same recursive component: possibility unknown yet.
                let id = with_resolved(args, subst, |vals| g.placeholder_atom(*p, vals));
                push_body_lit(g, rule, i, Some(GLit::Neg(id)), body_atoms);
                return true;
            }
            match with_resolved(args, subst, |vals| g.lookup_atom(*p, vals)) {
                // An atom true in every world: the literal is false. Kept
                // as a literal, it would not stop a demand, whose rule
                // drops its body: cplint's left-corner grammar demanded
                // every derivation of a goal's third clause behind
                // `\+ lc(G, B, rule(G, [B|_]))`, which holds nowhere.
                Some(id) if g.fixed(id) == Some(true) || g.certain(id) => false,
                Some(id) if g.fixed(id) == Some(false) => {
                    push_body_lit(g, rule, i, None, body_atoms);
                    true
                }
                // Possible atom: keep the negative literal.
                Some(id) => {
                    push_body_lit(g, rule, i, Some(GLit::Neg(id)), body_atoms);
                    true
                }
                // Impossible atom: the literal is true.
                None => {
                    push_body_lit(g, rule, i, None, body_atoms);
                    true
                }
            }
        }
        ILit::Switch(p, args) => {
            let (id, _) = with_resolved(args, subst, |vals| g.atom_id(*p, vals));
            push_body_lit(g, rule, i, Some(GLit::Pos(id)), body_atoms);
            true
        }
        ILit::NegSwitch(p, args) => {
            let (id, _) = with_resolved(args, subst, |vals| g.atom_id(*p, vals));
            push_body_lit(g, rule, i, Some(GLit::Neg(id)), body_atoms);
            true
        }
        ILit::Cmp(op, a, b) => {
            let arithmetic = op.arithmetic();
            let sides = [
                side(&g.terms, a, subst, arithmetic),
                side(&g.terms, b, subst, arithmetic),
            ];
            let [x, y] = sides.map(|s| s.map_err(NoValue::error));
            match (x, y) {
                (Err(Some(e)), _) | (_, Err(Some(e))) => {
                    g.terms.fail(e);
                    false
                }
                (Ok(x), Ok(y)) => compare(&mut g.terms, *op, x, y),
                (Err(None), Ok(y)) if *op == CmpOp::Eq => match a.as_arg() {
                    Some(Arg::Var(v)) => {
                        bind(subst, trail, *v, y);
                        true
                    }
                    _ => false,
                },
                (Ok(x), Err(None)) if *op == CmpOp::Eq => match b.as_arg() {
                    Some(Arg::Var(v)) => {
                        bind(subst, trail, *v, x);
                        true
                    }
                    _ => false,
                },
                // An unbound side fails the literal.
                _ => false,
            }
        }
        ILit::Is(v, e) => {
            let x = match eval_num(&g.terms, e, subst) {
                Ok(n) => n.rounded().val(),
                Err(why) => {
                    if let Some(e) = why.error() {
                        g.terms.fail(e);
                    }
                    return false;
                }
            };
            unify_args(std::slice::from_ref(v), &[x], subst, trail)
        }
        // Taken apart where the term is bound, built from its bound
        // arguments otherwise.
        ILit::Build(target, name, args) => match arg_val(target, subst) {
            Some(Val::Fn(id)) => {
                let key = g.terms.keys.list(id as usize);
                key[0] == Val::Sym(*name) && key.len() == 1 + args.len() && {
                    let vals: Vec<Val> = key[1..].to_vec();
                    unify_args(args, &vals, subst, trail)
                }
            }
            Some(_) => false,
            None => {
                let vals = resolve(args, subst);
                let v = g.terms.intern_fn(*name, &vals, true);
                unify_args(std::slice::from_ref(target), &[v], subst, trail)
            }
        },
        // A negated built-in holds where no solution matches its arguments.
        ILit::Builtin(b, args, _) => {
            let vals: Vec<Option<Val>> = args.iter().map(|a| arg_val(a, subst)).collect();
            !solutions(&mut g.terms, *b, &vals).iter().any(|s| {
                args.iter()
                    .zip(s)
                    .all(|(a, v)| arg_val(a, subst) == Some(*v))
            })
        }
        // enter() gives a findall its lists as alternatives (Alts::Lists).
        ILit::Collect(_) => unreachable!("a findall is taken from its lists"),
    }
}
