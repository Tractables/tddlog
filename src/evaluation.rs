//! A program's compile and query phase on one vtree ([`Evaluation`]),
//! which a run of one layout calls once and `auto` once per attempt of a
//! trial.

use crate::ground::{self, GroundProgram};
use crate::tp::{self, CompileStats, Projection};
use crate::vtree::Kind;
use crate::{QueryResult, eval, query};

/// What a finished query phase gives: the answers, `None` where the
/// evidence is inconsistent, and what the phase built.
pub(crate) type Answers = (Option<Vec<QueryResult>>, query::QuerySizes);

/// A program's compile and query phase on one vtree. A call that stops,
/// at the end of its turn or at the engine's limits, keeps what it built:
/// the components finished, or the evidence conjunctions and answers
/// completed, and the next call goes on from there. A run of one layout
/// makes one last call (`crate::solve`), `auto` one per attempt of a trial
/// (`src/auto/`), the last only for a trial left alone, which an error
/// retires. In the last call the last reads of the formulas in its compile
/// and its evidence walk take them rather than copying them, and it cannot
/// go on after an error.
#[derive(Default)]
pub(crate) struct Evaluation {
    /// The compile under way, between its start and its finish.
    pub(crate) compilation: Option<tp::Compilation>,
    pub(crate) compiled: Option<tp::Compiled>,
    query: Option<query::QueryEvaluation>,
    /// Seconds in the query phase, over every call.
    pub(crate) query_seconds: f64,
    /// Work units in the query phase, over every call since it last
    /// began ([`Self::walk_again`]), but for what settling spent within its
    /// budget ([`Self::settled_work`]): the work `auto` charges a trial's
    /// turns for it.
    pub(crate) query_work: u64,
    /// Where the query phase started over with a walk that puts nothing
    /// off ([`Self::walk_again`]): the refusal that stopped the walk
    /// before, and the work units it had spent.
    pub(crate) walked_again: Option<(String, u64)>,
    /// The part of `query_work` the evidence walk spent, once it has
    /// finished.
    walk_work: Option<u64>,
    /// Whether the compile records its components for a trace of the run
    /// ([`tp::CompileTrace`]).
    traced: bool,
}

impl Evaluation {
    /// An evaluation whose compile records its components for a trace of
    /// the run where `traced` ([`Self::take_trace`]).
    pub(crate) fn new(traced: bool) -> Self {
        Evaluation {
            traced,
            ..Evaluation::default()
        }
    }

    /// Whether the compile records its components for a trace.
    pub(crate) fn traced(&self) -> bool {
        self.traced
    }

    /// The finished compile's record for a trace, where it keeps one.
    pub(crate) fn take_trace(&mut self) -> Option<Box<tp::CompileTrace>> {
        self.compiled.as_mut().and_then(|c| c.trace.take())
    }

    /// Whether the compile has finished, and only the query phase is left.
    pub(crate) fn is_compiled(&self) -> bool {
        self.compiled.is_some()
    }

    /// The share of its phase finished, as the steps done and all of
    /// them: the compile's components, or the evidence walk's joins, or
    /// the queries ([`query::QueryEvaluation::progress`]). `None` before either
    /// has started.
    pub(crate) fn progress(&self) -> Option<(usize, usize)> {
        match (&self.compilation, &self.query) {
            (Some(c), _) => Some(c.progress()),
            (None, Some(q)) => Some(q.progress()),
            (None, None) => None,
        }
    }

    /// [`Self::progress`], but over the whole query phase: its walk's joins
    /// and its queries together ([`query::QueryEvaluation::steps`]).
    pub(crate) fn steps(&self) -> Option<(usize, usize)> {
        match (&self.compilation, &self.query) {
            (Some(c), _) => Some(c.progress()),
            (None, Some(q)) => Some(q.steps()),
            (None, None) => None,
        }
    }

    /// Whether the evidence walk has finished, and the answers are under way.
    pub(crate) fn answering(&self) -> bool {
        self.walk_work.is_some()
    }

    /// The work of the query phase's part under way ([`Self::progress`]):
    /// the evidence walk's, then the answers'.
    pub(crate) fn part_work(&self) -> u64 {
        self.query_work - self.walk_work.unwrap_or(0)
    }

    /// Whether half of the work of the components the compile's last run
    /// finished went to a few of their rules
    /// ([`tp::Compilation::lumped`]); false once it has finished.
    pub(crate) fn lumped(&self) -> bool {
        self.compilation
            .as_ref()
            .is_some_and(tp::Compilation::lumped)
    }

    /// [`tp::Compilation::lump_share`]; 1 once the compile has finished.
    pub(crate) fn lump_share(&self) -> f64 {
        self.compilation
            .as_ref()
            .map_or(1.0, tp::Compilation::lump_share)
    }

    /// [`tp::Compilation::costliest`]; 0 once the compile has finished.
    pub(crate) fn costliest(&self) -> u64 {
        self.compilation
            .as_ref()
            .map_or(0, tp::Compilation::costliest)
    }

    /// The work units that settling the names of `decision` has spent
    /// within its budget, over every call, which no turn is charged for (`tp::settle`, `Settled::free`).
    pub(crate) fn settled_work(&self) -> u64 {
        self.compiled
            .as_ref()
            .map_or(0, |c| c.for_queries.settled.free(c.stats.work_units))
    }

    /// `P(e)` of `gp`, whose query phase has answered
    /// ([`crate::Run::evidence_probability`]): one where the evidence is
    /// the query the program asked ([`GroundProgram::observed_query`]),
    /// since the program observed nothing.
    pub(crate) fn evidence_probability(&self, gp: &GroundProgram) -> Option<eval::Count> {
        if gp.observed_query.is_some() {
            return Some(eval::Count::ONE);
        }
        self.observed_probability(gp)
    }

    /// The probability of `gp`'s evidence, whose query phase has answered:
    /// the count of its formula times what the grounder took out
    /// ([`GroundProgram::weight`]); `None` where the grounder dropped
    /// observations ([`GroundOptions::detach`](crate::GroundOptions)).
    fn observed_probability(&self, gp: &GroundProgram) -> Option<eval::Count> {
        let mass = self
            .query
            .as_ref()
            .expect("the query phase has answered")
            .evidence_mass();
        (gp.stats.detached == 0).then(|| (gp.weight * mass).normalized())
    }

    /// Compile `gp`, whose rules by head and components are `deps`, its
    /// facts' variables in `order`, on `backend` under `kind`'s
    /// formulation and projection ([`Kind::formulation`],
    /// [`Kind::projection`] of `projection`), then answer its queries, each
    /// phase going on from where the last call stopped. `last` says whether
    /// the call is the last ([`tp::Compilation::run`]), and `horizon` where
    /// the compile stops on its projected finish ([`tp::Horizon`]). A
    /// dynamic layout searches first at `first_pairs` live pairs; the vtree
    /// the search reached is `backend`'s, and the next call must build on
    /// it.
    pub(crate) fn run(
        &mut self,
        (gp, deps, order): (&GroundProgram, &ground::deps::Deps, &[ground::AtomId]),
        backend: &tp::TddBackend,
        (kind, projection): (Kind, Projection),
        first_pairs: usize,
        last: bool,
        horizon: Option<tp::Horizon>,
    ) -> Result<Answers, tp::CompileError> {
        if self.compiled.is_none() {
            if self.compilation.is_none() {
                let var_of = tp::fact_variables(gp, order);
                let compilation = tp::Compilation::new(
                    gp,
                    deps,
                    var_of,
                    kind.formulation(),
                    backend,
                    kind.projection(projection),
                )?;
                let compilation = if self.traced {
                    compilation.traced()
                } else {
                    compilation
                };
                self.compilation = Some(if kind.is_dynamic() {
                    compilation.dynamic(first_pairs)
                } else {
                    compilation
                });
            }
            let compiling = self.compilation.as_mut().unwrap();
            compiling.horizon = horizon;
            compiling.run(gp, backend, last)?;
            self.compiled = Some(compiling.finish(backend)?);
            self.compilation = None;
        }
        let start = std::time::Instant::now();
        let work = backend.work_units();
        let settled = self.settled_work();
        // The work and the settling of the phase since it began, in this
        // call.
        let mut began = (work, settled);
        let since = |e: &Self, (work, settled): (u64, u64)| {
            (backend.work_units() - work).saturating_sub(e.settled_work() - settled)
        };
        let mut result = self.query_phase(gp, backend, last, settled);
        // A walk refused memory or an index, or outpaced by a join, starts
        // over within the call, once, putting nothing off: the call goes on,
        // within its turn, as if that walk had not begun.
        let refusal = match &result {
            Err(tp::CompileError::Tdd(
                e @ (tididi::OperationError::OverBudget | tididi::OperationError::IndexOverflow),
            )) => Some(e.to_string()),
            Err(e @ tp::CompileError::Outpaced { .. }) => Some(e.to_string()),
            _ => None,
        };
        if let Some(refusal) = refusal {
            let dropped = self.query_work + since(self, began);
            if self.walk_again(refusal, dropped) {
                began = (backend.work_units(), self.settled_work());
                result = self.query_phase(gp, backend, last, settled);
            }
        }
        self.query_seconds += start.elapsed().as_secs_f64();
        if self.walk_work.is_none()
            && let Some(at) = self
                .query
                .as_ref()
                .and_then(query::QueryEvaluation::walked_at)
        {
            let walked = (at - began.0).saturating_sub(self.settled_work() - began.1);
            self.walk_work = Some(self.query_work + walked);
        }
        self.query_work += since(self, began);
        let (results, mut sizes) = result?;
        // Short of the last call the phase may stop and go on in a later
        // call, and its work units are not added up across calls.
        if last {
            sizes.work_units = backend.work_units() - work;
        }
        // The query the evidence asks is answered by its probability, zero
        // where the evidence is inconsistent.
        let results = match &gp.observed_query {
            None => results,
            Some((atom, positive)) => {
                let p = self
                    .observed_probability(gp)
                    .expect("an observed query's evidence is not dropped");
                Some(vec![QueryResult {
                    atom: atom.clone(),
                    positive: *positive,
                    probability: p.to_f64().clamp(0.0, 1.0),
                    count: p,
                }])
            }
        };
        Ok((results, sizes))
    }

    /// The query phase of [`Self::run`], its compile finished, from where
    /// the last call left it. The layout's names are settled once, in the
    /// phase's work (`tp::settle`), and the run's stop moves later by what
    /// settling spent within its budget, `settled` before the call, which
    /// `auto` does not charge to the trial's turn.
    fn query_phase(
        &mut self,
        gp: &GroundProgram,
        backend: &tp::TddBackend,
        last: bool,
        settled: u64,
    ) -> Result<Answers, tp::CompileError> {
        if self.query.is_none() {
            tp::settle(gp, backend, self.compiled.as_mut().unwrap())?;
            backend.kept();
        }
        let _later = backend.stop_later(self.settled_work() - settled);
        let compiled = self.compiled.as_mut().unwrap();
        let query = self.query.get_or_insert_with(|| {
            let query = query::QueryEvaluation::new(gp, backend, compiled);
            if self.walked_again.is_some() {
                query.putting_nothing_off()
            } else {
                query
            }
        });
        if last {
            query.take_last_reads(compiled);
        }
        query.run(gp, backend, compiled)
    }

    /// Starts the query phase over, once, with an evidence walk that puts
    /// nothing off, where its walk sums out, has put items off and holds
    /// no formula taken from the compile (`query::walk`'s module doc):
    /// [`Self::run`] does so where the walk, having spent `dropped` units,
    /// was refused memory or outgrew an index, or one of its joins outpaced
    /// it (`CompileError::Outpaced`), `refusal`. What the walk built is
    /// dropped. Whether it did.
    fn walk_again(&mut self, refusal: String, dropped: u64) -> bool {
        if !self.query.as_ref().is_some_and(|q| q.walks_again()) {
            return false;
        }
        self.query = None;
        self.query_work = 0;
        self.walk_work = None;
        self.walked_again = Some((refusal, dropped));
        true
    }

    /// The finished compile's statistics.
    pub(crate) fn into_stats(self) -> CompileStats {
        self.compiled.expect("the compile finished").stats
    }
}

#[cfg(test)]
mod tests {
    use super::Evaluation;
    use crate::GroundOptions;
    use crate::tp::{CompileError, Projection, TddBackend};
    use crate::vtree::Kind;
    use tididi::OperationError;

    #[test]
    fn a_summing_walk_starts_over_putting_nothing_off() {
        // Two naive Bayes models of 40 features, each with its first half
        // observed and no query, so that only P(e) is wanted and the walk
        // sums out. On `closed`'s right-linear layout it puts observations
        // along the spine off. Stopped at the end of a turn once it has, as a
        // refusal of memory or of an index stops it ([`Evaluation::run`]),
        // it starts over putting nothing off, once, and answers the same
        // P(e), hand computed from the program's rounded weights: each
        // model's P(e) is 0.5 times the product of the observed p_i plus
        // 0.5 times that of the q_i, and the models are independent.
        let k = 40;
        let weight = |x: f64| format!("{x:.4}").parse::<f64>().unwrap();
        let p = |i: usize| weight(0.1 + 0.8 * (i as f64 / k as f64));
        let q = |i: usize| weight(0.9 - 0.8 * (i as f64 / k as f64));
        let mut bayes = String::new();
        for m in ["a", "b"] {
            bayes.push_str(&format!("0.5::cls({m},v1); 0.5::cls({m},v2).\n"));
            for i in 1..=k / 2 {
                bayes.push_str(&format!(
                    "{}::obs({m},{i}) :- cls({m},v1).\n{}::obs({m},{i}) :- cls({m},v2).\n",
                    p(i),
                    q(i)
                ));
                bayes.push_str(&format!("evidence(obs({m},{i}), true).\n"));
            }
        }
        let (v1, v2) = (1..=k / 2).fold((0.5, 0.5), |(a, b), i| (a * p(i), b * q(i)));
        let want = 2.0 * (v1 + v2).log10();
        let options = GroundOptions {
            detach: false,
            ..GroundOptions::default()
        };
        let gp = crate::ground::ground(&crate::syntax::parse_program(&bayes).unwrap(), &options)
            .unwrap();
        let deps = crate::ground::deps::Deps::of(&gp);
        let (layout, _) = crate::vtree::build(&gp, &deps, Kind::Closed).unwrap();
        let tree = layout.vtree.clone();
        let mut evaluation = Evaluation::default();
        // A call in a turn of `turn` work units, or the last call.
        let run = |evaluation: &mut Evaluation, turn: Option<u64>| {
            tree.context().run(|engine| {
                let backend = TddBackend::new(engine, tree.clone());
                if let Some(turn) = turn {
                    backend.end_turn_at(backend.work_units() + turn);
                }
                evaluation
                    .run(
                        (&gp, &deps, &layout.order),
                        &backend,
                        (Kind::Closed, Projection::default()),
                        1,
                        turn.is_none(),
                        None,
                    )
                    .map(|_| ())
            })
        };
        let mut turns = 0;
        loop {
            match run(&mut evaluation, Some(16)) {
                Err(CompileError::Tdd(OperationError::Stopped)) => {}
                other => panic!("after {turns} turns of 16 units: {other:?}"),
            }
            if evaluation.walk_again(OperationError::OverBudget.to_string(), 0) {
                break;
            }
            turns += 1;
        }
        run(&mut evaluation, None).unwrap();
        assert!(
            !evaluation.walk_again(OperationError::OverBudget.to_string(), 0),
            "the walk put items off again"
        );
        let got = evaluation
            .evidence_probability(&gp)
            .expect("nothing detached")
            .log10();
        assert!((got - want).abs() < 1e-9, "log10 P(e) {got} against {want}");
    }

    #[test]
    fn the_walk_and_the_answers_are_measured_apart() {
        // A naive Bayes model of 12 features, the first 8 observed, its
        // class and the other 4 queried, run in turns of 16 units: the
        // phase's steps are the walk's joins until the walk has finished,
        // then the 5 answers, and its work is the walk's, then the answers'.
        let mut bayes = String::from("0.5::cls(v1); 0.5::cls(v2).\nquery(cls(v1)).\n");
        for i in 1..=12 {
            let p = 0.1 + 0.06 * i as f64;
            bayes.push_str(&format!(
                "{p:.2}::obs({i}) :- cls(v1).\n{:.2}::obs({i}) :- cls(v2).\n",
                1.0 - p
            ));
            bayes.push_str(&if i <= 8 {
                format!("evidence(obs({i}), true).\n")
            } else {
                format!("query(obs({i})).\n")
            });
        }
        let gp = crate::ground::ground(
            &crate::syntax::parse_program(&bayes).unwrap(),
            &GroundOptions::default(),
        )
        .unwrap();
        let deps = crate::ground::deps::Deps::of(&gp);
        let (layout, _) = crate::vtree::build(&gp, &deps, Kind::Closed).unwrap();
        let tree = layout.vtree.clone();
        let mut evaluation = Evaluation::default();
        let mut joins = None;
        let finished = loop {
            let result = tree.context().run(|engine| {
                let backend = TddBackend::new(engine, tree.clone());
                backend.end_turn_at(backend.work_units() + 16);
                evaluation
                    .run(
                        (&gp, &deps, &layout.order),
                        &backend,
                        (Kind::Closed, Projection::default()),
                        1,
                        false,
                        None,
                    )
                    .map(|_| ())
            });
            if evaluation.is_compiled() && !evaluation.answering() {
                let (_, all) = evaluation.progress().unwrap();
                assert_eq!(*joins.get_or_insert(all), all);
                assert_eq!(evaluation.part_work(), evaluation.query_work);
            }
            match result {
                Err(CompileError::Tdd(OperationError::Stopped)) => {}
                other => break other,
            }
        };
        finished.unwrap();
        assert!(joins.is_some_and(|j| j > 0), "no turn ended in the walk");
        assert!(evaluation.answering());
        assert_eq!(evaluation.progress().map(|(_, all)| all), Some(5));
        assert!(evaluation.part_work() < evaluation.query_work);
    }
}
