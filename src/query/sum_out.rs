//! Summing out the evidence walk's finished variables, where only `P(e)`
//! is wanted.
//!
//! Where no query reads the evidence formula (`--no-queries`), the walk's
//! result is only counted, and a variable can be summed out of a join's
//! result once no later join can read it: no slot but the result holds it.
//! Slots hold the variables of the observations conjoined into them, and a
//! join's operands hold their shared variables once more than its result
//! does; so a variable of the result is finished where its holdings are
//! one.
//!
//! A join sums out every finished variable as it builds the result
//! (`Engine::and_marginalizing_where`, which folds each cell of a subtree
//! of finished variables into a weighted value before its pairs are
//! kept). The weights are scaled floats (`Arithmetic::ScaledFloat`): a
//! subtree whose parent the join also sums out keeps its values in columns
//! of 8 bytes a value that the parent reads and drops, and only the
//! topmost finished subtrees keep their values. Such a join runs on a copy
//! of the home weighted by the facts' weights: an operand still on the
//! unweighted home is moved to the same projection of the copy
//! (`Engine::transport`), and the result stays there. A subtree summed whole is a region of its projection; a later
//! join conjoins it weighted where it is, and the walk's last result is
//! counted by its weighted value.
//! The UAI 2022 PR protein networks 1bxv and 1jer held 2.1 and 4.3 GB at
//! their peak instead of 10.1 and 15.1 GB in signed logs and maximal
//! subtrees.

use std::sync::Arc;

use num_rational::BigRational;
use tididi::diagram::{Arithmetic, FreeWeight, LiteralWeights, RationalWeights, Weights};
use tididi::restructure::TransportError;
use tididi::vtree::{Home, VarId};
use tididi::{Tdd, Vtree};

use super::{Formula, Scopes};
use crate::eval::Probabilities;
use crate::tp::backend::Part;
use crate::tp::{CompileError, TddBackend, VtreeScope};

/// A join refused: the error, and both operands.
type Refused = Box<(CompileError, Part, Part)>;

/// The finished variables of the walk's joins, and the facts' weights to
/// sum them out under (see the module documentation).
pub(super) struct SumOut {
    /// Per slot, the program variables of the observations conjoined into
    /// it, ascending, and how many more of them collapses dropped
    /// ([`SumOut::collapse`]).
    support: Vec<Vec<VarId>>,
    dropped_from: Vec<usize>,
    /// By program variable: the slots holding it.
    held: Vec<i64>,
    /// The home weighted by the facts' weights, where every join with a
    /// summed-out or weighted operand runs.
    home: Home,
    /// The join begun: its result's variables, the variables its
    /// operands share, whose holdings it dropped, and the variables
    /// collapses dropped from its operands and its result.
    merged: Vec<VarId>,
    shared: Vec<VarId>,
    merged_dropped: usize,
    /// By program variable: summed out and dropped from its result's scope
    /// ([`SumOut::collapse`]), so that no later scope may hold it.
    dropped: Vec<bool>,
    any_dropped: bool,
    /// By program variable: the live slots whose scope holds it, a join
    /// begun's operands left out; and the live slots on the global scope,
    /// which holds every variable. A slot's scope can hold variables its
    /// observations do not read (an operand given back goes back on the
    /// join's scope), and a collapse drops only a variable no scope holds.
    scoped: Vec<i32>,
    global_scopes: i32,
    /// The joins that summed out as they were built, the other joins with
    /// an operand that carries weights, and the variables collapses
    /// dropped.
    pub(super) summing: usize,
    pub(super) weighted: usize,
    pub(super) collapsed: usize,
}

impl SumOut {
    /// On the global vtree `tree`, with the facts' weights `w`.
    pub(super) fn new(tree: &tididi::Vtree, w: &Probabilities) -> Self {
        let rational = |x: f64| BigRational::from_float(x).expect("a weight is finite");
        let weights: Vec<_> = (1..w.pos.len())
            .map(|v| LiteralWeights {
                negative: rational(w.neg[v]),
                positive: rational(w.pos[v]),
            })
            .collect();
        // Every variable a summed-out diagram can lack weighs one: a fact's
        // two weights total one, and the formula holds the link of every
        // indicator in its cone.
        let weights = Weights::new(
            RationalWeights::from_literals(&weights),
            Arithmetic::ScaledFloat,
        )
        .with_free(FreeWeight::One);
        let home = Home::weighted(Vtree::clone(tree), weights)
            .expect("every program variable has a weight");
        SumOut {
            support: Vec::new(),
            dropped_from: Vec::new(),
            held: vec![0; tree.num_vars() as usize + 1],
            home,
            merged: Vec::new(),
            shared: Vec::new(),
            merged_dropped: 0,
            dropped: vec![false; tree.num_vars() as usize + 1],
            any_dropped: false,
            scoped: vec![0; tree.num_vars() as usize + 1],
            global_scopes: 0,
            summing: 0,
            weighted: 0,
            collapsed: 0,
        }
    }

    fn hold(&mut self, v: VarId, delta: i64) {
        self.held[v.0 as usize] += delta;
    }

    /// Whether no slot but the join begun's result holds `v`. A slot's
    /// scope can hold variables its diagram lacks, which do not count: the
    /// diagram is on the projection of the variables it uses, and its
    /// observations read them all.
    fn summable(&self, v: VarId) -> bool {
        self.held[v.0 as usize] == i64::from(self.merged.binary_search(&v).is_ok())
    }

    /// Slot `id` holds an observation on `scope`.
    pub(super) fn observe(&mut self, id: usize, scope: &VtreeScope) {
        if self.support.len() <= id {
            self.support.resize_with(id + 1, Vec::new);
        }
        let vars: Vec<VarId> = match scope.vars() {
            Some(v) => v.to_vec(),
            None => {
                let mut all: Vec<VarId> = scope.vtree().leaf_bottomup().map(|(_, v)| v).collect();
                all.sort_unstable();
                all
            }
        };
        for &v in &vars {
            self.hold(v, 1);
        }
        self.support[id] = vars;
        self.enter(scope);
    }

    /// A slot on `scope` joins the live slots ([`SumOut::collapse`]): an
    /// observation, a join's result, or an operand given back.
    pub(super) fn enter(&mut self, scope: &VtreeScope) {
        self.count_scope(scope, 1);
    }

    fn count_scope(&mut self, scope: &VtreeScope, delta: i32) {
        match scope.vars() {
            Some(vars) => {
                for v in vars {
                    self.scoped[v.0 as usize] += delta;
                }
            }
            None => self.global_scopes += delta,
        }
    }

    /// Before the join of slots `a` and `b`, on `scope_a` and `scope_b`:
    /// their variables merged, the holdings of those they share dropped to
    /// the result's one, and their scopes out of the counted ones.
    /// [`SumOut::undo`] puts the holdings back where the join does not
    /// happen, and the walk enters the scopes the operands are given back
    /// on.
    pub(super) fn begin(&mut self, a: usize, b: usize, scope_a: &VtreeScope, scope_b: &VtreeScope) {
        self.count_scope(scope_a, -1);
        self.count_scope(scope_b, -1);
        let need = a.max(b) + 1;
        if self.support.len() < need {
            self.support.resize_with(need, Vec::new);
        }
        let (x, y) = (&self.support[a], &self.support[b]);
        let (mut merged, mut shared) = (Vec::with_capacity(x.len() + y.len()), Vec::new());
        let (mut i, mut j) = (0, 0);
        while i < x.len() || j < y.len() {
            if j == y.len() || (i < x.len() && x[i] < y[j]) {
                merged.push(x[i]);
                i += 1;
            } else if i == x.len() || y[j] < x[i] {
                merged.push(y[j]);
                j += 1;
            } else {
                merged.push(x[i]);
                shared.push(x[i]);
                i += 1;
                j += 1;
            }
        }
        for &v in &shared {
            self.hold(v, -1);
        }
        self.merged = merged;
        self.shared = shared;
        self.merged_dropped = self.dropped_from(a) + self.dropped_from(b);
    }

    /// The program variables of slot `id`'s observations, ascending.
    pub(super) fn support(&self, id: usize) -> &[VarId] {
        self.support.get(id).map_or(&[], Vec::as_slice)
    }

    /// The variables of slot `id`'s observations that collapses dropped
    /// from its scope.
    pub(super) fn dropped_from(&self, id: usize) -> usize {
        self.dropped_from.get(id).copied().unwrap_or(0)
    }

    pub(super) fn undo(&mut self) {
        for v in std::mem::take(&mut self.shared) {
            self.hold(v, 1);
        }
        self.merged.clear();
    }

    /// The join begun is done, into slot `out` on `scope`.
    pub(super) fn commit(&mut self, a: usize, b: usize, out: usize, scope: &VtreeScope) {
        self.enter(scope);
        if self.support.len() <= out {
            self.support.resize_with(out + 1, Vec::new);
        }
        self.support[a] = Vec::new();
        self.support[b] = Vec::new();
        self.support[out] = std::mem::take(&mut self.merged);
        self.shared.clear();
        let need = a.max(b).max(out) + 1;
        if self.dropped_from.len() < need {
            self.dropped_from.resize(need, 0);
        }
        self.dropped_from[a] = 0;
        self.dropped_from[b] = 0;
        self.dropped_from[out] = self.merged_dropped;
    }

    /// The scope of the join begun's result `f`, `scope` narrowed to the
    /// variables a later join can still read.
    /// The variables of a region of `f`, and those of `scope` under a
    /// topmost summed-out level that are no leaf of `f`, leave the scope,
    /// the result's variables and the holdings: the level's values sum over
    /// them, and no later join reads them.
    pub(super) fn collapse(
        &mut self,
        scopes: &Scopes,
        f: &Tdd,
        scope: VtreeScope,
    ) -> Result<VtreeScope, CompileError> {
        let Some(vars) = scope.vars() else {
            return Ok(scope);
        };
        let own = Arc::clone(f.vtree());
        if own.num_nodes() == 0 {
            return Ok(scope);
        }
        let tree = scope.vtree();
        // Variables to drop: under a topmost marginal level, every
        // variable of the scope under its home node that is no leaf of the
        // formula, where no other live slot's scope holds one of them. A
        // scope can hold variables its slot does not read, and a later join
        // on the union with it would bring a dropped variable back, its
        // weights counted again.
        if self.global_scopes > 0 {
            return Ok(scope);
        }
        // The conjunction left each subtree it summed whole as a region,
        // whose variables are no longer the result's: they leave the scope
        // with nothing to project.
        let mut gone: Vec<VarId> = vars
            .iter()
            .copied()
            .filter(|&v| self.scoped[v.0 as usize] == 0 && own.region_of(v).is_some())
            .collect();
        let mut leaves = Vec::new();
        let mut stack = vec![own.root()];
        while let Some(t) = stack.pop() {
            if own.node(t).is_leaf() {
                continue;
            }
            let (l, r) = own.children(t);
            if !f.level(t)?.is_marginal() {
                stack.push(l);
                stack.push(r);
                continue;
            }
            let at = tree
                .node_at_home(own.home_node(t))
                .expect("a formula's scope holds its variables");
            let mut under = vec![at];
            leaves.clear();
            while let Some(u) = under.pop() {
                if tree.node(u).is_leaf() {
                    leaves.push(tree.leaf_var(u));
                } else {
                    let (a, b) = tree.children(u);
                    under.push(a);
                    under.push(b);
                }
            }
            leaves.retain(|&v| own.leaf_of(v).is_none());
            if leaves.iter().all(|v| self.scoped[v.0 as usize] == 0) {
                gone.extend_from_slice(&leaves);
            }
        }
        if gone.is_empty() {
            return Ok(scope);
        }
        gone.sort_unstable();
        let kept: Vec<VarId> = vars
            .iter()
            .copied()
            .filter(|v| gone.binary_search(v).is_err())
            .collect();
        // `Scopes::over` gives the whole program for no variable.
        let reduced = match kept.is_empty() {
            true => {
                let home = tree.home().expect("a scope is a projection of the home");
                VtreeScope::new(Vtree::empty_projection(&home), &[])
            }
            false => scopes.over(&kept)?,
        };
        debug_assert!(
            gone.iter().all(|&v| own.leaf_of(v).is_none()),
            "a dropped variable is no leaf of the formula"
        );
        for &v in &gone {
            self.hold(v, -1);
            self.dropped[v.0 as usize] = true;
            self.collapsed += 1;
            self.merged_dropped += 1;
        }
        self.any_dropped = true;
        self.merged.retain(|v| !self.dropped[v.0 as usize]);
        Ok(reduced)
    }

    /// Panics where a scope over `vars` (`None` for the whole program) holds
    /// a variable a collapse dropped: its weights are in a summed-out level's
    /// values already, and a placement there would count them again. The
    /// walk's scopes are unions of its slots' scopes, which never hold one.
    pub(super) fn check_scope(&self, vars: Option<&[VarId]>) {
        if !self.any_dropped {
            return;
        }
        let back = match vars {
            Some(vars) => vars.iter().find(|v| self.dropped[v.0 as usize]).copied(),
            None => self
                .dropped
                .iter()
                .position(|&d| d)
                .map(|v| VarId(v as u32)),
        };
        assert!(
            back.is_none(),
            "variable {back:?}, summed out, is back in a join's scope"
        );
    }

    /// What the join begun sums out, its operands holding `pairs` pairs:
    /// `None` where it sums no variable, as where they hold no pairs, and
    /// whether it sums every variable, which makes the result a weight.
    pub(super) fn sums(&self, pairs: usize) -> Option<bool> {
        if pairs == 0 {
            return None;
        }
        let summed = self.merged.iter().filter(|&&v| self.summable(v)).count();
        (summed > 0).then_some(summed == self.merged.len())
    }

    /// Whether the join of slots `a` and `b`, not yet begun, would sum out
    /// its whole scope ([`Self::sums`] after [`Self::begin`]): no other slot
    /// holds any of their variables.
    pub(super) fn would_sum_whole(&self, a: usize, b: usize) -> bool {
        let (x, y) = (self.support(a), self.support(b));
        let in_both = |v: &VarId, other: &[VarId]| i64::from(other.binary_search(v).is_ok());
        (!x.is_empty() || !y.is_empty())
            && x.iter()
                .all(|v| self.held[v.0 as usize] == 1 + in_both(v, y))
            && y.iter()
                .all(|v| self.held[v.0 as usize] == 1 + in_both(v, x))
    }

    /// A leaf of one operand inside a region of the other, which the
    /// conjunction refuses.
    pub(super) fn leaf_in_region(a: &Tdd, b: &Tdd) -> Option<VarId> {
        let in_region = |f: &Tdd, g: &Tdd| {
            g.vtree()
                .leaf_bottomup()
                .map(|(_, v)| v)
                .find(|&v| f.vtree().region_of(v).is_some())
        };
        in_region(a, b).or_else(|| in_region(b, a))
    }

    /// `f` on the weighted home: moved there, on the same projection, from
    /// the unweighted one (`Engine::transport`, which for one shape costs
    /// its vtree's nodes, not its pairs).
    fn weighed(&self, backend: &TddBackend, f: Tdd) -> Result<Tdd, Box<(CompileError, Tdd)>> {
        if f.weights().is_some() {
            return Ok(f);
        }
        match backend.engine.transport(f, &self.home, |v| v, 0) {
            Ok((g, _)) => Ok(g),
            Err(refused) => match refused.error {
                TransportError::Operation(e) => Err(Box::new((e.into(), refused.tdd.into_owned()))),
                other => unreachable!("the weighted home is a copy of the home: {other}"),
            },
        }
    }

    /// Both operands on the weighted home ([`SumOut::weighed`]); refused,
    /// each comes back on its own scope.
    fn weighed_both(
        &self,
        backend: &TddBackend,
        (a, scope_a): Formula,
        (b, scope_b): Formula,
    ) -> Result<(Formula, Formula), Refused> {
        let a = match self.weighed(backend, a) {
            Ok(a) => a,
            Err(r) => {
                let (e, a) = *r;
                return Err(Box::new((e, (a, scope_a).into(), (b, scope_b).into())));
            }
        };
        let b = match self.weighed(backend, b) {
            Ok(b) => b,
            Err(r) => {
                let (e, b) = *r;
                return Err(Box::new((e, (a, scope_a).into(), (b, scope_b).into())));
            }
        };
        Ok(((a, scope_a), (b, scope_b)))
    }

    /// The walk's join where an operand carries weights, both on the
    /// weighted home ([`SumOut::weighed`]), each on its own projection.
    /// Refused, each comes back on its own scope: given back on the join's, it would keep every
    /// variable of the join from being [`summable`](Self::summable) while
    /// it waits.
    pub(super) fn and_restoring(
        &mut self,
        backend: &TddBackend,
        fa: Formula,
        fb: Formula,
    ) -> Result<Tdd, Refused> {
        self.weighted += 1;
        let ((a, scope_a), (b, scope_b)) = self.weighed_both(backend, fa, fb)?;
        backend.engine.and_restoring(a, b).map_err(|refused| {
            let (f, g) = (refused.f.into_owned(), refused.g.into_owned());
            Box::new((
                refused.error.into(),
                (f, scope_a).into(),
                (g, scope_b).into(),
            ))
        })
    }

    /// The conjunction with the [`summable`](Self::summable) variables
    /// summed out as it is built (`Engine::and_marginalizing_where`), under
    /// the facts' weights; each operand read on its own projection;
    /// refused, each comes back on its own scope, as from
    /// [`and_restoring`](Self::and_restoring); made, the operands come back
    /// beside the result.
    pub(super) fn and_marginalizing(
        &mut self,
        backend: &TddBackend,
        fa: Formula,
        fb: Formula,
    ) -> Result<(Tdd, Part, Part), Refused> {
        let ((a, scope_a), (b, scope_b)) = self.weighed_both(backend, fa, fb)?;
        self.summing += 1;
        // Borrowed operands are read in place and left as they were, so a
        // refusal hands them back without a copy.
        let this = &*self;
        let made = backend
            .engine
            .and_marginalizing_where(&a, &b, |v| this.summable(v));
        let (a, b): (Part, Part) = ((a, scope_a).into(), (b, scope_b).into());
        match made {
            Ok(f) => Ok((f, a, b)),
            Err(e) => Err(Box::new((e.into(), a, b))),
        }
    }
}
