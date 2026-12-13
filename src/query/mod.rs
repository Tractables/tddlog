//! Evidence and query evaluation, checkpointed between diagram operations.
//!
//! Weighted model counting is unaffected by projection: a ProbLog fact has
//! `w(x) + w(¬x) = 1`, so a variable a formula does not mention marginalises
//! to one and the count over a cone equals the count over the whole fact set.
//! A formula is therefore evaluated on its own scope, and only a conjunction
//! of two formulas needs them brought together on the scope holding both.

mod sum_out;
mod walk;

use rustc_hash::{FxHashMap, FxHashSet};
use std::borrow::Cow;
use std::cell::RefCell;
use std::time::Instant;

use std::sync::Arc;

use tididi::limits::SparseRoute;
use tididi::vtree::{VarId, VtreeIdx};
use tididi::{Tdd, Vtree};

use crate::eval::{Count, Counted, Counts, Probabilities, Value};
use crate::ground::{AtomId, GroundProgram};
use crate::tp::{
    CompileError, Compiled, Formula, NegationSource, Negations, ScopeTable, TddBackend, Template,
    VtreeScope,
};
use walk::EvidenceWalk;

/// Result of a query.
#[derive(Clone, Debug, PartialEq)]
pub struct QueryResult {
    pub atom: crate::syntax::Atom,
    /// `false` for a `query(\+a)`.
    pub positive: bool,
    pub probability: f64,
    /// The probability as a count, which a float under the least normal
    /// one does not hold: what a window passes on (`solve::windows`).
    pub(crate) count: Count,
}

/// The query as ProbLog prints it: the atom, `\+` before a negative one.
impl std::fmt::Display for QueryResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if !self.positive {
            f.write_str("\\+")?;
        }
        write!(f, "{}", self.atom)
    }
}

/// For the tests: asserts that `results` answer the queries `expected`
/// names, in its order, each within `tolerance`; `what` says which run
/// failed.
#[cfg(test)]
pub(crate) fn assert_answers(
    what: &str,
    results: &[QueryResult],
    expected: &[(&str, f64)],
    tolerance: f64,
) {
    assert_eq!(results.len(), expected.len(), "{what}: number of answers");
    for (r, (atom, p)) in results.iter().zip(expected) {
        let got = r.to_string();
        assert_eq!(got, *atom, "{what}: query order");
        assert!(
            (r.probability - p).abs() < tolerance,
            "{what}: {got} = {} against {p}",
            r.probability
        );
    }
}

/// The sizes, in pairs, of what the query phase built.
#[derive(Clone, Copy, Debug, Default)]
pub struct QuerySizes {
    /// The conjunction of the evidence: with indicators, of their links.
    pub evidence: usize,
    /// The largest formula built or read: the evidence walk's intermediate
    /// conjunctions, the evidence formula, and, where there is no evidence,
    /// each query's formula counted alone. A query counted against the
    /// evidence builds no conjunction, and its formula is not recorded.
    pub largest: usize,
    /// The query phase's negations, of the evidence and of the queries.
    pub negations: Negations,
    /// The work units the query phase charged to the backend's work clock;
    /// zero where it ran short of its last call, which may stop it and
    /// resume it in a later attempt (`auto`).
    pub work_units: u64,
    /// Seconds of the evidence walk, the conjunction of the observations
    /// or links into the evidence formula.
    pub walk_seconds: f64,
    /// The queries counted from their formulas, not as literals of the
    /// evidence, and their seconds: each counted against the evidence
    /// formula without building their conjunction, or alone where there is
    /// no evidence.
    pub products: usize,
    pub product_seconds: f64,
    /// Seconds of counting the evidence formula up and down, once: its
    /// mass, its literals' counts and the products all read that count.
    pub count_seconds: f64,
    /// Counts taken again in `eval::Count`s because the count in floats was
    /// not exact (`eval::Range`): the evidence formula's, which every query
    /// after reads, or a formula's mass.
    pub recounts: usize,
    /// The evidence formula's pairs held as the description of a complete
    /// product (`TddLevel::implicit`) rather than written.
    pub evidence_implicit: usize,
    /// The pairs of the evidence formula's levels its count read as grids
    /// (`eval::grid`) rather than pair by pair.
    pub grid_pairs: usize,
    /// The pairs the evidence formula's count took by each route, up and
    /// down, a count in floats and its recount in `eval::Count`s together.
    pub routes: crate::eval::Routes,
    /// The cuts of `program`'s order or of `decision`'s tree whose names
    /// the query phase kept, and those whose names it expanded
    /// (`tp::settle`).
    pub names_kept: usize,
    pub names_expanded: usize,
    /// The work units settling the names took, in the query phase's.
    pub names_work: u64,
    /// The evidence walk's joins that summed out finished variables as they
    /// were built, and its other joins with an operand that carried the
    /// facts' weights, where no query reads the evidence formula
    /// (`query::sum_out`).
    pub summing_joins: usize,
    pub weighted_joins: usize,
    /// The summed-out variables the walk dropped from its results' scopes
    /// (`SumOut::collapse`).
    pub collapsed_variables: usize,
}

impl QuerySizes {
    fn record(&mut self, pairs: usize) {
        self.largest = self.largest.max(pairs);
    }
}

/// Compute `P(q | evidence)` for every query, and the sizes of what that
/// built, in one run: the tests' query phase of a program compiled on a
/// vtree of their own (`tp::compile`). The answers are `None` when the
/// evidence has probability zero.
#[cfg(test)]
pub(crate) fn query_probabilities(
    gp: &GroundProgram,
    backend: &TddBackend,
    compiled: &mut Compiled,
) -> Result<(Option<Vec<QueryResult>>, QuerySizes), CompileError> {
    QueryEvaluation::new(gp, backend, compiled).run(gp, backend, compiled)
}

/// State belongs to one immutable ground program, compilation and vtree.
/// The engine may change between calls, but these three inputs must not,
/// other than by the formulas the phase takes ([`Self::take_last_reads`])
/// or drops once read for the last time (`EvidenceWalk::run`).
pub(crate) struct QueryEvaluation {
    weights: Probabilities,
    scopes: RefCell<ScopeTable>,
    indicator_of: FxHashMap<AtomId, AtomId>,
    impossible: bool,
    walk: EvidenceWalk,
    evidence: Option<Formula>,
    mass: Option<Count>,
    /// The evidence formula counted, where a query reads it.
    counted: Option<CountedEvidence>,
    out: Vec<QueryResult>,
    /// The queries to answer.
    queries: usize,
    pending_query: Option<PendingQuery>,
    sizes: QuerySizes,
    /// Whether a run failed since the walk took formulas from the compile,
    /// which may have consumed one: the phase cannot go on then.
    spent: bool,
    /// The work clock where the evidence walk finished, in the call it did.
    walked_at: Option<u64>,
}

impl QueryEvaluation {
    pub(crate) fn new(gp: &GroundProgram, backend: &TddBackend, compiled: &Compiled) -> Self {
        let mut scopes = ScopeTable::default();
        for scope in &compiled.scopes {
            if let Some(vars) = scope.vars()
                && scopes.get(vars).is_none()
            {
                scopes.insert(scope);
            }
        }
        // The links of names expanded are not observed (`tp::settle`).
        let dropped = &compiled.for_queries.dropped;
        let observed = gp
            .evidence
            .iter()
            .filter_map(|(_, a, value)| a.map(|a| (a, *value)))
            .filter(|(a, _)| !dropped.contains(a))
            .collect();
        // The copies of names expanded, which no formula reads, are summed
        // to one as a fact is.
        let mut weights =
            Probabilities::from_program(gp, &compiled.var_of, backend.vtree().num_vars());
        for v in &compiled.for_queries.released {
            let i = v.0 as usize;
            (weights.pos[i], weights.neg[i], weights.one[i]) = (0.5, 0.5, 1.0);
        }
        // Where no query reads the evidence formula, only its count is
        // wanted, and the walk sums out what no later join reads.
        let mut walk = EvidenceWalk::new(observed, &backend.vtree());
        if gp.queries.iter().all(|(_, id, _)| id.is_none()) {
            walk.sum_out(&backend.vtree(), &weights);
        }
        // The formulas read after the walk: those the ties stand on, and the
        // queries', as themselves or through a template.
        let for_queries = &compiled.for_queries;
        let mut read_after: FxHashSet<AtomId> =
            for_queries.ties.values().map(|t| t.reference).collect();
        for &(_, q, _) in &gp.queries {
            if let Some(q) = q {
                read_after.insert(q);
                read_after.extend(for_queries.templates.get(&q).map(|t| t.atom));
            }
        }
        walk.mark_last_reads(compiled, |a| read_after.contains(&a));
        let settled = &compiled.for_queries.settled;
        Self {
            weights,
            scopes: RefCell::new(scopes),
            indicator_of: gp.encoding.first_copies(),
            impossible: gp
                .evidence
                .iter()
                .any(|(_, a, value)| a.is_none() && *value),
            walk,
            evidence: None,
            mass: None,
            counted: None,
            out: Vec::new(),
            queries: gp.queries.len(),
            pending_query: None,
            spent: false,
            walked_at: None,
            sizes: QuerySizes {
                recounts: compiled.for_queries.recounts,
                negations: settled.negations,
                names_kept: settled.kept,
                names_expanded: settled.expanded,
                names_work: settled.work,
                ..QuerySizes::default()
            },
        }
    }

    /// The phase, not yet run, with an evidence walk that puts nothing off
    /// (`walk`'s module doc).
    pub(crate) fn putting_nothing_off(mut self) -> Self {
        self.walk.put_nothing_off();
        self
    }

    /// Whether the phase may start over with a walk that puts nothing off
    /// ([`crate::evaluation::Evaluation::run`]): its walk sums out,
    /// has put items off, and holds no formula taken from the compile.
    pub(crate) fn walks_again(&self) -> bool {
        self.walk.walks_again()
    }

    /// The steps of the phase's part under way finished, and all of them:
    /// the evidence walk's joins, then, once it has finished
    /// ([`Self::walked_at`]), the queries answered.
    pub(crate) fn progress(&self) -> (usize, usize) {
        if self.walk.done {
            (self.out.len(), self.queries)
        } else {
            self.walk.progress()
        }
    }

    /// The steps of the whole phase finished, and all of them: the
    /// evidence walk's joins and the queries answered.
    pub(crate) fn steps(&self) -> (usize, usize) {
        let (joined, joins) = self.walk.progress();
        (joined + self.out.len(), joins + self.queries)
    }

    /// The work clock where the evidence walk finished, in the call that
    /// finished it, `None` before.
    pub(crate) fn walked_at(&self) -> Option<u64> {
        self.walked_at
    }

    /// The weighted count of the evidence formula, after a call of
    /// [`run`](Self::run) that succeeded: zero where an observation cannot
    /// hold, one where nothing is observed. With indicators it is the count
    /// of the links as well, which admit one value of the indicators in
    /// each world: `WMC(e ∧ L) = P(e)` of the program as grounded.
    pub(crate) fn evidence_mass(&self) -> Count {
        if self.impossible {
            return Count::ZERO;
        }
        assert!(
            self.walk.done,
            "the evidence is counted once the phase has answered"
        );
        self.mass.unwrap_or(Count::ONE)
    }

    /// Hands the evidence walk the stored formulas of the atoms it reads
    /// last ([`EvidenceWalk::take_last_reads`]), to negate or join rather
    /// than copy: of each atom observed that no query reads, as itself or
    /// through a template, and no tie stands on. For the phase's last run
    /// only ([`crate::evaluation::Evaluation`]):
    /// after an error, there is none.
    pub(crate) fn take_last_reads(&mut self, compiled: &mut Compiled) {
        self.walk.take_last_reads(compiled);
    }

    /// A completed result is consumed by the caller; do not run again after
    /// success. On an error, completed conjunctions and answers are
    /// retained, unless the walk took formulas ([`Self::take_last_reads`]).
    ///
    /// # Panics
    ///
    /// When a run failed after the walk took formulas.
    pub(crate) fn run(
        &mut self,
        gp: &GroundProgram,
        backend: &TddBackend,
        compiled: &mut Compiled,
    ) -> Result<(Option<Vec<QueryResult>>, QuerySizes), CompileError> {
        assert!(
            !self.spent,
            "a query phase that failed after taking formulas cannot go on"
        );
        let result = self.answer(gp, backend, compiled);
        self.spent = self.walk.took && result.is_err();
        result
    }

    /// [`Self::run`] but for its check.
    fn answer(
        &mut self,
        gp: &GroundProgram,
        backend: &TddBackend,
        compiled: &mut Compiled,
    ) -> Result<(Option<Vec<QueryResult>>, QuerySizes), CompileError> {
        let _route = backend
            .engine
            .limits()
            .edit(|c| c.with_sparse_route(QUERY_ROUTE));
        let QueryEvaluation {
            weights,
            scopes,
            indicator_of,
            impossible,
            walk,
            evidence,
            mass,
            counted,
            out,
            pending_query,
            sizes,
            walked_at,
            ..
        } = self;
        if *impossible {
            return Ok((None, *sizes));
        }
        if !walk.done {
            let t = Instant::now();
            let walked = walk.run(backend, compiled, scopes, sizes);
            sizes.walk_seconds += t.elapsed().as_secs_f64();
            *evidence = walked?;
            *walked_at = Some(backend.work_units());
        }
        let _on = backend.running_on();
        let compiled = &*compiled;
        let scopes = Scopes {
            backend,
            compiled,
            table: scopes,
        };
        let evidence = match evidence {
            None => None,
            Some((e, _)) => {
                // The evidence's weights, restricted to its scope once: every
                // literal query reads them.
                let w = weights.clone();
                sizes.evidence = backend.size(e);
                sizes.evidence_implicit = backend.implicit_size(e);
                sizes.record(sizes.evidence);
                if mass.is_none() {
                    let t = Instant::now();
                    *mass = Some(evidence_mass(backend, e, &w, counted, sizes)?);
                    sizes.count_seconds += t.elapsed().as_secs_f64();
                }
                let mass = mass.unwrap();
                // Only a mass that is zero as a count: in a float the
                // probability of a thousand observations is zero too.
                if mass.is_zero() {
                    sizes.routes = counted
                        .as_ref()
                        .map(CountedEvidence::routes)
                        .unwrap_or_default();
                    return Ok((None, *sizes));
                }
                Some(Evidence {
                    e,
                    weights: w,
                    mass,
                })
            }
        };
        let mut answers = Answers {
            gp,
            backend,
            compiled,
            scopes: &scopes,
            weights,
            indicator_of,
            evidence,
            counted,
            pending_query,
            sizes,
        };
        for (atom, id, positive) in gp.queries.iter().skip(out.len()) {
            // An answer the compile counted, one read off the counted
            // evidence, or one of an atom that cannot hold takes no product,
            // and the turn does not end before it: a trial whose compile or walk ends
            // past its turn's end finishes then, where it waited for its
            // next turn to read the answers (liftsep11: 16 s of the other
            // trials' turns; noisyor240_360's `td`, 240 literals, a turn
            // each of `dynamic:minfill` and `closed`).
            let p = match id {
                None => {
                    if *positive {
                        Count::ZERO
                    } else {
                        Count::ONE
                    }
                }
                Some(a) => match answers.read(*a, *positive)? {
                    Some(p) => p,
                    None => {
                        backend.pause()?;
                        answers.product(*a, *positive)?
                    }
                },
            };
            *answers.pending_query = None;
            backend.kept();
            out.push(QueryResult {
                atom: atom.clone(),
                positive: *positive,
                probability: p.to_f64().clamp(0.0, 1.0),
                count: p,
            });
        }
        sizes.routes = counted
            .as_ref()
            .map(CountedEvidence::routes)
            .unwrap_or_default();
        Ok((Some(std::mem::take(out)), *sizes))
    }
}

/// The scopes the query phase builds formulas on, interned like the
/// compiler's, and the compiler's put in first: two scopes over the same
/// variables are one vtree allocation.
struct Scopes<'a> {
    backend: &'a TddBackend<'a>,
    compiled: &'a Compiled,
    table: &'a RefCell<ScopeTable>,
}

impl Scopes<'_> {
    /// The scope over `vars`, ascending and distinct.
    fn over(&self, vars: &[VarId]) -> Result<VtreeScope, CompileError> {
        if vars.is_empty() {
            return Ok(self.backend.global());
        }
        if let Some(scope) = self.table.borrow().get(vars) {
            return Ok(scope);
        }
        let scope = self.backend.scope(vars)?;
        self.table.borrow_mut().insert(&scope);
        Ok(scope)
    }

    /// [`Scopes::over`] the variables `vars` of `a` and `b`, where it is
    /// built, by `Vtree::union`.
    fn union(
        &self,
        vars: &[VarId],
        a: &VtreeScope,
        b: &VtreeScope,
    ) -> Result<VtreeScope, CompileError> {
        if let Some(scope) = self.held(vars, a) {
            return Ok(scope);
        }
        self.built(vars, a, b, Vtree::union(a.vtree(), b.vtree())?)
    }

    /// The scope [`Scopes::union`] gives where it builds nothing.
    fn held(&self, vars: &[VarId], a: &VtreeScope) -> Option<VtreeScope> {
        if vars.is_empty() {
            return Some(a.clone());
        }
        self.table.borrow().get(vars)
    }

    /// [`Scopes::union`] where [`Scopes::held`] gave nothing, read off
    /// `f`, the conjunction of formulas on `a` and `b`, where its vtree is
    /// that union: an unweighted conjunction lives on the union projection of
    /// its operands' diagrams, and holding every variable of `a` and `b` it
    /// is theirs.
    fn union_of_result(
        &self,
        vars: &[VarId],
        a: &VtreeScope,
        b: &VtreeScope,
        f: &Tdd,
    ) -> Result<VtreeScope, CompileError> {
        if f.weights().is_some() || f.vtree().num_leaves() as usize != vars.len() {
            return self.union(vars, a, b);
        }
        let scope = self.built(vars, a, b, Arc::clone(f.vtree()))?;
        debug_assert!(
            scope
                .vtree()
                .same_tree(&Vtree::union(a.vtree(), b.vtree()).unwrap())
        );
        Ok(scope)
    }

    fn built(
        &self,
        vars: &[VarId],
        a: &VtreeScope,
        b: &VtreeScope,
        union: Arc<Vtree>,
    ) -> Result<VtreeScope, CompileError> {
        // One holding the other is a scope the table does not hold, and
        // `over` would make a new one.
        let scope = match Arc::ptr_eq(&union, a.vtree()) || Arc::ptr_eq(&union, b.vtree()) {
            true => self.backend.scope(vars)?,
            false => VtreeScope::new(union, vars),
        };
        self.table.borrow_mut().insert(&scope);
        Ok(scope)
    }

    /// The smallest scope the formula of atom `a` lives on: its component's
    /// for a derived atom, the fact itself for a fact, whatever the
    /// projection (a literal on the whole program costs a level per
    /// variable to build and to count, for each query of a fact), and the
    /// whole program for an atom of neither.
    fn own(&self, a: AtomId) -> Result<VtreeScope, CompileError> {
        if self.compiled.formulas[a as usize].is_some() {
            return Ok(self.compiled.scope_of(a).clone());
        }
        match self.compiled.var_of[a as usize] {
            Some(v) => self.over(&[v]),
            None => Ok(self.backend.global()),
        }
    }
}

/// The evidence formula, with its weights and its mass.
struct Evidence<'a> {
    e: &'a Tdd,
    weights: Probabilities,
    mass: Count,
}

/// The mass of the evidence formula `e` on its scope under its weights `w`.
/// Where the walk summed the evidence out as it built it (no query reads
/// it), the mass is the weighted value it left. Otherwise it is the
/// count's pass up: its levels under powers of two keep a count in floats
/// that the engine's evaluation, one range for the whole diagram, would
/// take again in `Count`s. That count is kept in `counted`, as the queries
/// read its pass down too, which is taken when one reads it.
fn evidence_mass(
    backend: &TddBackend,
    e: &Tdd,
    w: &Probabilities,
    counted: &mut Option<CountedEvidence>,
    sizes: &mut QuerySizes,
) -> Result<Count, CompileError> {
    if e.has_marginal_level() {
        // The walk summed the evidence out as it built it: its value is the
        // mass, a scaled float.
        let value = backend
            .engine
            .weighted_value(e)?
            .expect("a summed-out evidence formula carries its weights");
        return Ok(scaled(&value));
    }
    if counted.is_none() {
        let c = CountedEvidence::new(e, w, &mut sizes.recounts)?;
        sizes.grid_pairs = c.counted.grid_pairs();
        *counted = Some(c);
    }
    Ok(counted.as_ref().unwrap().total(e))
}

/// A weighted value of the walk's, which sums out in scaled floats.
fn scaled(value: &tididi::diagram::WeightValue) -> Count {
    let s = value
        .as_scaled()
        .expect("the walk sums out in scaled floats");
    match s.mantissa() {
        0.0 => Count::ZERO,
        m => Count::new(m).shifted(s.exponent()),
    }
}

/// What answering the queries of one run reads, and what it keeps between
/// runs: the counted evidence, a query's formula built and the sizes.
///
/// A query atom with a variable of its own on the evidence's scope, a fact
/// or an atom read through an indicator, is a literal of the evidence
/// formula: `P(q | e) = WMC(e AND x) / WMC(e)`, and one pass down the
/// evidence formula gives that count for every variable at once
/// ([`crate::eval::Counted::with_literal`]). With indicators the evidence
/// holds every link, and the formula of a query is counted against all of
/// it otherwise, once per query.
///
/// A query that is not a literal of the evidence is answered by counting
/// `q AND e` without building it (`eval::conjunction_count`): each query's
/// formula is walked against the counted evidence from the level of its
/// cone, its variables the evidence does not hold summed inside it.
/// Conjoining each query with the whole evidence formula, minimizing and
/// counting the product is most of the run on networks with many queries.
struct Answers<'a> {
    gp: &'a GroundProgram,
    backend: &'a TddBackend<'a>,
    compiled: &'a Compiled,
    scopes: &'a Scopes<'a>,
    weights: &'a Probabilities,
    indicator_of: &'a FxHashMap<AtomId, AtomId>,
    evidence: Option<Evidence<'a>>,
    counted: &'a mut Option<CountedEvidence>,
    pending_query: &'a mut Option<PendingQuery>,
    sizes: &'a mut QuerySizes,
}

impl<'a> Answers<'a> {
    /// `P(l | e)` for the literal `l` of polarity `positive` on `a`, where
    /// it takes no product: read off the counted evidence, or counted by
    /// the compile; `None` otherwise ([`Self::product`]).
    fn read(&mut self, a: AtomId, positive: bool) -> Result<Option<Count>, CompileError> {
        // A literal's count reads the pass down, walked by the first
        // literal under each level.
        let t = Instant::now();
        if let Some(p) = self.literal(a, positive)? {
            self.sizes.count_seconds += t.elapsed().as_secs_f64();
            return Ok(Some(p));
        }
        // Counted by the compile where it dropped the formula.
        Ok(self
            .compiled
            .for_queries
            .counted
            .get(&a)
            .map(|&(atom, negation)| if positive { atom } else { negation }))
    }

    /// `P(l | e)` for the literal `l` of polarity `positive` on `a`, where
    /// [`Self::read`] gives none.
    ///
    /// The stored formula of a query atom is counted as it is. A query of
    /// the other polarity is `1 - m` from the stored formula's count `m`,
    /// or where that is too small to keep its digits, the count of the
    /// complement's formula (`eval::complement`). A fact's literal and a
    /// literal of the evidence are counted in the polarity asked.
    fn product(&mut self, a: AtomId, positive: bool) -> Result<Count, CompileError> {
        // A query answered through a template counts the template's formula
        // under the probabilities it gives.
        let template = self.compiled.for_queries.templates.get(&a);
        let a = template.map_or(a, |t| t.atom);
        // The polarity of the formula counted first: the stored formula's,
        // or for a fact the polarity asked.
        let first = if self.compiled.formulas[a as usize].is_some() {
            self.compiled.stored_positive(a)
        } else {
            positive
        };
        let m = self.count(a, template, first)?;
        if first == positive {
            Ok(m)
        } else {
            crate::eval::complement(m, || self.count(a, template, positive))
        }
    }

    /// `P(l | e)` for the literal `l` of polarity `positive` on `a`, where
    /// `a` has a variable of its own on the evidence's scope.
    fn literal(&mut self, a: AtomId, positive: bool) -> Result<Option<Count>, CompileError> {
        let Some(ev) = &self.evidence else {
            return Ok(None);
        };
        let fact = if self.gp.is_fact(a) {
            a
        } else if let Some(&copy) = self.indicator_of.get(&a) {
            copy
        } else {
            return Ok(None);
        };
        let Some(v) = self.compiled.var_of[fact as usize] else {
            return Ok(None);
        };
        let (Some(leaf), Some(c)) = (ev.e.vtree().leaf_of(v), self.counted.as_mut()) else {
            return Ok(None);
        };
        let var = v;
        loop {
            let p = match &c.counted {
                Counts::Plain(plain) => {
                    literal_ratio(plain, ev.e, leaf, var, positive, &ev.weights, ev.mass)?
                }
                Counts::Wide(wide) => {
                    literal_ratio(wide, ev.e, leaf, var, positive, &ev.weights, ev.mass)?
                }
            };
            match p {
                Some(p) => return Ok(Some(p)),
                None => c.widen(&mut self.sizes.recounts)?,
            }
        }
    }

    /// `P(l | e)` for the literal `l` of polarity `polarity` on `a`, from
    /// the formula of `l` ([`Self::formula`]), under the probabilities
    /// `template` gives where it answers the query.
    fn count(
        &mut self,
        a: AtomId,
        template: Option<&Template>,
        polarity: bool,
    ) -> Result<Count, CompileError> {
        let t = Instant::now();
        let mass = if self.evidence.is_none() {
            self.count_alone(a, template, polarity)?
        } else {
            self.count_against(a, template, polarity)?
        };
        self.sizes.product_seconds += t.elapsed().as_secs_f64();
        Ok(mass)
    }

    /// `P(l)`, with nothing to conjoin: the formula of `l` counted where it
    /// was built, and kept across a size stop.
    fn count_alone(
        &mut self,
        a: AtomId,
        template: Option<&Template>,
        polarity: bool,
    ) -> Result<Count, CompileError> {
        if self
            .pending_query
            .as_ref()
            .is_none_or(|p| p.positive != polarity)
        {
            self.sizes.products += 1;
            let formula = self.formula(a, polarity)?;
            *self.pending_query = Some(PendingQuery {
                formula,
                positive: polarity,
            });
        }
        let (f, scope) = unpack(
            self.compiled,
            &self.pending_query.as_ref().unwrap().formula,
            a,
        );
        let w = self.weights_on(scope, template);
        self.sizes.record(self.backend.size(f));
        Ok(crate::eval::mass(
            self.backend.engine,
            f,
            &w,
            &mut self.sizes.recounts,
        )?)
    }

    /// `P(l | e)`: the formula of `l` counted where it was built, walked
    /// against the counted evidence, which reads it on the evidence's
    /// projection off the map of its variables.
    fn count_against(
        &mut self,
        a: AtomId,
        template: Option<&Template>,
        polarity: bool,
    ) -> Result<Count, CompileError> {
        self.sizes.products += 1;
        let built = self.formula(a, polarity)?;
        let (q, q_scope) = unpack(self.compiled, &built, a);
        let q_w = self.weights_on(q_scope, template);
        let ev = self.evidence.as_ref().unwrap();
        let c = self
            .counted
            .as_mut()
            .expect("the evidence is counted where a query reads it");
        let e_vtree = ev.e.vtree();
        let leaf_in_e = |v: VarId| e_vtree.leaf_of(v);
        // The walk's work charged to the engine's work clock, so a
        // trial's work budget covers them, once: a walk again in counts is
        // not charged.
        let host = |units: u64| self.backend.engine.limits().poll_host_work(units);
        let mut charged = false;
        loop {
            let p = match &c.counted {
                Counts::Plain(plain) => joint_ratio(
                    (ev.e, plain),
                    &c.shape,
                    (q, &q_w),
                    &leaf_in_e,
                    ev.mass,
                    &mut charged,
                    &host,
                )?,
                Counts::Wide(wide) => joint_ratio(
                    (ev.e, wide),
                    &c.shape,
                    (q, &q_w),
                    &leaf_in_e,
                    ev.mass,
                    &mut charged,
                    &host,
                )?,
            };
            match p {
                Some(p) => return Ok(p),
                None => c.widen(&mut self.sizes.recounts)?,
            }
        }
    }

    /// The formula of the literal of polarity `polarity` on `a`, and its
    /// scope: `None` where it is `a`'s stored formula, read in place; its
    /// negation otherwise, or a literal for a fact.
    fn formula(&mut self, a: AtomId, polarity: bool) -> Result<Option<Formula>, CompileError> {
        if self.compiled.formulas[a as usize].is_some()
            && self.compiled.stored_positive(a) == polarity
        {
            return Ok(None);
        }
        let scope = self.scopes.own(a)?;
        let f = self.compiled.literal_formula(
            self.backend,
            &scope,
            a,
            polarity,
            (&mut self.sizes.negations, NegationSource::Query),
        )?;
        Ok(Some((f, scope)))
    }

    /// The weights on `scope`, under the probabilities `template` gives
    /// where it answers the query.
    fn weights_on(
        &self,
        scope: &VtreeScope,
        template: Option<&Template>,
    ) -> Cow<'a, Probabilities> {
        match template {
            Some(t) => Cow::Owned(t.weights(self.weights, &self.compiled.var_of, scope)),
            None => Cow::Borrowed(self.weights),
        }
    }
}

/// `built` if the query built a formula, or the stored formula of `a` in
/// `compiled` and its scope.
fn unpack<'a>(
    compiled: &'a Compiled,
    built: &'a Option<Formula>,
    a: AtomId,
) -> (&'a Tdd, &'a VtreeScope) {
    match built {
        Some((f, scope)) => (f, scope),
        None => {
            let f = compiled.formulas[a as usize]
                .as_deref()
                .expect("the stored polarity's formula is stored");
            (f, compiled.scope_of(a))
        }
    }
}

/// The evidence formula counted up and down once, on its own scope: its
/// mass, the count with each of its literals and the walks of the queries
/// that are not its literals all read it.
struct CountedEvidence {
    counted: Counts,
    /// The routes of a count this one replaced ([`CountedEvidence::widen`]).
    widened: crate::eval::Routes,
    /// What the walks of the queries read of the formula's vtree and levels.
    shape: crate::eval::Shape,
}

impl CountedEvidence {
    fn new(
        e: &Tdd,
        w: &Probabilities,
        recounts: &mut usize,
    ) -> Result<Self, tididi::OperationError> {
        Ok(CountedEvidence {
            counted: crate::eval::count_exact(e, w, recounts)?,
            widened: crate::eval::Routes::default(),
            shape: crate::eval::Shape::of(e),
        })
    }

    /// The evidence's count taken over in [`Count`]s, where a query read
    /// against its count in floats was not exact ([`Counts::widen`]);
    /// `recounts` counts it.
    fn widen(&mut self, recounts: &mut usize) -> Result<(), tididi::OperationError> {
        self.widened = self.counted.widen()?;
        *recounts += 1;
        Ok(())
    }

    /// The pairs the count's passes took by each route, with those of a
    /// count it replaced.
    fn routes(&self) -> crate::eval::Routes {
        self.widened.plus(self.counted.routes())
    }

    /// The mass, exactly.
    fn total(&self, e: &Tdd) -> Count {
        self.counted.total(e)
    }
}

/// `P(x | e)` for the variable `var` at `leaf` of the evidence formula `e`
/// of mass `mass`, counted in `c`; `None` where the count is not exact.
fn literal_ratio<V: Value>(
    c: &Counted<V>,
    e: &Tdd,
    leaf: VtreeIdx,
    var: VarId,
    positive: bool,
    w: &Probabilities,
    mass: Count,
) -> Result<Option<Count>, tididi::OperationError> {
    Ok(c.with_literal(e, leaf, var, positive, w)?
        .map(|with| with.quotient(mass)))
}

/// `P(q | e)` for the query formula `q`, counted against the evidence
/// formula `e` of mass `mass` (`eval::conjunction_count`); `None` where the
/// count is not exact. The walk's work is charged through `host`
/// unless `charged` says a walk of this query already was, and a walk that
/// finishes sets it.
fn joint_ratio<V: Value>(
    (e, c): (&Tdd, &Counted<V>),
    shape: &crate::eval::Shape,
    (q, q_w): (&Tdd, &Probabilities),
    leaf_in_e: &impl Fn(VarId) -> Option<VtreeIdx>,
    mass: Count,
    charged: &mut bool,
    host: &impl Fn(u64) -> Result<(), tididi::OperationError>,
) -> Result<Option<Count>, tididi::OperationError> {
    let q_counted = crate::eval::count::<V>(q, q_w)?;
    let charge = !*charged;
    let poll = |units: u64| if charge { host(units) } else { Ok(()) };
    let (joint, exact) =
        crate::eval::conjunction_count(e, c, shape, q, &q_counted, leaf_in_e, poll)?;
    *charged = true;
    Ok(exact.then(|| joint.quotient(mass)))
}

/// A query's formula kept across a size stop, and the polarity of the
/// literal it is the formula of: the formula built, or `None` for the
/// atom's stored formula, read in place.
struct PendingQuery {
    formula: Option<Formula>,
    positive: bool,
}

/// The sparse route the query phase's conjunctions take. The walk conjoins a
/// large accumulator with small factors, and at the levels above a factor's
/// variables the dense grid of the two is mostly empty. The compile keeps
/// the library's default (64, 4096), which is faster there.
const QUERY_ROUTE: SparseRoute = SparseRoute::new(16, 1024);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tp::{Formulation, Projection, compile, fact_variables};
    use crate::{GroundOptions, vtree::Kind};
    use tididi::OperationError;
    use tididi::limits::{LimitConfig, StopAt, StopRules};

    fn ground(source: &str) -> GroundProgram {
        crate::ground::ground(
            &crate::syntax::parse_program(source).unwrap(),
            &GroundOptions::default(),
        )
        .unwrap()
    }

    #[test]
    fn engine_stops_preserve_conditionals_in_both_formulations_and_rewrites() {
        // Evidence that fixes no atom, so that the grounder keeps all three
        // observations (src/ground/finish/condition.rs). Of the 16 worlds of f(0)
        // to f(3), 9 have g false and k true, 2 of them h0 and 2 h2.
        let source = "0.5::f(0). 0.5::f(1). 0.5::f(2). 0.5::f(3).
            0.5::f(4). 0.5::f(5). 0.5::f(6). 0.5::f(7).
            h0 :- f(0),f(1). h2 :- f(2),f(3). h4 :- f(4). h4 :- f(5). h6 :- f(6),f(7).
            g :- f(0),f(3). k :- f(1). k :- f(2).
            q :- h0,h6. evidence(g,false). evidence(k,true). evidence(h4,true).
            query(h0). query(h2). query(h4). query(h6). query(q). query(\\+q).";
        for indicators in [false, true] {
            let gp = if indicators {
                crate::indicators::introduce(&ground(source)).unwrap()
            } else {
                ground(source)
            };
            for form in [Formulation::Primal, Formulation::Dual] {
                for projection in [Projection::Off, Projection::default()] {
                    let (
                        crate::vtree::Layout {
                            vtree: tree, order, ..
                        },
                        _,
                    ) = crate::vtree::build(&gp, &crate::ground::deps::Deps::of(&gp), Kind::Closed)
                        .unwrap();
                    let compile_it = || {
                        tree.context().run(|engine| {
                            compile(
                                &gp,
                                fact_variables(&gp, &order),
                                form,
                                &TddBackend::new(engine, tree.clone()),
                                projection,
                            )
                            .unwrap()
                        })
                    };
                    // A query phase drops the formulas it read last: each
                    // phase has a compile of its own.
                    let mut compiled = compile_it();
                    let mut state = tree.context().run(|engine| {
                        QueryEvaluation::new(&gp, &TddBackend::new(engine, tree.clone()), &compiled)
                    });
                    let mut budget = 1;
                    let mut stops = 0;
                    // The steps finished grow with each stop, out of the
                    // walk's joins, then out of the queries.
                    let mut done = 0;
                    let mut answering = false;
                    let (answers, sizes) = loop {
                        let result = tree.context().run(|engine| {
                            let limit = LimitConfig::none().with_stop_rules(
                                StopRules::default().with_unconditional(Some(StopAt::WorkUnits(
                                    engine.limits().work_units() + budget,
                                ))),
                            );
                            let _guard = engine.limits().scope(limit);
                            state.run(&gp, &TddBackend::new(engine, tree.clone()), &mut compiled)
                        });
                        match result {
                            Ok(result) => break result,
                            Err(CompileError::Tdd(OperationError::Stopped)) => {
                                let (now, all) = state.progress();
                                if state.walk.done && !answering {
                                    answering = true;
                                    done = 0;
                                }
                                let steps = if answering {
                                    gp.queries.len()
                                } else {
                                    gp.evidence.len() - 1
                                };
                                assert_eq!(all, steps);
                                assert!(done <= now && now < all, "{done} {now} {all}");
                                done = now;
                                stops += 1;
                                budget *= 2;
                            }
                            Err(e) => panic!("{e}"),
                        }
                        assert!(stops < 24, "a growing budget must eventually complete");
                    };
                    assert!(stops > 1);
                    assert_eq!(state.walk.completed_joins, gp.evidence.len() - 1);
                    let answers = answers.unwrap();
                    assert_eq!(answers.len(), 6);
                    for (answer, expected) in answers.iter().zip([
                        2.0 / 9.0,
                        2.0 / 9.0,
                        1.0,
                        0.25,
                        1.0 / 18.0,
                        17.0 / 18.0,
                    ]) {
                        assert!(
                            (answer.probability - expected).abs() < 1e-12,
                            "{answer:?} indicators {indicators} {form:?}"
                        );
                    }
                    let (fresh, fresh_sizes) = tree
                        .context()
                        .run(|engine| {
                            query_probabilities(
                                &gp,
                                &TddBackend::new(engine, tree.clone()),
                                &mut compile_it(),
                            )
                        })
                        .unwrap();
                    assert_eq!(Some(answers), fresh);
                    assert_eq!(sizes.evidence, fresh_sizes.evidence);
                    assert_eq!(sizes.largest, fresh_sizes.largest);
                }
            }
        }
    }

    /// The source of the tests of the walk's taken formulas: `g` observed
    /// false and `k` true, neither queried, and `h4` observed and queried.
    const TAKEN_SOURCE: &str = "0.5::f(0). 0.5::f(1). 0.5::f(2). 0.5::f(3).
        0.5::f(4). 0.5::f(5). 0.5::f(6). 0.5::f(7).
        h0 :- f(0),f(1). h2 :- f(2),f(3). h4 :- f(4). h4 :- f(5). h6 :- f(6),f(7).
        g :- f(0),f(3). k :- f(1). k :- f(2).
        q :- h0,h6. evidence(g,false). evidence(k,true). evidence(h4,true).
        query(h0). query(h2). query(h4). query(h6). query(q). query(\\+q).";

    #[test]
    fn the_walk_takes_the_formulas_it_reads_last() {
        let gp = ground(TAKEN_SOURCE);
        let id = |name: &str| {
            gp.atoms()
                .iter()
                .position(|a| a.to_string() == name)
                .unwrap()
        };
        for form in [Formulation::Primal, Formulation::Dual] {
            for projection in [Projection::Off, Projection::default()] {
                let (
                    crate::vtree::Layout {
                        vtree: tree, order, ..
                    },
                    _,
                ) = crate::vtree::build(&gp, &crate::ground::deps::Deps::of(&gp), Kind::Closed)
                    .unwrap();
                // The answers and the negations, and which of g, k and h4
                // keep their stored formulas before and after the walk, with
                // the take and without it, short of the last call as a race's
                // attempt runs: a copy's last read drops the formula after.
                let run = |take: bool| {
                    tree.context().run(|engine| {
                        let backend = TddBackend::new(engine, tree.clone());
                        let mut compiled =
                            compile(&gp, fact_variables(&gp, &order), form, &backend, projection)
                                .unwrap();
                        let mut state = QueryEvaluation::new(&gp, &backend, &compiled);
                        if take {
                            state.take_last_reads(&mut compiled);
                        }
                        let held =
                            |c: &Compiled| ["g", "k", "h4"].map(|x| c.formulas[id(x)].is_some());
                        let before = held(&compiled);
                        let (answers, sizes) = state.run(&gp, &backend, &mut compiled).unwrap();
                        (answers.unwrap(), sizes.negations, before, held(&compiled))
                    })
                };
                let (copied, taken) = (run(false), run(true));
                assert_eq!(copied.0, taken.0);
                assert_eq!(copied.1, taken.1);
                assert_eq!(copied.2, [true; 3]);
                assert_eq!(taken.2, [false, false, true], "{form:?} {projection:?}");
                assert_eq!(copied.3, [false, false, true], "{form:?} {projection:?}");
                assert_eq!(taken.3, [false, false, true]);
            }
        }
    }

    #[test]
    fn a_summing_walk_keeps_the_formulas_it_copies() {
        // No query reads the evidence, so the walk sums out, and a walk that
        // puts nothing off may start over in its place and read them again.
        let source = TAKEN_SOURCE.split("query(").next().unwrap();
        let gp = crate::ground::ground(
            &crate::syntax::parse_program(source).unwrap(),
            &GroundOptions {
                detach: false,
                ..GroundOptions::default()
            },
        )
        .unwrap();
        let id = |name: &str| {
            gp.atoms()
                .iter()
                .position(|a| a.to_string() == name)
                .unwrap()
        };
        let (
            crate::vtree::Layout {
                vtree: tree, order, ..
            },
            _,
        ) = crate::vtree::build(&gp, &crate::ground::deps::Deps::of(&gp), Kind::Closed).unwrap();
        tree.context().run(|engine| {
            let backend = TddBackend::new(engine, tree.clone());
            let mut compiled = compile(
                &gp,
                fact_variables(&gp, &order),
                Formulation::Dual,
                &backend,
                Projection::default(),
            )
            .unwrap();
            let mut state = QueryEvaluation::new(&gp, &backend, &compiled);
            let held = |c: &Compiled| ["g", "k", "h4"].map(|x| c.formulas[id(x)].is_some());
            assert_eq!(held(&compiled), [true; 3]);
            state.run(&gp, &backend, &mut compiled).unwrap();
            assert_eq!(held(&compiled), [true; 3]);
        });
    }

    #[test]
    #[should_panic(expected = "cannot go on")]
    fn a_walk_that_took_formulas_does_not_go_on_after_an_error() {
        let gp = ground(TAKEN_SOURCE);
        let (
            crate::vtree::Layout {
                vtree: tree, order, ..
            },
            _,
        ) = crate::vtree::build(&gp, &crate::ground::deps::Deps::of(&gp), Kind::Closed).unwrap();
        tree.context().run(|engine| {
            let backend = TddBackend::new(engine, tree.clone());
            let mut compiled = compile(
                &gp,
                fact_variables(&gp, &order),
                Formulation::Dual,
                &backend,
                Projection::default(),
            )
            .unwrap();
            let mut state = QueryEvaluation::new(&gp, &backend, &compiled);
            state.take_last_reads(&mut compiled);
            {
                let limit =
                    LimitConfig::none().with_stop_rules(StopRules::default().with_unconditional(
                        Some(StopAt::WorkUnits(engine.limits().work_units() + 1)),
                    ));
                let _guard = engine.limits().scope(limit);
                assert!(matches!(
                    state.run(&gp, &backend, &mut compiled),
                    Err(CompileError::Tdd(OperationError::Stopped))
                ));
            }
            let _ = state.run(&gp, &backend, &mut compiled);
        });
    }

    #[test]
    fn the_walk_holds_nothing_by_vtree_node_once_done() {
        // A chain of observations: the walk holds its tables by the nodes
        // that have an observation or a result their parent has not read,
        // and an emptied slot holds a pointer, so a walk over millions of
        // nodes holds only its frontier. Once done, it holds nothing.
        assert_eq!(
            std::mem::size_of::<Option<Box<Formula>>>(),
            std::mem::size_of::<usize>()
        );
        let mut source = String::new();
        for i in 0..64 {
            source.push_str(&format!("0.5::f({i}).\nquery(f({i})).\n"));
            source.push_str(&format!("evidence(f({i}),true).\n"));
        }
        let gp = ground(&source);
        let (
            crate::vtree::Layout {
                vtree: tree, order, ..
            },
            _,
        ) = crate::vtree::build(&gp, &crate::ground::deps::Deps::of(&gp), Kind::Closed).unwrap();
        tree.context().run(|engine| {
            let backend = TddBackend::new(engine, tree.clone());
            let mut compiled = compile(
                &gp,
                fact_variables(&gp, &order),
                Formulation::Dual,
                &backend,
                Projection::default(),
            )
            .unwrap();
            let mut state = QueryEvaluation::new(&gp, &backend, &compiled);
            assert_eq!(state.walk.held(), (0, 0, 0));
            let (answers, _) = state.run(&gp, &backend, &mut compiled).unwrap();
            assert!(answers.unwrap().iter().all(|a| a.probability == 1.0));
            assert_eq!(state.walk.completed_joins, 63);
            assert_eq!(state.walk.held(), (0, 0, 0), "every result is read");
        });
    }

    #[test]
    fn a_join_that_sums_out_its_scope_runs_past_the_caps() {
        // Two observations and no query: the walk's one join sums out its
        // whole scope into P(e), and a cap of one emitted node and a stop
        // past one pair, which a join that keeps its result is held to,
        // do not cut it short. P(a, b) = P(f1) + P(¬f1) P(f0) P(f2).
        let source = "0.5::f(0). 0.5::f(1). 0.5::f(2).
            a :- f(0). a :- f(1). b :- f(1). b :- f(2).
            evidence(a,true). evidence(b,true).";
        let gp = crate::ground::ground(
            &crate::syntax::parse_program(source).unwrap(),
            &GroundOptions {
                detach: false,
                ..GroundOptions::default()
            },
        )
        .unwrap();
        assert_eq!(gp.evidence.len(), 2);
        let (
            crate::vtree::Layout {
                vtree: tree, order, ..
            },
            _,
        ) = crate::vtree::build(&gp, &crate::ground::deps::Deps::of(&gp), Kind::Closed).unwrap();
        let (mass, sizes) = tree.context().run(|engine| {
            let backend = TddBackend::new(engine, tree.clone());
            let mut compiled = compile(
                &gp,
                fact_variables(&gp, &order),
                Formulation::Primal,
                &backend,
                Projection::Off,
            )
            .unwrap();
            let mut state = QueryEvaluation::new(&gp, &backend, &compiled);
            let limit = LimitConfig::none()
                .with_output_node_cap(Some(1))
                .with_stop_rules(
                    StopRules::default().with_after_pairs(Some((1, StopAt::WorkUnits(0)))),
                );
            let _guard = engine.limits().scope(limit);
            let result = state.run(&gp, &backend, &mut compiled);
            let (_, sizes) = result.unwrap_or_else(|e| panic!("{e} at {:?}", state.progress()));
            (state.evidence_mass(), sizes)
        });
        assert_eq!(sizes.summing_joins, 1);
        let p = (gp.weight * mass).normalized().to_f64();
        assert!((p - 0.625).abs() < 1e-12, "P(e) = {p}");
    }

    #[test]
    fn a_summing_walk_stopped_before_a_collapse_keeps_the_join() {
        // A chain of facts f(0..n), each neighbouring pair's parity
        // observed: the walk sums out each fact once no later join reads
        // it. Each such join is stopped once after the conjunction spent
        // its operands, and the walk resumed. Hand computed by the forward
        // recursion over the chain.
        let n = 12;
        let p = |i: usize| 0.3 + 0.1 * (i % 5) as f64;
        let odd = |i: usize| i % 3 != 1;
        let mut source = String::new();
        for i in 0..n {
            source.push_str(&format!("{}::f({i}).\n", p(i)));
        }
        for i in 0..n - 1 {
            let j = i + 1;
            source.push_str(&format!(
                "c({i}) :- f({i}), \\+f({j}).\nc({i}) :- \\+f({i}), f({j}).\n\
                 evidence(c({i}), {}).\n",
                odd(i)
            ));
        }
        let mut alpha = [p(0), 1.0 - p(0)];
        for i in 0..n - 1 {
            let (t, f) = (p(i + 1), 1.0 - p(i + 1));
            alpha = if odd(i) {
                [alpha[1] * t, alpha[0] * f]
            } else {
                [alpha[0] * t, alpha[1] * f]
            };
        }
        let expected = alpha[0] + alpha[1];
        let gp = crate::ground::ground(
            &crate::syntax::parse_program(&source).unwrap(),
            &GroundOptions {
                detach: false,
                ..GroundOptions::default()
            },
        )
        .unwrap();
        let (
            crate::vtree::Layout {
                vtree: tree, order, ..
            },
            _,
        ) = crate::vtree::build(&gp, &crate::ground::deps::Deps::of(&gp), Kind::Closed).unwrap();
        let mut stopped = 0;
        for stop in [false, true] {
            let mass = tree.context().run(|engine| {
                let backend = TddBackend::new(engine, tree.clone());
                let mut compiled = compile(
                    &gp,
                    fact_variables(&gp, &order),
                    Formulation::Dual,
                    &backend,
                    Projection::default(),
                )
                .unwrap();
                let mut state = QueryEvaluation::new(&gp, &backend, &compiled);
                state.walk.probe.stop_collapses = stop;
                loop {
                    match state.run(&gp, &backend, &mut compiled) {
                        Err(CompileError::Tdd(OperationError::Stopped)) if stop => {}
                        result => {
                            result.unwrap();
                            break;
                        }
                    }
                }
                stopped += state.walk.probe.stopped_collapses;
                state.evidence_mass()
            });
            let p = (gp.weight * mass).normalized().to_f64();
            assert!((p - expected).abs() < 1e-12, "P(e) = {p}, stop {stop}");
        }
        assert!(stopped > 0, "no join summed out");
    }

    #[test]
    fn summing_walks_with_batch_joins_given_up_keep_the_evidence_probability() {
        // Random weighted CNFs over 10 facts, each clause's violation
        // observed false, under two vtrees: P(e) as the summing walk takes
        // it, with every batch join given up alone (rule J's chains), and
        // putting nothing off (rule P off), against the 2^10 worlds.
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let n = 10;
        let mut given_up = 0;
        for _ in 0..10 {
            let p: Vec<f64> = (0..n)
                .map(|_| 0.1 + 0.8 * (next() % 1000) as f64 / 1000.0)
                .collect();
            let bodies: Vec<Vec<(usize, bool)>> = (0..14)
                .map(|_| {
                    let k = 2 + next() % 3;
                    (0..k)
                        .map(|_| ((next() % n as u64) as usize, next() % 2 == 0))
                        .collect()
                })
                .collect();
            let mut source = String::new();
            for (v, q) in p.iter().enumerate() {
                source.push_str(&format!("{q}::x({v}).\n"));
            }
            for (j, body) in bodies.iter().enumerate() {
                let body: Vec<String> = body
                    .iter()
                    .map(|&(v, pos)| format!("{}x({v})", if pos { "" } else { "\\+" }))
                    .collect();
                source.push_str(&format!(
                    "violated({j}) :- {}.\nevidence(violated({j}), false).\n",
                    body.join(", ")
                ));
            }
            let expected: f64 = (0..1usize << n)
                .filter(|w| {
                    bodies.iter().all(|body| {
                        !body
                            .iter()
                            .all(|&(v, pos)| (w >> v) & 1 == usize::from(pos))
                    })
                })
                .map(|w| {
                    (0..n)
                        .map(|v| if (w >> v) & 1 == 1 { p[v] } else { 1.0 - p[v] })
                        .product::<f64>()
                })
                .sum();
            let gp = crate::ground::ground(
                &crate::syntax::parse_program(&source).unwrap(),
                &GroundOptions {
                    detach: false,
                    ..GroundOptions::default()
                },
            )
            .unwrap();
            for strategy in [Kind::Closed, Kind::Families { search: false }] {
                let Ok((
                    crate::vtree::Layout {
                        vtree: tree, order, ..
                    },
                    _,
                )) = crate::vtree::build(&gp, &crate::ground::deps::Deps::of(&gp), strategy)
                else {
                    continue;
                };
                for (give_up, nothing_off) in [(false, false), (true, false), (false, true)] {
                    let (mass, joins) = tree.context().run(|engine| {
                        let backend = TddBackend::new(engine, tree.clone());
                        let mut compiled = compile(
                            &gp,
                            fact_variables(&gp, &order),
                            Formulation::Dual,
                            &backend,
                            Projection::default(),
                        )
                        .unwrap();
                        let mut state = QueryEvaluation::new(&gp, &backend, &compiled);
                        if nothing_off {
                            state = state.putting_nothing_off();
                        }
                        state.walk.probe.give_up_batches = give_up;
                        state.run(&gp, &backend, &mut compiled).unwrap();
                        (state.evidence_mass(), state.walk.probe.unbatched_joins)
                    });
                    given_up += joins;
                    let p_e = (gp.weight * mass).normalized().to_f64();
                    assert!(
                        (p_e - expected).abs() < 1e-12,
                        "P(e) = {p_e}, expected {expected}, {strategy:?} {give_up} {nothing_off}"
                    );
                }
            }
        }
        assert!(given_up > 0, "no batch join given up");
    }

    #[test]
    fn no_join_sums_out_a_variable_a_later_operand_has_as_a_leaf() {
        // A weighted CNF whose walk conjoins a group of factors. On the
        // group's shared scope each result would have a leaf for every
        // variable of it, also those its observations do not read, and a
        // join that summed such a variable into a region would leave the
        // group's next join with a leaf in it, which the conjunction
        // refuses. The walk's check at each join (`SumOut::leaf_in_region`)
        // holds; P(e) by enumeration of the 2^10 worlds.
        let clauses = [
            "\\+x(9), x(2), \\+x(7)",
            "x(8), \\+x(9), x(6), \\+x(7)",
            "x(9), x(5), x(6)",
            "x(1), x(4), \\+x(6)",
            "\\+x(7), \\+x(9)",
            "\\+x(9), \\+x(10), \\+x(1)",
            "\\+x(10), \\+x(9)",
            "x(9), \\+x(1)",
            "\\+x(10), \\+x(1), \\+x(2), x(3)",
            "\\+x(1), \\+x(10)",
            "x(10), x(2)",
            "\\+x(1), x(2), \\+x(3), \\+x(4)",
        ];
        let p = [0.3, 0.2, 0.2, 0.5, 0.5, 0.2, 0.5, 0.5, 0.2, 0.5];
        let mut source = String::new();
        for (v, q) in p.iter().enumerate() {
            source.push_str(&format!("{q}::x({}).\n", v + 1));
        }
        for (j, body) in clauses.iter().enumerate() {
            source.push_str(&format!(
                "violated({j}) :- {body}.\nevidence(violated({j}), false).\n"
            ));
        }
        let gp = crate::ground::ground(
            &crate::syntax::parse_program(&source).unwrap(),
            &GroundOptions {
                detach: false,
                classes: true,
                defined: false,
                ..GroundOptions::default()
            },
        )
        .unwrap();
        let options = crate::Options {
            strategy: crate::Strategy::Auto,
            projection: Some(Projection::default()),
            ..crate::Options::default()
        };
        let run = crate::solve_ground(gp, &options).unwrap();
        let p_e = run.evidence_probability.expect("P(e)").to_f64();
        assert!((p_e - 0.1678).abs() < 1e-12, "P(e) = {p_e}");
    }

    #[test]
    fn a_collapse_that_drops_every_variable_leaves_its_result_on_no_variable() {
        // Inconsistent evidence whose walk sums every variable of a join's
        // result into regions: the result's scope then holds no variable,
        // where `Scopes::over` of none is the whole program, whose variables
        // the walk's check at each join (`SumOut::check_scope`) finds summed
        // out.
        let clauses = [
            "x(6)",
            "\\+x(4)",
            "\\+x(5), x(4)",
            "x(4), \\+x(1)",
            "x(8), x(3)",
            "\\+x(7)",
            "x(5), \\+x(8), \\+x(1)",
            "\\+x(5)",
            "\\+x(4), \\+x(2), x(1)",
            "\\+x(6)",
            "\\+x(8)",
            "x(6)",
            "x(1), x(4), \\+x(2)",
            "\\+x(1)",
            "\\+x(3), x(1), x(3)",
        ];
        let p = [0.8, 0.4, 0.2, 0.7, 0.5, 0.5, 0.7, 0.6];
        let mut source = String::new();
        for (v, q) in p.iter().enumerate() {
            source.push_str(&format!("{q}::x({}).\n", v + 1));
        }
        for (j, body) in clauses.iter().enumerate() {
            source.push_str(&format!(
                "violated({j}) :- {body}.\nevidence(violated({j}), false).\n"
            ));
        }
        let gp = crate::ground::ground(
            &crate::syntax::parse_program(&source).unwrap(),
            &GroundOptions {
                detach: false,
                classes: true,
                defined: false,
                ..GroundOptions::default()
            },
        )
        .unwrap();
        let options = crate::Options {
            strategy: crate::Strategy::Auto,
            projection: Some(Projection::default()),
            ..crate::Options::default()
        };
        let run = crate::solve_ground(gp, &options).unwrap();
        assert_eq!(run.evidence_probability.map(|p| p.to_f64()), Some(0.0));
    }

    #[test]
    fn a_summed_out_mass_on_a_projection_is_its_mass_on_its_own_variables() {
        // Facts 1 and 2; 3 and 4 are indicators, each of `One` weight 2,
        // in the home but not in the projection the formula is on.
        use tididi::Literal;
        use tididi::diagram::{Arithmetic, FreeWeight, LiteralWeights, RationalWeights, Weights};
        use tididi::vtree::Home;
        let w = Probabilities {
            pos: vec![0.5, 0.25, 0.625, 1.0, 1.0],
            neg: vec![0.5, 0.75, 0.375, 1.0, 1.0],
            one: vec![1.0, 1.0, 1.0, 2.0, 2.0],
        };
        let rational = |x: f64| num_rational::BigRational::from_float(x).unwrap();
        let weights: Vec<_> = (1..w.pos.len())
            .map(|v| LiteralWeights {
                negative: rational(w.neg[v]),
                positive: rational(w.pos[v]),
            })
            .collect();
        let mass_on = |leaves: u32| {
            let tree = crate::vtree::home_root(Vtree::balanced(leaves));
            tree.context().run(|engine| {
                let backend = TddBackend::new(engine, tree.clone());
                let store = Weights::new(
                    RationalWeights::from_literals(&weights[..leaves as usize]),
                    Arithmetic::ScaledFloat,
                )
                .with_free(FreeWeight::One);
                let home = Home::weighted(Vtree::clone(&tree), store).unwrap();
                let lit = |v: u32| Literal::pos(VarId(v));
                let f = engine.clause(&home, [lit(1), lit(2)]).unwrap();
                let g = engine.clause(&home, [lit(1)]).unwrap();
                let e = engine.and_marginalizing_where(&f, &g, |_| true).unwrap();
                assert!(e.has_marginal_level());
                let mut sizes = QuerySizes::default();
                evidence_mass(&backend, &e, &w, &mut None, &mut sizes)
                    .unwrap()
                    .to_f64()
            })
        };
        let (projected, own) = (mass_on(4), mass_on(2));
        assert!((own - 0.25).abs() < 1e-12, "{own}");
        assert!(
            (projected - own).abs() < 1e-12,
            "{projected} on the projection"
        );
    }

    #[test]
    fn waiting_joins_keep_the_answers_through_stops() {
        // A join that may wait does where its result outgrows its operands
        // (operands of a pair or more, a cap of their pairs), so that the
        // walk's last join reassociates where its other operand is the
        // smallest; stopped on the work clock at every budget and resumed,
        // the answers are the walk's without waiting.
        let conditionals = "0.5::f(0). 0.5::f(1). 0.5::f(2). 0.5::f(3).
            0.5::f(4). 0.5::f(5). 0.5::f(6). 0.5::f(7).
            h0 :- f(0),f(1). h2 :- f(2),f(3). h4 :- f(4). h4 :- f(5). h6 :- f(6),f(7).
            g :- f(0),f(3). k :- f(1). k :- f(2).
            q :- h0,h6. evidence(g,false). evidence(k,true). evidence(h4,true).
            query(h0). query(h2). query(h4). query(h6). query(q). query(\\+q).";
        // Rings of facts, each atom of them true in some world where a
        // third of the facts are false, observed as it is there but every
        // `skip`th.
        let ring = |n: usize, skip: usize| {
            let world = |i: usize| !i.is_multiple_of(3);
            let mut ring = String::new();
            for i in 0..n {
                ring.push_str(&format!(
                    "{}::f({i}).\nquery(f({i})).\n",
                    0.2 + 0.6 * (i as f64) / (n as f64)
                ));
                ring.push_str(&format!(
                    "h({i}) :- f({i}),f({}).\nh({i}) :- f({}),f({}).\n",
                    (i + 1) % n,
                    (i + 2) % n,
                    (i + 5) % n
                ));
                let h =
                    (world(i) && world((i + 1) % n)) || (world((i + 2) % n) && world((i + 5) % n));
                if i % skip != skip - 1 {
                    ring.push_str(&format!("evidence(h({i}),{h}).\n"));
                }
            }
            ring
        };
        let rings: Vec<String> = [10, 14, 18, 22]
            .into_iter()
            .flat_map(|n| [3, 4].map(|skip| ring(n, skip)))
            .collect();
        let mut reassociated = 0;
        let conditionals_answers = vec![2.0 / 9.0, 2.0 / 9.0, 1.0, 0.25, 1.0 / 18.0, 17.0 / 18.0];
        for (source, expected) in std::iter::once((conditionals, Some(conditionals_answers)))
            .chain(rings.iter().map(|r| (r.as_str(), None)))
        {
            for indicators in [false, true] {
                let gp = if indicators {
                    crate::indicators::introduce(&ground(source)).unwrap()
                } else {
                    ground(source)
                };
                for strategy in [Kind::Closed, Kind::Families { search: false }] {
                    // The families layout lays out indicators, where atoms
                    // are read through them.
                    let (
                        crate::vtree::Layout {
                            vtree: tree, order, ..
                        },
                        _,
                    ) = match crate::vtree::build(
                        &gp,
                        &crate::ground::deps::Deps::of(&gp),
                        strategy,
                    ) {
                        Ok(layout) => layout,
                        Err(_) if strategy != Kind::Closed => continue,
                        Err(e) => panic!("{e}"),
                    };
                    let compile_it = || {
                        tree.context().run(|engine| {
                            compile(
                                &gp,
                                fact_variables(&gp, &order),
                                Formulation::Dual,
                                &TddBackend::new(engine, tree.clone()),
                                Projection::default(),
                            )
                            .unwrap()
                        })
                    };
                    let (fresh, _) = tree
                        .context()
                        .run(|engine| {
                            query_probabilities(
                                &gp,
                                &TddBackend::new(engine, tree.clone()),
                                &mut compile_it(),
                            )
                        })
                        .unwrap();
                    let fresh = fresh.unwrap();
                    // The fresh phase dropped the formulas it read last.
                    let mut compiled = compile_it();
                    let mut state = tree.context().run(|engine| {
                        QueryEvaluation::new(&gp, &TddBackend::new(engine, tree.clone()), &compiled)
                    });
                    state.walk.defer_from = 1;
                    state.walk.defer_growth = 1;
                    let mut budget = 1;
                    let answers = loop {
                        let result = tree.context().run(|engine| {
                            let limit = LimitConfig::none().with_stop_rules(
                                StopRules::default().with_unconditional(Some(StopAt::WorkUnits(
                                    engine.limits().work_units() + budget,
                                ))),
                            );
                            let _guard = engine.limits().scope(limit);
                            state.run(&gp, &TddBackend::new(engine, tree.clone()), &mut compiled)
                        });
                        match result {
                            Ok((answers, _)) => break answers.unwrap(),
                            Err(CompileError::Tdd(OperationError::Stopped)) => budget *= 2,
                            Err(e) => panic!("{e}"),
                        }
                        assert!(
                            budget < 1 << 24,
                            "a growing budget must eventually complete"
                        );
                    };
                    assert_eq!(state.walk.completed_joins, gp.evidence.len() - 1);
                    reassociated += state.walk.probe.reassociated;
                    assert_eq!(answers.len(), fresh.len());
                    for (i, (answer, fresh)) in answers.iter().zip(&fresh).enumerate() {
                        assert!(
                            (answer.probability - fresh.probability).abs() < 1e-12,
                            "{answer:?} {fresh:?} indicators {indicators} {strategy:?}"
                        );
                        if let Some(expected) = &expected {
                            assert!(
                                (answer.probability - expected[i]).abs() < 1e-12,
                                "{answer:?} indicators {indicators} {strategy:?}"
                            );
                        }
                    }
                }
            }
        }
        assert!(reassociated > 0, "no last join reassociated");
    }

    #[test]
    fn grouped_batches_given_up_or_refused_room_keep_the_answers() {
        // Two naive Bayes models, a and b, each with half its features
        // observed: on a right-linear vtree each observation is at a node of
        // its own, one above the other, and the factors put off along the
        // spine make batches of several groups; where the two models meet,
        // one model's result is the node's other item beside the batch of
        // the other. Hand computed from the program's rounded weights, the
        // same for both models: P(v1 | e) is proportional to 0.5 times the
        // product of the observed p_i, P(v2 | e) to 0.5 times that of the
        // q_i, and an unobserved feature's probability is
        // P(v1 | e) p_j + P(v2 | e) q_j.
        let k = 60;
        let weight = |x: f64| format!("{x:.4}").parse::<f64>().unwrap();
        let p = |i: usize| weight(0.1 + 0.8 * (i as f64 / k as f64));
        let q = |i: usize| weight(0.9 - 0.8 * (i as f64 / k as f64));
        let mut bayes = String::new();
        for m in ["a", "b"] {
            bayes.push_str(&format!("0.5::cls({m},v1); 0.5::cls({m},v2).\n"));
            for i in 1..=k {
                bayes.push_str(&format!(
                    "{}::obs({m},{i}) :- cls({m},v1).\n{}::obs({m},{i}) :- cls({m},v2).\n",
                    p(i),
                    q(i)
                ));
                bayes.push_str(&if i <= k / 2 {
                    format!("evidence(obs({m},{i}), true).\n")
                } else {
                    format!("query(obs({m},{i})).\n")
                });
            }
        }
        let (v1, v2) = (1..=k / 2).fold((0.5, 0.5), |(a, b), i| (a * p(i), b * q(i)));
        let (v1, v2) = (v1 / (v1 + v2), v2 / (v1 + v2));
        let bayes_answers: Vec<f64> = (k / 2 + 1..=k)
            .map(|j| v1 * p(j) + v2 * q(j))
            .cycle()
            .take(k)
            .collect();
        let (mut grouped, mut unbatched, mut ended_steps, mut refused) = (0, 0, 0, 0);
        for indicators in [false, true] {
            let gp = if indicators {
                crate::indicators::introduce(&ground(&bayes)).unwrap()
            } else {
                ground(&bayes)
            };
            for strategy in [Kind::Closed, Kind::Families { search: false }] {
                let (
                    crate::vtree::Layout {
                        vtree: tree, order, ..
                    },
                    _,
                ) = match crate::vtree::build(&gp, &crate::ground::deps::Deps::of(&gp), strategy) {
                    Ok(layout) => layout,
                    Err(_) if strategy != Kind::Closed => continue,
                    Err(e) => panic!("{e}"),
                };
                let compile_it = || {
                    tree.context().run(|engine| {
                        compile(
                            &gp,
                            fact_variables(&gp, &order),
                            Formulation::Dual,
                            &TddBackend::new(engine, tree.clone()),
                            Projection::default(),
                        )
                        .unwrap()
                    })
                };
                // Every batch given up at its first join, and then as the
                // walk caps them; each also with every third room the walk
                // asks for refused, as the allocator refuses it, and the
                // walk resumed after each refusal.
                for (capped, refuse) in [(true, false), (false, false), (true, true), (false, true)]
                {
                    // Each phase drops the formulas it read last.
                    let mut compiled = compile_it();
                    let mut state = tree.context().run(|engine| {
                        QueryEvaluation::new(&gp, &TddBackend::new(engine, tree.clone()), &compiled)
                    });
                    state.walk.probe.give_up_batches = capped;
                    state.walk.probe.refuse_rooms = refuse;
                    let (answers, _) = loop {
                        let result = tree.context().run(|engine| {
                            state.run(&gp, &TddBackend::new(engine, tree.clone()), &mut compiled)
                        });
                        match result {
                            Err(CompileError::Tdd(OperationError::OverBudget)) if refuse => {
                                assert!(state.walk.probe.rooms < 1 << 20, "a refused walk goes on");
                            }
                            result => break result.unwrap(),
                        }
                    };
                    let answers = answers.unwrap();
                    assert_eq!(answers.len(), bayes_answers.len());
                    for (answer, expected) in answers.iter().zip(&bayes_answers) {
                        assert!(
                            (answer.probability - expected).abs() < 1e-9,
                            "{answer:?} {expected} indicators {indicators} {strategy:?} \
                             {capped} {refuse}"
                        );
                    }
                    grouped += state.walk.probe.grouped;
                    unbatched += state.walk.probe.unbatched;
                    ended_steps += state.walk.probe.ended_steps;
                    refused += state.walk.probe.refused_unbatches;
                }
            }
        }
        assert!(grouped > 0, "no batch of several groups");
        assert!(unbatched > 0, "no batch given up");
        assert!(ended_steps > 0, "no batch given up ended a node's step");
        assert!(refused > 0, "no batch given up was refused room");
    }

    /// Data points x_j = m + e_j mod 2^n, a ripple-carry adder for each
    /// over a shared m and noise e_j of its own, each bit of each sum
    /// observed, as a program, the facts in the order m's bits most
    /// significant first, then each data point's noise, and P(m(i) | e) for
    /// each i. Hand computed: P(m = v | e) is proportional to P(m = v)
    /// times the product over j of P(e_j = x_j - v mod 2^n).
    fn data_points_on_a_mean(n: usize, xs: &[usize]) -> (GroundProgram, Vec<AtomId>, Vec<f64>) {
        let pm = |i: usize| 0.3 + 0.05 * i as f64;
        let pe = |j: usize, i: usize| 0.1 + 0.08 * ((7 * j + 3 * i) % 10) as f64;
        let mut source = String::new();
        for i in 0..n {
            source.push_str(&format!("{}::m({i}).\nquery(m({i})).\n", pm(i)));
        }
        for (j, &x) in xs.iter().enumerate() {
            for i in 0..n {
                source.push_str(&format!("{}::e({j},{i}).\n", pe(j, i)));
            }
            source.push_str(&format!(
                "s({j},0) :- m(0), \\+e({j},0).\ns({j},0) :- \\+m(0), e({j},0).\n\
                 c({j},1) :- m(0), e({j},0).\n"
            ));
            for i in 1..n {
                source.push_str(&format!(
                    "t({j},{i}) :- m({i}), \\+e({j},{i}).\nt({j},{i}) :- \\+m({i}), e({j},{i}).\n\
                     s({j},{i}) :- t({j},{i}), \\+c({j},{i}).\ns({j},{i}) :- \\+t({j},{i}), c({j},{i}).\n"
                ));
                if i + 1 < n {
                    let k = i + 1;
                    source.push_str(&format!(
                        "c({j},{k}) :- m({i}), e({j},{i}).\nc({j},{k}) :- m({i}), c({j},{i}).\n\
                         c({j},{k}) :- e({j},{i}), c({j},{i}).\n"
                    ));
                }
            }
            for i in 0..n {
                source.push_str(&format!("evidence(s({j},{i}), {}).\n", (x >> i) & 1 == 1));
            }
        }
        let weight = |v: usize, p: &dyn Fn(usize) -> f64| {
            (0..n)
                .map(|i| if (v >> i) & 1 == 1 { p(i) } else { 1.0 - p(i) })
                .product::<f64>()
        };
        let posterior: Vec<f64> = (0..1usize << n)
            .map(|v| {
                weight(v, &pm)
                    * xs.iter()
                        .enumerate()
                        .map(|(j, &x)| weight((x + (1 << n) - v) % (1 << n), &|i| pe(j, i)))
                        .product::<f64>()
            })
            .collect();
        let total: f64 = posterior.iter().sum();
        let expected: Vec<f64> = (0..n)
            .map(|i| {
                (0..1usize << n)
                    .filter(|v| (v >> i) & 1 == 1)
                    .map(|v| posterior[v])
                    .sum::<f64>()
                    / total
            })
            .collect();
        let gp = ground(&source);
        let name = |a: AtomId| gp.atoms()[a as usize].to_string();
        let mut order: Vec<AtomId> = gp.facts().map(|(a, _)| a).collect();
        // m's bits most significant first, then each data point's noise.
        order.sort_by_key(|&a| {
            let atom = name(a);
            let at = |k: usize| {
                atom[2..atom.len() - 1]
                    .split(',')
                    .nth(k)
                    .unwrap()
                    .parse::<i64>()
                    .unwrap()
            };
            match atom.starts_with("m(") {
                true => (-1, -at(0)),
                false => (at(0), at(1)),
            }
        });
        (gp, order, expected)
    }

    #[test]
    fn a_nodes_own_factors_meet_what_decides_them_below() {
        // The data points of `data_points_on_a_mean`. On a right-linear vtree with m's bits on top, most
        // significant first, and each data point's noise below, the
        // observations of bit i sit at m(i)'s node, one per data point,
        // and the child's result, the bits below, decides m's lower bits.
        // Conjoined among themselves first, the observations of different
        // data points read those bits without it, and their product holds
        // every combination of the data points' carries.
        let n = 6;
        let (gp, order, expected) = data_points_on_a_mean(n, &[37, 41, 29, 52, 44]);
        let vars: Vec<VarId> = (1..=order.len() as u32).map(VarId).collect();
        let tree = crate::vtree::home_root(tididi::Vtree::linear_from_order(&vars).unwrap());
        tree.context().run(|engine| {
            let backend = TddBackend::new(engine, tree.clone());
            let mut compiled = compile(
                &gp,
                fact_variables(&gp, &order),
                Formulation::Dual,
                &backend,
                Projection::default(),
            )
            .unwrap();
            let mut state = QueryEvaluation::new(&gp, &backend, &compiled);
            let (answers, sizes) = state.run(&gp, &backend, &mut compiled).unwrap();
            let answers = answers.unwrap();
            assert_eq!(answers.len(), n);
            for (answer, expected) in answers.iter().zip(&expected) {
                assert!(
                    (answer.probability - expected).abs() < 1e-9,
                    "{answer:?} {expected}"
                );
            }
            // The own factors went into the child's result one at a time, and
            // no formula of the walk outgrew the evidence; conjoined among
            // themselves first, the largest is eighteen times the evidence.
            assert!(
                state.walk.probe.unbatched > 0,
                "no node's own factors given up"
            );
            assert!(
                sizes.largest <= sizes.evidence,
                "largest {} evidence {}",
                sizes.largest,
                sizes.evidence
            );
        });
    }

    #[test]
    fn a_batch_is_grouped_by_part_where_its_factors_read_two_parts() {
        // The data points of `data_points_on_a_mean` on two vtrees with m's
        // bits a chain on top, most significant first. Below it each data
        // point's noise a right-linear tree of its own, and the data points
        // a balanced tree: the observations of a bit, one per data point,
        // are put off at m's node of that bit, and a batch of them reads
        // the five data points' parts, each grouped. On the right-linear
        // vtree the chain holds every leaf but the last, and what a batch
        // reads off the chain is that leaf, one part: the batches stay as
        // they were.
        let n = 6;
        let xs = [37, 41, 29, 52, 44];
        let (gp, order, expected) = data_points_on_a_mean(n, &xs);
        let vars: Vec<VarId> = (1..=order.len() as u32).map(VarId).collect();
        let linear = tididi::Vtree::linear_from_order(&vars).unwrap();
        let mut points: Vec<tididi::Vtree> = vars[n..]
            .chunks(n)
            .map(|point| tididi::Vtree::linear_from_order(point).unwrap())
            .collect();
        while points.len() > 1 {
            points = points
                .chunks(2)
                .map(|pair| match pair {
                    [a, b] => tididi::Vtree::join(a, b).unwrap(),
                    [a] => a.clone(),
                    _ => unreachable!(),
                })
                .collect();
        }
        let parted = vars[..n]
            .iter()
            .rev()
            .fold(points.pop().unwrap(), |below, &m| {
                tididi::Vtree::join(&tididi::Vtree::leaf(m), &below).unwrap()
            });
        for (tree, grouped) in [(linear, false), (parted, true)] {
            let tree = crate::vtree::home_root(tree);
            tree.context().run(|engine| {
                let backend = TddBackend::new(engine, tree.clone());
                let mut compiled = compile(
                    &gp,
                    fact_variables(&gp, &order),
                    Formulation::Dual,
                    &backend,
                    Projection::default(),
                )
                .unwrap();
                let mut state = QueryEvaluation::new(&gp, &backend, &compiled);
                let (answers, _) = state.run(&gp, &backend, &mut compiled).unwrap();
                let answers = answers.unwrap();
                assert_eq!(answers.len(), n);
                for (answer, expected) in answers.iter().zip(&expected) {
                    assert!(
                        (answer.probability - expected).abs() < 1e-9,
                        "{answer:?} {expected} grouped {grouped}"
                    );
                }
                assert_eq!(
                    state.walk.probe.by_part > 0,
                    grouped,
                    "{}",
                    state.walk.probe.by_part
                );
            });
        }
    }
}
