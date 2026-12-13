//! Linear recursion written without recursion, by vertex elimination:
//! Gaussian elimination for the algebraic path problem (Tarjan, "A unified
//! approach to path problems", JACM 1981), used as cycle breaking.
//!
//! A recursive component in which every rule reads at most one atom of the
//! component, and that one positively, is a reachability problem. Take a
//! node for each atom of the component and a source node `s`. A rule
//! `h :- b, L`, with `b` in the component and `L` the rest of its body, is
//! an edge from `b` to `h` labelled `L`; a rule `h :- L` that reads no atom
//! of the component is an edge from `s` to `h`. In each world the least
//! model holds `h` exactly when some path leads from `s` to `h` along edges
//! whose labels hold there: the labels read only atoms below the component,
//! which are two-valued in every world, and each rule passes truth along
//! one edge.
//!
//! The nodes are eliminated one at a time, and each label keeps one
//! meaning throughout: the label of `i → j` holds in a world exactly when
//! `j` follows from `i` there through a chain of the component's rules
//! whose intermediate atoms have all been eliminated. On a path program,
//! whose atoms are `path(X, t)` for a fixed target `t`, it is
//! `reach(i, j, S)`: a path from `i` to `j` whose inner nodes all lie in
//! `S`, the nodes eliminated so far. At the start `S` is empty and the
//! labels are the rules' bodies. Eliminating `k` is Floyd and Warshall's
//! step, one world at a time, for each `i` with an edge into `k` and each
//! `j ≠ i` with an edge out of it:
//!
//! ```text
//! reach(i, j, S+k) :- reach(i, j, S).                  % avoids k
//! reach(i, j, S+k) :- reach(i, k, S), reach(k, j, S).  % passes through k
//! ```
//!
//! A path that comes back to where it started adds nothing to
//! reachability, so `i → i` is never made. The eliminated atom keeps its
//! definition, its labels as it goes:
//!
//! ```text
//! v_k  ⇔  A(k) ∨ ⋁_{j > k} v_j ∧ L(j, k)
//! ```
//!
//! where `A(k)` and `L(j, k)` are the labels of `s → v_k` and `v_j → v_k`:
//! of a path from `s` to `v_k`, take the last node before `v_k` that goes
//! after it; the rest of the path runs through nodes that went before
//! `v_k`. Each node reads only nodes that go after it, so the program
//! becomes acyclic, and its atoms keep their names, so queries, evidence
//! and the components above read them as before.
//!
//! A label that is a disjunction of several bodies and is conjoined with
//! another becomes an atom of its own, named for what it means:
//! `'$via'(I, J, K)` holds where `J` follows from `I` through the first `K`
//! atoms of its component's order, `I` being `true` for the source (`J`
//! is then derived from below the component). `--ground` prints each
//! component's order as a comment. A pair is named at most once, when the
//! first of its two nodes is eliminated, as no edge joins them after that;
//! a single body is copied. Every atom the rewrite makes is a definition,
//! fixed in every world by the facts, so the program's models,
//! probabilities and counts are the recursive program's: no rank variables
//! (Janhunen's translation, ECAI 2004), no guessed atoms, no per-context
//! copies (ProbLog 2's proof-based cycle breaking). The labels share their
//! parts: on a complete graph of `n` nodes the elimination takes about
//! `n³/3` label products, while the simple paths they cover are
//! exponentially many (109 601 from one node of K10 to another).
//!
//! The order is greedy on the labels standing ([`elimination_order`]), the
//! atoms read outside the component (by a rule above it, a query or the
//! evidence) last: the last atom to go reads no atom after it, and one
//! queried atom of a grid then reads one label.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::ground::{
    AtomId, AtomKind, GLit, GroundProgram, GroundRule, RulesByHead, deps, finish::simplify,
};
use crate::syntax::{Atom, Name, Term};

/// Names the atoms that hold a label of several bodies, `'$via'(I, J, K)`:
/// `J` follows from `I` through the first `K` atoms eliminated. Cannot
/// clash with a user predicate, whose name never contains `$`.
const LABEL_NAME: &str = "$via";
/// Label products, an edge into a node by an edge out of it, that the
/// rewrite of a program may take, each a conjoined body; the components
/// past it are left recursive. The products of a dense component grow with
/// the cube of its nodes. The bidirectional grid of 64 nodes takes 1 863,
/// sickness22_40's 40 components 2 233 together, and a random graph of 400
/// nodes and 1 200 edges 72 833.
const MAX_PRODUCTS: u64 = 1 << 22;

/// A label: a disjunction of bodies, each a conjunction of literals on atoms
/// below the component. `[[]]` is true.
type Label = Vec<Vec<GLit>>;

/// Whether the component is recursive and linear: every rule of it reads at
/// most one of its atoms, and that one positively.
fn linear(gp: &GroundProgram, by_head: &RulesByHead, scc: &[AtomId]) -> bool {
    deps::is_cyclic(gp, by_head, scc)
        && scc.iter().all(|&h| {
            by_head[h as usize].iter().all(|&ri| {
                let mut reads = gp.rules()[ri]
                    .body
                    .iter()
                    .filter(|l| scc.contains(&l.atom()));
                match (reads.next(), reads.next()) {
                    (None, _) => true,
                    (Some(l), None) => l.is_positive(),
                    _ => false,
                }
            })
        })
}

/// Rewrites every linear recursive component of `gp` by vertex elimination,
/// and returns how many it rewrote.
pub(crate) fn linear_recursion(gp: &mut GroundProgram) -> usize {
    // Not the program's structure, whose exclusive sets are most of its
    // cost and which the program `auto` writes for `program` never reads.
    let deps = deps::Deps::of(gp);
    let by_head = &deps.by_head;
    let linear: Vec<&Vec<AtomId>> = deps
        .sccs
        .iter()
        .filter(|scc| linear(gp, by_head, scc))
        .collect();
    if linear.is_empty() {
        return 0;
    }
    // The atoms read from outside their component.
    let mut component = vec![usize::MAX; gp.num_atoms()];
    for (c, scc) in deps.sccs.iter().enumerate() {
        for &a in scc {
            component[a as usize] = c;
        }
    }
    let mut needed = vec![false; gp.num_atoms()];
    for r in gp.rules() {
        for l in &r.body {
            if component[l.atom() as usize] != component[r.head as usize] {
                needed[l.atom() as usize] = true;
            }
        }
    }
    for a in gp.named_atoms() {
        needed[a as usize] = true;
    }
    let mut dropped = vec![false; gp.rules().len()];
    let mut out = Out {
        gp,
        emitted: Vec::new(),
        name: LABEL_NAME.into(),
    };
    let mut budget = MAX_PRODUCTS;
    let mut rewritten = 0;
    for scc in &linear {
        if eliminate(&mut out, by_head, scc, &needed, &mut dropped, &mut budget) {
            rewritten += 1;
        }
    }
    if rewritten == 0 {
        return 0;
    }
    let Out { gp, emitted, .. } = out;
    gp.replace_rules(&dropped, FxHashMap::default(), emitted);
    simplify::restrict_to_relevant(gp);
    let order = by_rounds(gp);
    gp.renumber(&order);
    rewritten
}

/// The atoms in the order a bottom-up evaluation derives them: the facts,
/// then each derived atom in the round after the last body atom of its
/// first rule to complete, ties by number. The grounder numbers a source
/// program so; `closed`'s order of the components starts from that
/// numbering.
fn by_rounds(gp: &GroundProgram) -> Vec<AtomId> {
    let n = gp.num_atoms();
    let mut readers: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut waiting: Vec<usize> = Vec::with_capacity(gp.rules().len());
    for (ri, r) in gp.rules().iter().enumerate() {
        let mut body: Vec<AtomId> = r.body.iter().map(|l| l.atom()).collect();
        body.sort_unstable();
        body.dedup();
        for &a in &body {
            readers[a as usize].push(ri);
        }
        waiting.push(body.len());
    }
    let mut placed = vec![false; n];
    let mut order: Vec<AtomId> = Vec::with_capacity(n);
    let mut round: Vec<AtomId> = (0..n as AtomId)
        .filter(|&a| gp.kinds()[a as usize] != AtomKind::Derived)
        .collect();
    round.extend(
        gp.rules()
            .iter()
            .enumerate()
            .filter(|(ri, _)| waiting[*ri] == 0)
            .map(|(_, r)| r.head),
    );
    while !round.is_empty() {
        round.sort_unstable();
        round.dedup();
        round.retain(|&a| !placed[a as usize]);
        let mut next = Vec::new();
        for &a in &round {
            placed[a as usize] = true;
            order.push(a);
        }
        for &a in &round {
            for &ri in &readers[a as usize] {
                waiting[ri] -= 1;
                if waiting[ri] == 0 && !placed[gp.rules()[ri].head as usize] {
                    next.push(gp.rules()[ri].head);
                }
            }
        }
        round = next;
    }
    order.extend((0..n as AtomId).filter(|&a| !placed[a as usize]));
    order
}

/// The program being rewritten, the rules the rewrite emits, and the name
/// of the labels' atoms.
struct Out<'a> {
    gp: &'a mut GroundProgram,
    emitted: Vec<GroundRule>,
    name: Name,
}

impl Out<'_> {
    /// The label of `from → to` as one body, taken at the step that
    /// eliminates the order's atom `step` (counting from 0), when it holds
    /// through the first `step` atoms: itself where it has one, else an
    /// atom of its own, `'$via'(from, to, step)`, which the label then
    /// becomes.
    fn body(&mut self, label: &mut Label, [from, to]: [&Term; 2], step: usize) -> Vec<GLit> {
        if label.len() == 1 {
            return label[0].clone();
        }
        let a = self.gp.atoms().len() as AtomId;
        let args = vec![from.clone(), to.clone(), Term::Int(step as i64)];
        self.gp
            .push_atom(Atom::new(self.name.clone(), args), AtomKind::Derived);
        for body in label.drain(..) {
            self.emitted.push(GroundRule::new(a, body));
        }
        label.push(vec![GLit::Pos(a)]);
        vec![GLit::Pos(a)]
    }
}

/// Adds a disjunct to a label, keeping `[[]]` for true.
fn add(label: &mut Label, body: Vec<GLit>) {
    if label.len() == 1 && label[0].is_empty() {
        return;
    }
    if body.is_empty() {
        label.clear();
        label.push(body);
    } else if !label.contains(&body) {
        label.push(body);
    }
}

/// The conjunction of two bodies, `None` where it reads an atom both ways.
fn conjoin(a: &[GLit], b: &[GLit]) -> Option<Vec<GLit>> {
    let mut body: Vec<GLit> = a.iter().chain(b).copied().collect();
    body.sort_unstable();
    body.dedup();
    let contradicts = body.windows(2).any(|w| w[0].atom() == w[1].atom());
    (!contradicts).then_some(body)
}

/// Rewrites one linear recursive component, marking its rules dropped,
/// unless its elimination would take more than `budget` label products,
/// which it then lowers by the products taken. Returns whether it rewrote
/// the component.
fn eliminate(
    out: &mut Out,
    by_head: &RulesByHead,
    scc: &[AtomId],
    needed: &[bool],
    dropped: &mut [bool],
    budget: &mut u64,
) -> bool {
    let n = scc.len();
    let source = n;
    let local: FxHashMap<AtomId, usize> = scc.iter().enumerate().map(|(i, &a)| (a, i)).collect();
    // The labels by tail and head; an edge is present where its label is.
    let mut labels: Vec<FxHashMap<usize, Label>> = vec![FxHashMap::default(); n + 1];
    for (h, &head) in scc.iter().enumerate() {
        for &ri in &by_head[head as usize] {
            let body = &out.gp.rules()[ri].body;
            match body.iter().position(|l| local.contains_key(&l.atom())) {
                Some(at) => {
                    let b = local[&body[at].atom()];
                    if b != h {
                        let rest: Vec<GLit> = body
                            .iter()
                            .enumerate()
                            .filter(|&(i, _)| i != at)
                            .map(|(_, l)| *l)
                            .collect();
                        add(labels[b].entry(h).or_default(), rest);
                    }
                }
                None => add(labels[source].entry(h).or_default(), body.clone()),
            }
        }
    }
    let last: Vec<bool> = scc.iter().map(|&a| needed[a as usize]).collect();
    let Some((order, products)) = elimination_order(&labels, &last, *budget) else {
        return false;
    };
    *budget -= products;
    for &head in scc {
        for &ri in &by_head[head as usize] {
            dropped[ri] = true;
        }
    }
    // The nodes as the terms that name the labels, the source as `true`.
    let atoms = &out.gp.atoms();
    let terms: Vec<Term> = scc
        .iter()
        .map(|&a| atoms[a as usize].as_term())
        .chain([Term::Const("true".into())])
        .collect();
    let eliminated = order
        .iter()
        .map(|&k| atoms[scc[k as usize] as usize].clone())
        .collect();
    out.gp.stats.eliminated.push(eliminated);
    // What each node's rules read as it goes: A(k), and L(j, k) by j.
    let mut reach: Vec<(Label, Vec<(usize, Label)>)> = vec![(Vec::new(), Vec::new()); n];
    let mut gone = vec![false; n + 1];
    for (step, &k) in order.iter().enumerate() {
        let k = k as usize;
        gone[k] = true;
        let mut into: Vec<usize> = (0..=n)
            .filter(|&i| !gone[i] && labels[i].contains_key(&k))
            .collect();
        into.sort_unstable();
        let mut onto: Vec<usize> = labels[k].keys().copied().filter(|&j| !gone[j]).collect();
        onto.sort_unstable();
        let mut from: Vec<(usize, Vec<GLit>)> = Vec::with_capacity(into.len());
        for &i in &into {
            let mut label = labels[i].remove(&k).expect("an edge into the node");
            // Where nothing goes on from k, only k's own rules read the
            // label, one rule per body.
            if !onto.is_empty() {
                from.push((i, out.body(&mut label, [&terms[i], &terms[k]], step)));
            }
            if i == source {
                reach[k].0 = label;
            } else {
                reach[k].1.push((i, label));
            }
        }
        let mut to: Vec<(usize, Vec<GLit>)> = Vec::with_capacity(onto.len());
        for &j in &onto {
            let mut label = labels[k].remove(&j).expect("an edge out of the node");
            to.push((j, out.body(&mut label, [&terms[k], &terms[j]], step)));
        }
        labels[k].clear();
        for (i, a) in &from {
            for (j, b) in &to {
                if i != j
                    && let Some(body) = conjoin(a, b)
                {
                    add(labels[*i].entry(*j).or_default(), body);
                }
            }
        }
    }
    for (k, (a, l)) in reach.into_iter().enumerate() {
        let head = scc[k];
        for body in a {
            out.emitted.push(GroundRule::new(head, body));
        }
        for (j, label) in l {
            for body in label {
                let mut full = vec![GLit::Pos(scc[j])];
                full.extend(body);
                out.emitted.push(GroundRule::new(head, full));
            }
        }
    }
    true
}

/// The order the component's nodes go in, the source last and the nodes
/// marked in `last` after the others: each step the node whose elimination
/// leaves the fewest fill labels, the labels elimination made, standing,
/// ties broken on the node's neighbours and then its number. The new labels
/// are the pairs of an edge in and an edge out that hold no fill label yet;
/// the ones that go are the fill labels at the node. The diagrams of the
/// labels standing at once are what the compile holds, and what `closed`'s
/// right-linear stretches charge.
///
/// The labels' presence is simulated on its own, the bodies left for the
/// rewrite. A node's score changes only when a label at it or between two of
/// its neighbours does, so after each step its neighbours and theirs are
/// scored again; a heap entry that is no longer its node's score is passed
/// over when it is popped.
///
/// Returns the order and the label products the rewrite takes along it, an
/// edge in by an edge out at each step, or `None` once those pass `limit`.
fn elimination_order(
    labels: &[FxHashMap<usize, Label>],
    last: &[bool],
    limit: u64,
) -> Option<(Vec<u32>, u64)> {
    let n = last.len();
    let mut onto: Vec<FxHashSet<usize>> = labels
        .iter()
        .map(|out_of| out_of.keys().copied().collect())
        .collect();
    let mut into: Vec<FxHashSet<usize>> = vec![FxHashSet::default(); n + 1];
    for (i, heads) in onto.iter().enumerate() {
        for &j in heads {
            into[j].insert(i);
        }
    }
    let mut fill: FxHashSet<(usize, usize)> = FxHashSet::default();
    let score = |v: usize,
                 onto: &[FxHashSet<usize>],
                 into: &[FxHashSet<usize>],
                 fill: &FxHashSet<(usize, usize)>| {
        let made = into[v]
            .iter()
            .flat_map(|&i| onto[v].iter().map(move |&j| (i, j)))
            .filter(|&(i, j)| i != j && !fill.contains(&(i, j)))
            .count();
        let gone = into[v].iter().filter(|&&i| fill.contains(&(i, v))).count()
            + onto[v].iter().filter(|&&j| fill.contains(&(v, j))).count();
        let neighbours = into[v].union(&onto[v]).count();
        (last[v], made as i64 - gone as i64, neighbours, v)
    };
    let mut heap: BinaryHeap<Reverse<(bool, i64, usize, usize)>> = (0..n)
        .map(|v| Reverse(score(v, &onto, &into, &fill)))
        .collect();
    let mut gone = vec![false; n];
    let mut order = Vec::with_capacity(n);
    let mut products = 0u64;
    while let Some(Reverse(scored)) = heap.pop() {
        let v = scored.3;
        if gone[v] {
            continue;
        }
        let now = score(v, &onto, &into, &fill);
        if now != scored {
            heap.push(Reverse(now));
            continue;
        }
        gone[v] = true;
        order.push(v as u32);
        let tails: Vec<usize> = into[v].iter().copied().collect();
        let heads: Vec<usize> = onto[v].iter().copied().collect();
        products += (tails.len() * heads.len()) as u64;
        if products > limit {
            return None;
        }
        for &i in &tails {
            onto[i].remove(&v);
            fill.remove(&(i, v));
        }
        for &j in &heads {
            into[j].remove(&v);
            fill.remove(&(v, j));
        }
        onto[v].clear();
        into[v].clear();
        for &i in &tails {
            for &j in &heads {
                if i != j {
                    onto[i].insert(j);
                    into[j].insert(i);
                    fill.insert((i, j));
                }
            }
        }
        let mut stale: FxHashSet<usize> = FxHashSet::default();
        for &u in tails.iter().chain(&heads) {
            stale.insert(u);
            stale.extend(into[u].iter().copied());
            stale.extend(onto[u].iter().copied());
        }
        for u in stale {
            if u < n && !gone[u] {
                heap.push(Reverse(score(u, &onto, &into, &fill)));
            }
        }
    }
    Some((order, products))
}

#[cfg(test)]
#[path = "tests/eliminate.rs"]
mod tests;
