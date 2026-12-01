//! A trial of `auto`: a layout, the program it compiles, its layout once
//! built, and what its attempts have built and spent.

use std::sync::Arc;

use crate::evaluation::Evaluation;
use crate::ground::GroundProgram;
use crate::ground::deps::Deps;
use crate::vtree::{self, Kind};

use super::policy::PROJECTED_DOUBLINGS;

/// The share of its phase left within which a trial cut short is
/// projected to finish in its next turn ([`Trial::projected`]).
pub(super) const NEAR_FINISHED: f64 = 1.0 / 128.0;

/// The least share of its target, as one over this, that the target of a
/// trial left at the start of its query phase ([`Trial::target_floor`])
/// leaves its next turn: the compile's last component ran past the turn's
/// end, and the doubling past what it spent may leave a turn that
/// measures nothing. nodice_coupon2-10-obs's `program:fanin` finished its
/// compile at 2.07 M units in its first turn of 2^20, was raised to 2^21,
/// 27 K units ahead, had its first answer stopped at twice that, and
/// waited while `families:0` took three turns of 8.7 M units; on main,
/// whose compile stopped short of its end, it answers in its next
/// attempt, of 2.2 M.
pub(super) const MIN_TURN_SHARE: u64 = 8;

/// The least share of its phase's steps finished at which a trial
/// projected to finish before its target is ranked at its projection
/// ([`Trial::key`]): over less, the pace measures less of the phase than
/// is left. arith_caesar_medium's `program:fanin`, cut once at 37% of its
/// query steps at 2^25.6 units and projected at 2^26.0, so ranked took a
/// turn of 0.42 G units at its raised target of 2^28, was cut again, and
/// `program` answered after it (2.6 times the instructions); `families:0`
/// on rl_caesar_2000 was at 77%, and the trials that gain on bb_pi_w16 and
/// bb_spacex_w13 at 99% and 92%.
pub(super) const RANKED_SHARE: f64 = 0.5;

/// The least share of the rules a compile's lumped attempt finished that
/// its costliest components, half of the work of those it finished, hold
/// for the attempt to keep the projection of the last attempt that was not
/// lumped ([`Trial::keeps_projection`]). nodice_water's `program:fanin`,
/// lumped at 2^24 units with 7 of its 41 rules (17%) in that half and
/// projected at 2^27.45 at 2^23, took the turn from `program`, lumped and
/// projected at 2^37.5, and answered in 0.82 times the instructions;
/// arith_triangle_large's, lumped at 2^26 with 2 of 22 (9%) and projected
/// at 2^27.08, took the turn from `families:0` and answered in 0.48. Below
/// it the kept projection gave turns to compiles that did not finish in
/// them: `program` at 0.2% to 2.6% on bb_trueskill_w10 (2.43 times the
/// instructions), bb_addFun_max_w17 (2.24), bb_addFun_sum_w17 (1.41) and
/// `program:fanin` on bb_spacex_w13 (1.61).
pub(super) const KEPT_SHARE: f64 = 0.08;

/// The least pace, over the doublings since the projection it keeps, as a
/// share of the pace that projection counted, of a lumped compile that
/// keeps it ([`Trial::keeps_projection`]). bb_trueskill_w10's `closed`,
/// lumped at 2^30 units with 2 of its 18 rules in its costliest half, went
/// from 71.2% to 71.7% of its rules over the doubling where its projection
/// counted 59 times that pace, and its kept projection gave it a turn of
/// 2^31 units that did not finish (1.16 times the instructions);
/// arith_triangle_large's `program:fanin` kept 19% of its pace.
pub(super) const KEPT_PACE: f64 = 0.1;

/// The race's earliest projected finish ([`Trial::ahead`]): the least
/// [`Trial::finish`] of the trials not disabled that have spent work, or
/// none (negative infinity) before any has. An untried trial's finish is
/// its first target plus [`PROJECTED_DOUBLINGS`], a convention, and
/// `families:0`'s first target is weighted: on arith_gcd_small, untried at
/// 2^28 units while `program`, `program:fanin` and `closed` took turns at
/// 2^24 to 2^27, it held the earliest at 2^31, every one of them,
/// projected at 2^42.6 to 2^105, counted the most, and they took equal
/// shares until `families:0` answered in 1.2 G units; counted from
/// `program`'s projection, `program` took the turns and answered at 2^29.6
/// (0.50 times the instructions). zeroone_w1_w18 (0.73) and
/// zeroone_w1_w20 (0.81) likewise.
pub(super) fn earliest(trials: &[Trial]) -> f64 {
    let tried = trials.iter().filter(|t| !t.disabled && t.spent > 0);
    tried
        .map(Trial::finish)
        .reduce(f64::min)
        .unwrap_or(f64::NEG_INFINITY)
}

/// The trial that takes the next attempt, in a race whose earliest finish
/// is `earliest`: one cut near its finish and not yet rushed
/// ([`Trial::rushes`]); then the one projected to finish first, by its
/// target, the doublings it counts past it or `earliest` and its weight
/// ([`Trial::key`]); then the one of least [`Trial::doubt`]. Targets that
/// double from the first stay on one grid, so ties are common. Within the
/// tied trials the one further through its phase ([`Trial::tie_share`])
/// goes first, then the first in the candidates' order. On bb_zeroone_w1_w18
/// `closed`, lumped at 21% of its compile, and `program:fanin`, projected
/// at 2^63.3 at 7% of its own, tied at 2^24 units; in order, fanin was
/// projected near after its turn, led, and answered after a query of 4.6 G
/// instructions, where `closed` answers in two turns more (2.4 times the
/// instructions).
///
/// Of the tied compiles lumped at their last attempts ([`Trial::lumped`]),
/// only the one whose costliest component grew least over its last attempt
/// ([`Trial::growth`]) is weighed by its share, or the first in order where
/// one of them has no growth: each share counts the cheap components beside
/// the costly ones its pace stalls on, while a lumped compile's share
/// against a compile not lumped kept bb_zeroone_w1_w18's gain above. On
/// bb_trueskill_w10 `closed`, lumped at 72% of its compile, went before
/// `program`, lumped at 46%, at 2^31 units, took a turn of 1.25 G units and
/// was stopped before `program` answered (1.16 times the instructions);
/// their costliest components grew 1.83 and 1.19 doublings per doubling.
/// bb_trueskill_w8's `program:fanin`, at 68% and 1.75, likewise went before
/// `program`, at 45% and 1.03, at 2^27 (1.73 times). By growth,
/// arith_triangle_medium's `program:fanin`, at 67% and 0.87, goes before
/// `program`, at 30% and 1.57, which by the order spent 19 M units more,
/// and bb_tug_of_war_w16's `program:fanin`, at 40% and 0.58, before
/// `program`, at 38% and 1.46. The work per rule of the costly components
/// ranks the first three so and tug_of_war's the other way. The rule is on
/// the tied set: by pairs, with no share between two lumped compiles, it
/// is intransitive (arith_triangle_large's `program` and `program:fanin`,
/// lumped, tied at 2^29 with `families:0`, not lumped).
pub(super) fn next(earliest: f64, trials: &[Trial]) -> Option<usize> {
    let rank = |i: &usize, j: &usize| {
        let (a, b) = (&trials[*i], &trials[*j]);
        (b.rushes().cmp(&a.rushes()))
            .then(a.key(earliest).total_cmp(&b.key(earliest)))
            .then(a.doubt(earliest).total_cmp(&b.doubt(earliest)))
    };
    let live = || (0..trials.len()).filter(|&i| !trials[i].disabled);
    let first = live().min_by(rank)?;
    let tied = live().filter(|i| rank(i, &first).is_eq());
    let lumped = tied.clone().filter(|&i| trials[i].lumped);
    let growths: Option<Vec<(usize, f64)>> = lumped
        .clone()
        .map(|i| Some((i, trials[i].growth()?)))
        .collect();
    let weighed = match growths {
        Some(g) => g
            .into_iter()
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i),
        None => lumped.clone().next(),
    };
    tied.filter(|&i| !trials[i].lumped || Some(i) == weighed)
        .min_by(|&i, &j| trials[j].tie_share().total_cmp(&trials[i].tie_share()))
}

pub(super) struct Trial {
    pub(super) kind: Kind,
    pub(super) ground: Option<Arc<GroundProgram>>,
    /// The rules by head and components of `ground` ([`Deps`]), worked out
    /// for its first layout, and shared by the trials of its rewrite,
    /// their layouts and their compiles.
    pub(super) deps: Option<Arc<Deps>>,
    pub(super) built: Option<vtree::Layout>,
    /// What its layout is estimated to hold ([`vtree::build`]).
    pub(super) estimate: Option<vtree::Estimate>,
    /// The home its last attempt ended on ([`tp::TddBackend::resume`]).
    pub(super) kept: Option<tididi::vtree::Home>,
    /// Its share of the work beside the other trials ([`super::policy::weight`]).
    pub(super) weight: u64,
    /// The work it may have spent by the end of its next turn.
    pub(super) target: u64,
    /// The engine work its attempts have spent, and its last attempt.
    pub(super) spent: u64,
    pub(super) last_work: u64,
    /// The part of `spent` charged for a step a turn ended before, which
    /// no attempt has made yet (`tp::TddBackend::pause_before`).
    pub(super) ahead: u64,
    /// The work its last attempt spent since its phase last kept a step
    /// ([`tp::TddBackend::lost`]), and [`Self::cut`]: what a stop then
    /// lost.
    pub(super) lost: u64,
    /// What its last attempt's turn's end charged for the step it cut
    /// short, up to the run's stop (`tp::TddBackend::cut_rest`), 0 where
    /// it cut none.
    pub(super) cut: u64,
    /// What those charges came to in its query phase since the phase
    /// began: part of `spent`, though the phase spent no work on it.
    pub(super) charged: u64,
    /// Whether its last attempt's turn's end cut a step short
    /// (`tp::TddBackend::cut_short`), after an attempt that lost none, on
    /// a step whose work does not dwarf its phase's ([`Self::record_cut`]).
    pub(super) cut_once: bool,
    /// Its target and the share of its phase finished after the last
    /// attempt at that target that left it in that phase
    /// ([`Self::projected`]).
    pub(super) progress: Vec<(u64, f64)>,
    /// The steps of its phase left after its last recorded attempt, and
    /// the share of its phase's steps finished, the query phase's joins and
    /// answers together ([`Self::near_finished`]).
    pub(super) left: usize,
    pub(super) share: f64,
    /// Whether `progress` measures its query phase, and whether it
    /// measures the answers, the evidence walk finished.
    pub(super) querying: bool,
    pub(super) answering: bool,
    /// Whether its last attempt was a compile's run half of whose work went
    /// to components holding few of the rules it finished
    /// ([`Self::projected`]).
    pub(super) lumped: bool,
    /// Whether its last attempt's compile stopped between components,
    /// projected past its horizon ([`super::policy::horizon`]).
    pub(super) stopped_projected: bool,
    /// The projection after its last attempt that was not lumped, with the
    /// doublings of that attempt's target and its share, and whether its
    /// last attempt, lumped, keeps it ([`Self::keeps_projection`]).
    pub(super) unlumped: Option<(f64, f64, f64)>,
    pub(super) kept_projection: bool,
    /// What it had spent, and the work of the costliest component its
    /// compile had finished ([`Evaluation::costliest`]), after the
    /// attempt before its last and after its last ([`Self::growth`]).
    pub(super) costliest: [(u64, u64); 2],
    pub(super) evaluation: Evaluation,
    pub(super) disabled: bool,
    /// Whether it has taken an attempt ahead of every trial
    /// ([`Self::rushes`]).
    pub(super) rushed: bool,
}

impl Trial {
    pub(super) fn new(kind: Kind) -> Self {
        Self {
            kind,
            ground: None,
            deps: None,
            built: None,
            estimate: None,
            kept: None,
            weight: 1,
            target: 0,
            spent: 0,
            last_work: 0,
            ahead: 0,
            lost: 0,
            cut: 0,
            charged: 0,
            cut_once: false,
            progress: Vec::new(),
            left: 0,
            share: 0.0,
            querying: false,
            answering: false,
            lumped: false,
            stopped_projected: false,
            unlumped: None,
            kept_projection: false,
            costliest: [(0, 0); 2],
            evaluation: Evaluation::default(),
            disabled: false,
            rushed: false,
        }
    }

    /// Whether its layout may have added copies to its rewrite: a `td`
    /// trial's separator copies, or a `program` or `decision` trial's
    /// names, which give its rewrite indicators.
    pub(super) fn copied(&self) -> bool {
        self.built.is_some()
            && match self.kind {
                Kind::Td => true,
                Kind::Program { .. } | Kind::Decision => {
                    self.ground.as_ref().is_some_and(|g| !g.encoding.is_empty())
                }
                _ => false,
            }
    }

    /// Takes its weight away, once it has spent its bet on its layout's estimate
    /// ([`super::policy::spent_bet`]). A trial whose attempt the
    /// bet paused at a step it kept ([`Self::lost`] 0) resumes at its
    /// level, its target over its weight and past what it has spent; one
    /// whose operation the guard cut short, an operation that outgrew the
    /// whole bet, has nothing to resume and keeps its target, its weighted
    /// turn counted as spent. One whose step the turn's end cut short
    /// ([`Self::cut_once`]) resumes at its level too, at no less than
    /// [`Self::target_floor`]: dog_pedigree's `families:0`, cut in its
    /// first turn of 1.8 M units, otherwise kept a target of 2^32 under a
    /// projection of 2^22.1, and `closed` and `td` took 3.8 G units and
    /// 9.8 GB of turns before it answered in 68 M.
    pub(super) fn lose_weight(&mut self) {
        if self.lost == 0 || self.cut_once {
            self.target /= self.weight.max(1);
            let floor = self.target_floor();
            while self.target < floor {
                self.target = self.target.max(1).saturating_mul(2);
            }
        }
        self.weight = 1;
    }

    /// Records its last attempt's loss ([`Self::lost`], [`Self::cut`],
    /// [`Self::charged`]) and whether that attempt was cut once
    /// ([`Self::cut_once`]): `cut` is what the turn's end charged for a
    /// step it cut short, `None` where it cut none, and `step` the work
    /// that step spent. A cut after an attempt that lost a step is not once,
    /// whether or not the attempt kept steps before it: clickGraph_w10's
    /// `families:0`, cut once at 2^20 units, kept 21 steps in its next turn
    /// and was cut again, and, kept projected at 2^24.6, spent 52.8 M units
    /// on one step where `program:fanin` finishes in 7.3 M; arith_book's,
    /// cut in three turns in a row, reached 2218 of 2229 steps in a fourth
    /// of 0.66 G units and was refused memory. A step that spent more than
    /// 2^[`PROJECTED_DOUBLINGS`] times the work its query phase kept is not
    /// cut once either: the pace of that phase says nothing of it. Dice's
    /// counter, ground and printed, cut on a join of 174 M units after 37
    /// steps of 50 K in all, was otherwise projected at 2^29.2, took a turn
    /// of 0.94 G units, was cut again at that join and refused memory
    /// (16 GB without a budget) where `closed` answers in 23 K;
    /// `families:0` on dog_pedigree, at 2.9 times, and `program:fanin` on
    /// conjugate_gaussians_w21, at 0.15, are cut once. The step's size
    /// leaves out `past`, what it ran past the turn's end before the run's
    /// stop (`TddBackend::stopped_past_turn`).
    pub(super) fn record_cut(&mut self, cut: Option<u64>, step: u64, past: u64) {
        let phase = self.evaluation.query_work.saturating_sub(step);
        self.cut_once = cut.is_some()
            && self.lost == 0
            && step.saturating_sub(past) as f64 <= phase as f64 * PROJECTED_DOUBLINGS.exp2();
        let cut = cut.unwrap_or(0);
        self.lost = step.saturating_add(cut);
        self.cut = cut;
        self.charged = self.charged.saturating_add(cut);
    }

    /// The least target past its last attempt: past what it has spent, or,
    /// where the attempt cut a step short ([`Self::lost`]), twice what it
    /// will have spent once it has done that step again.
    ///
    /// For a cut once ([`Self::cut_once`]), without the charge up to the
    /// run's stop ([`Self::cut`]), which both `spent` and the loss hold,
    /// though no work was spent on it: pluck_string_editing's
    /// `families:0`, cut in its first query turn of 2^20 units on a step of
    /// 0.13 M with 1.0 M charged, was raised to 2^23, took a turn of 15.3 M
    /// units, lost a step of 12.6 M, and `program:fanin` then answered in
    /// 1.2 M; raised to 2^22, it waits (0.42 times the instructions;
    /// bb_clinicalTrial1_w10 0.86).
    pub(super) fn target_floor(&self) -> u64 {
        if self.lost > 0 {
            let charge = if self.cut_once { self.cut } else { 0 };
            self.spent
                .saturating_sub(charge)
                .saturating_add(self.lost - charge)
                .saturating_mul(2)
        } else if self.unbegun() {
            self.spent
                .saturating_add(self.spent / (MIN_TURN_SHARE - 1))
                .saturating_add(1)
        } else {
            self.spent.saturating_add(1)
        }
    }

    /// Whether its last attempt left it in its query phase before the
    /// walk's first step, on no work of the phase ([`MIN_TURN_SHARE`]).
    fn unbegun(&self) -> bool {
        self.querying
            && !self.answering
            && self.share == 0.0
            && self.began() >= self.spent.saturating_sub(self.charged)
    }

    /// Records the share of its phase finished after an attempt that did
    /// not finish it ([`Evaluation::progress`]), at the attempt's target,
    /// in place of an earlier record at that target. The first in its query
    /// phase drops those of its compile, and the first of its answers those
    /// of its evidence walk and the walk's charges: each is projected from
    /// where it began ([`Self::began`]). The walk's joins and the answers
    /// are measured apart, because one costs nothing like the other:
    /// noisyor240_360's `td`, at 352 of its walk's 359 joins after its
    /// first turn of 2^28 units and 60 M units short of its finish, counted
    /// 240 answers that cost nothing as steps of its phase, was projected
    /// at 2^38.5, and waited while `dynamic:minfill` and `closed` took a
    /// turn each.
    pub(super) fn record_progress(&mut self) {
        self.lumped = self.evaluation.lumped();
        let costliest = (self.spent, self.evaluation.costliest());
        if self.costliest[1].0 < self.spent {
            self.costliest = [self.costliest[1], costliest];
        }
        if self.evaluation.answering() && !self.answering {
            self.answering = true;
            self.progress.clear();
            self.charged = 0;
        }
        self.record(self.evaluation.is_compiled(), self.evaluation.progress());
        if let Some((done, all)) = self.evaluation.steps().filter(|&(_, all)| all > 0) {
            self.share = done as f64 / all as f64;
        }
        if self.lumped {
            self.kept_projection = self.keeps_projection(self.evaluation.lump_share());
        } else {
            let target = (self.target.max(1) as f64).log2();
            self.unlumped = self.projected().map(|p| (p, target, self.share));
        }
    }

    /// Whether a lumped attempt at its target, the costliest half of whose
    /// work held `lump_share` of the rules it finished, keeps the
    /// projection of the last attempt that was not lumped: at least
    /// [`KEPT_SHARE`], and its share has kept [`KEPT_PACE`] of the pace that
    /// projection counted.
    pub(super) fn keeps_projection(&self, lump_share: f64) -> bool {
        let target = (self.target.max(1) as f64).log2();
        lump_share >= KEPT_SHARE
            && self.unlumped.is_some_and(|(p, at, done)| {
                target > at
                    && (self.share - done) * (p - at) >= KEPT_PACE * (1.0 - done) * (target - at)
            })
    }

    /// [`Self::record_progress`] after an attempt that left the trial with
    /// its compile finished or not, and `progress` of its phase.
    pub(super) fn record(&mut self, compiled: bool, progress: Option<(usize, usize)>) {
        if compiled && !self.querying {
            self.querying = true;
            self.progress.clear();
        }
        if let Some((done, all)) = progress
            && all > 0
        {
            if self.progress.last().is_some_and(|&(t, _)| t == self.target) {
                self.progress.pop();
            }
            self.progress.push((self.target, done as f64 / all as f64));
            self.left = all.saturating_sub(done);
            self.share = done as f64 / all as f64;
        }
    }

    /// The base-2 logarithm of the work it is projected to have spent once
    /// it has finished its phase: the share of the phase it finished over
    /// its last doubling of its target, by the latest record at half its
    /// last target or less, is taken to go on per doubling. A query phase
    /// with no such record is projected from where it began
    /// ([`Self::began`]): the share it finished per doubling of the work
    /// spent since. Infinite where that span finished no step of the
    /// phase; `None` before a compile has a record at half its target,
    /// or before a query phase has spent any work, but for answers that
    /// have spent none, which are projected to finish where the trial is:
    /// noisyor240_360's `td` read 105 of its 240 answers off the counted
    /// evidence at no work, and the turn ended before the first that
    /// needed a product. The walk's last join runs on to the run's stop,
    /// so a turn often ends right after it, before the first answer:
    /// clinicalTrial1_w8's `program`, so stopped at 2^26 units with its
    /// one answer left, counted 3 doublings and waited while
    /// `program:fanin` took 77 M units of turns, then answered in 5 units;
    /// clickGraph_w14's `program:fanin`, with 12 answers left that cost
    /// 60 units, waited while `program` took 0.1 G. So is a query phase
    /// before the walk's first step ([`MIN_TURN_SHARE`]): nodice_coupon2-10-obs's
    /// `program:fanin`, its compile finished at 2.07 M units in a first
    /// turn of 2^20, waited while `families:0`, projected at 2^25.6, took
    /// turns of 2.1 and 4.5 M units. The records are by target, a power
    /// of two times the first, rather than by the work spent, which an
    /// attempt stopped by work overruns by a little: by the work, a record
    /// at a hair past half the last one went unread, and the projection
    /// waited a doubling more.
    ///
    /// `None` too while its last attempt lost the operation under way at
    /// the guard ([`Self::lost`]), unless it holds the weight and the steps
    /// left ([`Self::left`]), each costing what that one lost, fit in twice
    /// its next turn: the step cut short cost more than the whole attempt, so
    /// the pace of the steps before it projects nothing of a rest that may
    /// hold more such steps, and the trial counts [`PROJECTED_DOUBLINGS`]
    /// or more past the target the loss raised ([`Self::unprojected`]). What it lost is only a floor on
    /// that step's cost, so the projection past it is a bet, which only the
    /// trial the run bets on takes ([`super::policy::FAMILIES_WEIGHT`]): at
    /// weight 1, `closed` on a weighted CNF benchmark, cut on the last of
    /// 77 steps, spent 2.3 G units in its next turn without finishing it
    /// where `td` finished in 0.2 G, and
    /// `families:0` on an HMM of ProbLog's tutorial, its weight lost to its
    /// estimate, spent 0.45 G units and 4 GiB where `closed` answers in
    /// 0.4 M. `families:0` on a loop of Caesar ciphers, cut at 2^29
    /// units at 81% of its query phase, was projected to finish at 2^30.8
    /// under its new target of 2^31 and took the next attempt ahead of an
    /// untried `closed`, spending 3.2 G units in one operation where
    /// `closed` answers in 3.1 M; on Dice's counter, cut with 11 of 48
    /// steps left, it was cut again at the same step and refused memory,
    /// where `closed` answers in 27 K. Where they fit, as on the last step
    /// of a phase, it keeps the projection: `families:0` on UAI's 1aie and
    /// 1f94, cut on the last of 5552 and 7959 steps, otherwise counted the
    /// most and gave `closed` and `td` 2.7 G and 5.4 G units of turns
    /// before it finished. The margin of twice the turn keeps that from
    /// turning on a few percent of the cost of the step lost: 1aie, with
    /// its query work charged 5% higher, lost the projection and gave
    /// `closed` and `td` their turns, 1.18 times the instructions. The
    /// next attempt that keeps a step projects again.
    ///
    /// A step the turn's end cut short ([`Self::cut_once`]) is no such
    /// loss, at any weight, where the steps left fit in twice its next turn
    /// at what that step had spent when it was cut, without the charge up
    /// to the run's stop ([`Self::cut`]): the cut stops a join whose result
    /// has passed its floor once the turn is over, so what the join spent
    /// measures the turn, not the step, and the trial is projected from its
    /// pace as after a pause. Cut again at that step, it projects nothing.
    /// Nor does it where its pace finishes the phase before the step cut is
    /// done again and other steps are left: that step alone costs more than
    /// the pace gives the rest, so the pace measures none of the others.
    /// arith_ranking_large's `program:fanin`, cut once with 5 steps left on
    /// one of 0.55 M units at 2^21.58 units spent, was paced to finish at
    /// 2^21.62, tied `program` at its target raised to 2^24, took a turn of
    /// 27.3 M units, lost a step of 14.6 M, and `program` then answered in
    /// 0.89 M (2.6 times the instructions). Cut on its last step, it keeps
    /// the projection: bb_clickGraph_w8's `program:fanin`, cut on its last
    /// of 1.75 M units and paced to 2^21.39 at 2^21.02 spent, otherwise
    /// waited while `families:0` and `program` took 15.7 M units of turns
    /// (2.1 times).
    /// `program:fanin` on conjugate_gaussians_w21, cut in the tenth of its
    /// 58 query steps, which the rest of its phase took 12.5 M units for,
    /// otherwise waited while `families:0`, `program` and `closed` took
    /// 0.70 G units of turns. Where they do not fit, the pace is no measure
    /// of steps that may each cost what that one did: zeroone_w2_w25's
    /// `families:0`, cut on a step of 139 M units with 6782 of 17878 steps
    /// left, otherwise took a turn of 1.34 G units and was refused memory,
    /// where `closed` answers in 0.35 G; addFun_sum_w17's, cut with 952
    /// steps left, spent 7.2 M units on two of them.
    ///
    /// A trial cut within the last [`NEAR_FINISHED`] of its phase is
    /// projected to finish in its next turn, whatever it lost and whatever
    /// its weight: pgrid18_17's `families:0`, cut at 885 of 888 query
    /// steps with 0.52 G units lost on the last, otherwise waited while
    /// `closed` and `td` took six turns of 2.7 G units in all, and then
    /// finished in 1.28 G. The share is a step count, so it holds where
    /// the work charged to the steps before it moves. The cuts above where
    /// a projection cost, on the last of 77 steps and with 11 of 48 left,
    /// are outside it.
    ///
    /// `None` too, but for a cut near finished, after a compile attempt
    /// half of whose work went to components holding few of the rules it
    /// finished ([`Evaluation::lumped`]): the share of rules it finished
    /// measures the cheap components beside them, and says nothing of the
    /// next that costs as much. Where those components hold enough of the
    /// rules and its share keeps moving, the projection of its last attempt
    /// that was not lumped stands ([`Self::keeps_projection`]).
    /// circ__bb_addFun_max_w17's `program`, 7.4 G units of compile, spends
    /// 97% of them in 31 of its 6539 components, 18 of them its last; at
    /// 2^30 units, its turns there the work of one to three such
    /// components each, it was projected to finish within a doubling at 82%
    /// of its rules and again at 99.3%, and took turns of 0.73, 0.90 and
    /// 2.16 G units while `program:fanin`, which answers in 1.3 G, waited.
    pub(super) fn projected(&self) -> Option<f64> {
        if self.near_finished() {
            return Some((self.target.max(1) as f64).log2());
        }
        if self.lumped {
            return self.unlumped.filter(|_| self.kept_projection).map(|u| u.0);
        }
        let mut redone = f64::NEG_INFINITY;
        if self.lost > 0 {
            let (bet, step) = self.lost_step();
            let fit = self.target.saturating_sub(self.spent).saturating_mul(2);
            if !bet || (self.left as u64).saturating_mul(step) > fit {
                return None;
            }
            if self.cut_once && self.left > 1 {
                redone = (self.spent.saturating_add(step) as f64).log2();
            }
        }
        self.paced().filter(|&p| p >= redone)
    }

    /// The projection by its pace alone ([`Self::projected`]).
    fn paced(&self) -> Option<f64> {
        let &(target, done) = self.progress.last()?;
        let before = self.progress.iter().rev().find(|&&(t, _)| t <= target / 2);
        let work = self.spent.saturating_sub(self.charged);
        let (at, doublings, finished) = match before {
            Some(&(before, done_before)) => (
                target as f64,
                (target as f64 / before as f64).log2(),
                done - done_before,
            ),
            None if (self.answering || self.unbegun()) && self.began() >= work => {
                return Some((self.spent.max(1) as f64).log2());
            }
            None if self.querying && self.began() > 0 && self.began() < work => (
                self.spent as f64,
                (work as f64 / self.began() as f64).log2(),
                done,
            ),
            None => return None,
        };
        let per_doubling = finished / doublings;
        Some(if per_doubling > 0.0 {
            at.log2() + (1.0 - done) / per_doubling
        } else {
            f64::INFINITY
        })
    }

    /// The work of the step its last attempt lost ([`Self::lost`]), but for
    /// the charge of a cut once ([`Self::cut`]), and whether its projection
    /// may pass that loss ([`Self::projected`]).
    fn lost_step(&self) -> (bool, u64) {
        if self.cut_once {
            (true, self.lost - self.cut)
        } else {
            (self.weight > 1, self.lost)
        }
    }

    /// The doublings past its target it counts for want of a projection
    /// ([`Self::ahead`]): [`PROJECTED_DOUBLINGS`], or, after a query
    /// attempt that lost a step not near the phase's end, as many as take
    /// it to where its steps left would, each at what that step cost
    /// ([`Self::lost_step`]), up to twice that. With every trial at the
    /// most, the turns go by target alone: clinicalTrial1_w8's
    /// `program:fanin`, cut at 13 of 400 query steps on one of 1.9 M units,
    /// was raised to 2^25 a doubling below `program` and took a turn of
    /// 55.5 M units to 346 steps, then lost a step of 34.5 M and waited
    /// while `program` finished in 2^26; alone it is refused memory, and
    /// `families:0`, cut at 14 of 2400, took 54.5 M units likewise. A
    /// compile's components are no such measure of each other
    /// ([`Self::lumped`]).
    pub(super) fn unprojected(&self) -> f64 {
        self.reach().min(2.0 * PROJECTED_DOUBLINGS)
    }

    /// The doublings past its target where its steps left take it, as
    /// [`Self::unprojected`] counts them but without its cap, which bounds
    /// what a wrong count costs the trial's own turns, not the race's
    /// earliest finish ([`Self::finish`]).
    fn reach(&self) -> f64 {
        if self.lost == 0 || !self.querying || self.near_finished() {
            return PROJECTED_DOUBLINGS;
        }
        let (_, step) = self.lost_step();
        let rest = self
            .spent
            .saturating_add((self.left as u64).saturating_mul(step));
        let target = (self.target.max(1) as f64).log2();
        ((rest as f64).log2() - target).max(PROJECTED_DOUBLINGS)
    }

    /// How far through its phase it is, for a tie of keys ([`next`]): its
    /// [`Self::share`] of the steps, or, where [`Self::reach`] counts its
    /// steps left at the step it lost, the share of the phase's work so
    /// counted that it has spent. A walk's last joins may be its largest:
    /// arith_triangle_large's `families:0`, cut with 4 of its walk's 722
    /// joins left (98.9% of its phase's steps) on a step of 57 M units
    /// after 118 M of the phase, tied at 2^32 with `program`,
    /// `program:fanin` and `closed`, at 76% to 80% of their compiles, took
    /// a turn of 639 M units for one more step, and
    /// `program:fanin` then finished at 2^29.2 (1.21 times the
    /// instructions). By work it is at 34%.
    pub(super) fn tie_share(&self) -> f64 {
        if self.lost == 0 || !self.querying || self.near_finished() {
            return self.share;
        }
        let (_, step) = self.lost_step();
        let done = self.spent.saturating_sub(self.began()) as f64;
        let rest = (self.left as u64).saturating_mul(step) as f64;
        if done + rest > 0.0 {
            done / (done + rest)
        } else {
            self.share
        }
    }

    /// Whether its last attempt was cut within the last [`NEAR_FINISHED`]
    /// of its phase's steps, a query phase's joins and answers together
    /// ([`Self::share`]): arith_caesar_medium's `families:0`, cut with 48
    /// of its walk's 6792 joins and its 32 answers left, near finished by
    /// its joins alone, took a turn of 65 M units for one more join.
    pub(super) fn near_finished(&self) -> bool {
        self.lost > 0 && self.share >= 1.0 - NEAR_FINISHED
    }

    /// The doublings of the work of the costliest component its compile
    /// has finished ([`Self::costliest`]) per doubling of what it spent,
    /// over its last attempt; `None` before it has two records, the first
    /// with a component finished. A lumped compile ([`Self::lumped`]) whose
    /// costly components grow faster than its turns is stalled on them,
    /// however many cheap rules it finishes beside them ([`next`]).
    pub(super) fn growth(&self) -> Option<f64> {
        let [(spent, cost), (now, last)] = self.costliest;
        (cost > 0 && now > spent)
            .then(|| (last as f64 / cost as f64).log2() / (now as f64 / spent as f64).log2())
    }

    /// Whether it takes the next attempt ahead of every trial: cut near
    /// finished ([`Self::near_finished`]) and not yet rushed. Ranked by its
    /// key, the doubling its target took to fit twice the step it lost
    /// moved it behind trials a doubling short of it whenever that step
    /// cost a little more: UAI's 1aie, cut at 5551 of 5552 steps, with
    /// compile work charged 5% lower, gave `closed` and `td` their turns
    /// first, 1.21 times the instructions. Once only, so that a last step
    /// that no turn holds leaves the others their turns.
    pub(super) fn rushes(&self) -> bool {
        !self.rushed && self.near_finished()
    }

    /// The work it had spent when its query phase began, or once its
    /// evidence walk has finished, its answers: what it has spent but for
    /// that part's work ([`Evaluation::part_work`]). The
    /// phase begins where the compile finishes, within an attempt, so the
    /// target of the attempt before is no measure of it: spacex_p16's
    /// `program` finished its compile late in its turn of 2^33 units and
    /// three of its nineteen queries in what was left; measured from
    /// 2^32, that pace was projected 5.3 doublings out, and `closed` took
    /// two turns of 104 s before the few seconds `program` needed. What a
    /// turn's end charged the phase ([`Self::charged`]) is not work of the
    /// compile, nor of the phase, whose pace is per doubling of its work
    /// ([`Self::projected`]). Counted as the compile's, it moved the phase's
    /// start a doubling later: zeroone_w2_w25's `families:0`, its compile
    /// 2.6 M units and its first cut charged 268 M, was projected from 62%
    /// of its phase in one doubling to finish at 2^29.6, not at 2^33, and
    /// took a turn of 1.34 G units ahead of `closed`, which answers in
    /// 0.35 G. Counted as the phase's, it slowed its pace:
    /// conjugate_gaussians_w21's `program:fanin`, cut once with 16.5 M
    /// charged after 3 M of query work, was projected at 2^29.4 and waited
    /// while `families:0` and `program` took 37 M units of turns; it
    /// finishes at 2^25.9.
    pub(super) fn began(&self) -> u64 {
        self.spent
            .saturating_sub(self.evaluation.part_work())
            .saturating_sub(self.charged)
    }

    /// The doublings its projection puts its finish past its target, or
    /// past `earliest`, the earliest finish projected in the race
    /// ([`earliest`]), where that is later: so trials all projected
    /// past their targets take shares by their projections, not equal
    /// ones (arith_gcd_medium). At least none and at most
    /// [`PROJECTED_DOUBLINGS`]; a trial without a projection counts at
    /// least that many ([`Self::unprojected`]).
    pub(super) fn ahead(&self, earliest: f64) -> f64 {
        match self.projected() {
            Some(p) => {
                let target = (self.target.max(1) as f64).log2();
                (p - target.max(earliest)).clamp(0.0, PROJECTED_DOUBLINGS)
            }
            None => self.unprojected(),
        }
    }

    /// Its projected finish, for the race's earliest ([`earliest`]):
    /// its projection, not before its target, or, for want of one, where
    /// its steps left take it past its target ([`Self::reach`]). So too
    /// after a compile's lumped attempt ([`Self::lumped`]), however far its
    /// pace, and no later than that where it kept a projection: that pace
    /// measures nothing of the components left, the far side included. On
    /// bb_zeroone_w2_w17 `closed`, lumped and paced past 2^67 at its target of 2^22, left the earliest to `program`'s
    /// projection of 2^67.2 at that target, so `program` counted none and,
    /// projected at 2^33 to 2^37, took turns up to 2^26 units and a query
    /// turn of 1.39 G instructions while `program:fanin`, which answers at
    /// 2^25, waited (1.57 times the instructions).
    ///
    /// Counted with the cap of [`Self::unprojected`], arith_gcd_medium's
    /// `families:0`, which lost a step of 328 M units at 4348 of 33 799 query
    /// steps, finished at 2^37 at its target of 2^31, where its steps left
    /// take it to 2^43; it held the earliest there, `program`, projected at
    /// 2^41.6, counted the most, and
    /// `program:fanin` and `closed` took turns of 2.3 G units before
    /// `program` answered (0.79 times the instructions).
    pub(super) fn finish(&self) -> f64 {
        let target = (self.target.max(1) as f64).log2();
        let unprojected = target + self.unprojected();
        match self.projected() {
            Some(p) if self.lumped => p.max(target).min(unprojected),
            Some(p) if p.is_finite() => p.max(target),
            Some(_) => target + PROJECTED_DOUBLINGS,
            None => target + self.reach(),
        }
    }

    /// The doublings its projection puts its finish past its target or
    /// `earliest`, as [`Self::ahead`] but not capped, which breaks a tie of
    /// keys ([`next`]): none or more within twice
    /// [`PROJECTED_DOUBLINGS`], twice that for a trial that has spent
    /// nothing, and infinite for one projected further out or not at all.
    /// By [`PROJECTED_DOUBLINGS`]'s counts a projection four to six
    /// doublings out finished within four half the time, one further out or
    /// none 16 to 29%: so an untried trial goes before trials projected that
    /// far (arith_gcd_small's `families:0`, which answers, before three
    /// projected 11 or more doublings past the earliest), and after one
    /// projected nearer. zeroone_w2_w25's `closed`, projected 4.2 doublings
    /// past the earliest, otherwise waited while the untried `families:0`
    /// took a turn of 268 M units, and then answered.
    pub(super) fn doubt(&self, earliest: f64) -> f64 {
        if self.spent == 0 {
            return 2.0 * PROJECTED_DOUBLINGS;
        }
        let target = (self.target.max(1) as f64).log2();
        match self
            .projected()
            .map(|p| (p - target.max(earliest)).max(0.0))
        {
            Some(doubt) if doubt <= 2.0 * PROJECTED_DOUBLINGS => doubt,
            _ => f64::INFINITY,
        }
    }

    /// Its place in the turns, the least first, in a race whose earliest
    /// projected finish is `earliest`: the base-2 logarithm of its target
    /// and the doublings it is projected past it ([`Self::ahead`]), for its
    /// weight. Without projections every trial counts the most and the
    /// trials take equal shares for their weights.
    ///
    /// A trial past [`RANKED_SHARE`] of its phase and projected to finish
    /// before its target counts from that projection, not before what it
    /// has spent, rather than from its target: the target bounds its turn, and after a cut it is raised to
    /// twice what the trial will have spent once it has done the cut step
    /// again ([`Self::target_floor`]), which may be doublings past the
    /// projection. rl_caesar_2000's `families:0`, cut once at 77% of its
    /// query steps at 2^27.6 units, its charge included, and projected at
    /// 2^27.75, was raised to 2^30 and waited while `program` and
    /// `program:fanin` each took turns up to 2^29 units of compile and
    /// 0.75 G and 0.54 G of queries; it then finished in 0.13 G.
    pub(super) fn key(&self, earliest: f64) -> f64 {
        self.level() + self.ahead(earliest) - (self.weight as f64).log2()
    }

    /// The base-2 logarithm of the work it is ranked at ([`Self::key`]): its
    /// target, or, past [`RANKED_SHARE`] of its phase, its projection where
    /// that is before the target, not before what it has spent.
    fn level(&self) -> f64 {
        let target = (self.target.max(1) as f64).log2();
        match self.projected() {
            Some(p) if p < target && self.share >= RANKED_SHARE => {
                p.max((self.spent.max(1) as f64).log2())
            }
            _ => target,
        }
    }

    /// Frees what its attempts built, and the scratch its engine kept, where
    /// it is retired ([`Self::retire`]). The layout stays, so that a later
    /// trial with the same one is not tried ([`super::prepare`]).
    pub(super) fn release(&mut self) {
        self.evaluation = Evaluation::new(self.evaluation.traced());
        self.kept = None;
        self.progress.clear();
        self.share = 0.0;
        self.querying = false;
        self.answering = false;
        self.lumped = false;
        self.unlumped = None;
        self.kept_projection = false;
        self.costliest = [(0, 0); 2];
        self.charged = 0;
        if let Some(layout) = self.built.as_mut() {
            layout.vtree =
                Arc::new(tididi::Vtree::clone(&layout.vtree).with_context(Arc::default()));
        }
    }

    /// Ends the trial for the run, where an operation of its attempt was
    /// refused memory or outgrew tididi's 32-bit indices: an attempt in a
    /// later turn would resume at that operation with larger bounds and no
    /// less held, so the run goes on with the other trials, and fails with
    /// the refusal once none is left (on latin5 and gnb30 `families:0` is
    /// refused memory and `closed` finishes). What the trial built is freed
    /// ([`Self::release`]).
    pub(super) fn retire(&mut self) {
        self.release();
        self.disabled = true;
    }
}
