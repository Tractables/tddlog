//! The possible tuples of a predicate and their lazy indexes.

use std::hash::BuildHasher;

use rustc_hash::FxHashMap;

use super::compile::{IExpr, eval_num};
use super::terms::Val;
use super::{Grounder, PredId};
use crate::by_hash::ByHash;
use crate::ground::AtomId;
use crate::ground::interned::Interned;

/// Possible tuples of one predicate, each once, in the order derived, with
/// a per-argument index built lazily.
pub(super) struct Relation {
    /// The tuples' values, `arity` to a tuple, in the order derived: one
    /// block for all, rather than one a tuple, which a table of millions
    /// allocated and freed one by one.
    vals: Vec<Val>,
    pub(super) arity: usize,
    /// The atom of each tuple; [`AtomId::MAX`] for a control predicate's,
    /// which has none ([`Grounder::atom_id`]).
    pub(super) ids: Vec<AtomId>,
    /// The tuples by the hash of their values ([`Relation::hash`]), but
    /// for a relation of arity zero, whose one tuple is `ids[0]` once
    /// derived ([`Relation::get`]): every switch of a ground program is
    /// one, and needs no table allocated. A table of tuples by their values
    /// held a copy of each: a gigabyte for TPC-H's six million line items.
    by_hash: ByHash,
    /// Atoms named by a negative literal inside their own recursive
    /// component before it is known whether they are possible, and their
    /// atoms. Derived, a tuple keeps its placeholder's atom; otherwise it
    /// ends up a derived atom without rules, which the simplifier treats as
    /// false.
    pub(super) placeholders: Interned<Val>,
    pub(super) placeholder_ids: Vec<AtomId>,
    /// `index[pos][val]` = tuple indices with that value at `pos`, for each
    /// position a join has bound, built when it is first bound: a join
    /// binds few of a wide table's positions (TPC-H's line items have 13).
    pub(super) index: Vec<FxHashMap<Val, Vec<usize>>>,
    /// Number of tuples already indexed, by position.
    indexed: Vec<usize>,
    /// For each expression over a tuple's arguments that a join has looked
    /// tuples up by ([`IsKey`](super::compile::IsKey)), the tuple indices by the value it evaluates
    /// to, and the number of tuples indexed: built when a join first looks
    /// up by it, as `index` is ([`keyed`]).
    /// `None` in place of the lists where the expression is undefined
    /// over some tuple: the test raises ProbLog's error for that tuple, if
    /// the walk reaches it, and a key would pass the tuple over.
    pub(super) keyed: Vec<(IExpr, Option<Postings>, usize)>,
}

/// Tuple indices by a value.
type Postings = FxHashMap<Val, Vec<usize>>;

impl Relation {
    pub(super) fn new(arity: usize) -> Relation {
        Relation {
            vals: Vec::new(),
            arity,
            ids: Vec::new(),
            by_hash: ByHash::default(),
            placeholders: Interned::default(),
            placeholder_ids: Vec::new(),
            index: Vec::new(),
            indexed: Vec::new(),
            keyed: Vec::new(),
        }
    }

    /// The hash under which a tuple of `args` is kept.
    pub(super) fn hash(args: &[Val]) -> u64 {
        rustc_hash::FxBuildHasher.hash_one(args)
    }

    /// The number of tuples.
    pub(super) fn len(&self) -> usize {
        self.ids.len()
    }

    /// Tuple `t`.
    pub(super) fn tuple(&self, t: usize) -> &[Val] {
        &self.vals[t * self.arity..(t + 1) * self.arity]
    }

    /// The atom of a derived tuple.
    pub(super) fn get(&self, args: &[Val]) -> Option<AtomId> {
        self.find(Self::hash(args), args)
    }

    /// The place of a derived tuple in the order derived.
    pub(super) fn place(&self, args: &[Val]) -> Option<usize> {
        if args.is_empty() {
            return (!self.ids.is_empty()).then_some(0);
        }
        let t = self
            .by_hash
            .find(Self::hash(args), |t| self.tuple(t as usize) == args)?;
        Some(t as usize)
    }

    /// The atom of a derived tuple whose hash is `h`.
    pub(super) fn find(&self, h: u64, args: &[Val]) -> Option<AtomId> {
        if args.is_empty() {
            return self.ids.first().copied();
        }
        let t = self.by_hash.find(h, |t| self.tuple(t as usize) == args)?;
        Some(self.ids[t as usize])
    }

    /// Room for `n` more tuples.
    pub(super) fn reserve(&mut self, n: usize) -> bool {
        self.vals.try_reserve(n * self.arity).is_ok()
            && self.ids.try_reserve(n).is_ok()
            && (self.arity == 0 || self.by_hash.try_reserve(n))
    }

    /// Adds the tuple `args`, whose hash is `h`, as atom `id`.
    pub(super) fn push(&mut self, h: u64, args: &[Val], id: AtomId) {
        debug_assert_eq!(args.len(), self.arity, "a tuple of the relation's arity");
        if self.arity > 0 {
            let t = self.by_hash.push(h);
            debug_assert_eq!(t as usize, self.len(), "a tuple numbered in order");
        }
        self.vals.extend_from_slice(args);
        self.ids.push(id);
    }

    /// Indexes the tuples not yet indexed at position `pos`.
    pub(super) fn ensure_index(&mut self, pos: usize) {
        if self.index.is_empty() {
            self.index = vec![FxHashMap::default(); self.arity];
            self.indexed = vec![0; self.arity];
        }
        for t in self.indexed[pos]..self.len() {
            self.index[pos]
                .entry(self.vals[t * self.arity + pos])
                .or_default()
                .push(t);
        }
        self.indexed[pos] = self.len();
    }

    /// The tuples among `s..e` that may have value `v` at each position
    /// `pos` of `bound`, and whose expression `keyed[k]` evaluates to `x`
    /// where `key` is `(k, x)`, in tuple order: those of the shortest
    /// posting list, or all of `s..e` where nothing is bound. The caller
    /// checks the other positions, and the test the key stands for. A
    /// posting list is in tuple order, so the range is a slice of it.
    pub(super) fn candidates(
        &mut self,
        bound: &[(usize, Val)],
        key: Option<(usize, Val)>,
        (s, e): (usize, usize),
    ) -> Vec<usize> {
        if bound.is_empty() && key.is_none() {
            return (s..e).collect();
        }
        for &(pos, _) in bound {
            self.ensure_index(pos);
        }
        fn slice(list: Option<&Vec<usize>>, (s, e): (usize, usize)) -> &[usize] {
            let list = list.map_or(&[][..], |l| &l[..]);
            &list[list.partition_point(|&t| t < s)..list.partition_point(|&t| t < e)]
        }
        let (index, keyed) = (&self.index, &self.keyed);
        bound
            .iter()
            .map(|(pos, v)| slice(index[*pos].get(v), (s, e)))
            .chain(key.and_then(|(k, x)| Some(slice(keyed[k].1.as_ref()?.get(&x), (s, e)))))
            .min_by_key(|l| l.len())
            .map_or_else(|| (s..e).collect(), <[usize]>::to_vec)
    }
}

/// The place of `expr` in `p`'s [`Relation::keyed`], every tuple indexed
/// there by the value `expr` evaluates to over its arguments, as `V is E`
/// evaluates it, unless it is undefined over some tuple: the test that
/// raises the error for that tuple then reads every tuple.
pub(super) fn keyed(g: &mut Grounder, p: PredId, expr: &IExpr) -> usize {
    let rel = &mut g.rels[p as usize];
    let k = match rel.keyed.iter().position(|(e, ..)| e == expr) {
        Some(k) => k,
        None => {
            rel.keyed
                .push((expr.clone(), Some(FxHashMap::default()), 0));
            rel.keyed.len() - 1
        }
    };
    let rel = &g.rels[p as usize];
    if rel.keyed[k].2 == rel.len() {
        return k;
    }
    let mut args = vec![None; rel.arity];
    // Every argument is bound: an expression without a value is undefined.
    let values: Option<Vec<(Val, usize)>> = (rel.keyed[k].2..rel.len())
        .map(|t| {
            for (a, v) in args.iter_mut().zip(rel.tuple(t)) {
                *a = Some(*v);
            }
            let n = eval_num(&g.terms, expr, &args).ok()?;
            Some((n.rounded().val(), t))
        })
        .collect();
    let n = rel.len();
    let (_, lists, indexed) = &mut g.rels[p as usize].keyed[k];
    match (lists.as_mut(), values) {
        (Some(by_value), Some(values)) => {
            for (x, t) in values {
                by_value.entry(x).or_default().push(t);
            }
        }
        _ => *lists = None,
    }
    *indexed = n;
    k
}
