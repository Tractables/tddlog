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
    pub(super) fn target_floor(&self) -> u64 {
        if self.lost > 0 {
            self.spent.saturating_add(self.lost).saturating_mul(2)
        } else {
            self.spent.saturating_add(1)
        }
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
        if self.evaluation.answering() && !self.answering {
            self.answering = true;
            self.progress.clear();
            self.charged = 0;
        }
        self.record(self.evaluation.is_compiled(), self.evaluation.progress());
        if let Some((done, all)) = self.evaluation.steps().filter(|&(_, all)| all > 0) {
            self.share = done as f64 / all as f64;
        }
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
    /// finished steps on none, which are projected to finish where the
    /// trial is: noisyor240_360's `td` read 105 of its 240 answers off the
    /// counted evidence at no work, and the turn ended before the first
    /// that needed a product. The records are by target, a power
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
    /// next that costs as much.
    /// circ__bb_addFun_max_w17's `program`, 7.4 G units of compile, spends
    /// 97% of them in 31 of its 6539 components, 18 of them its last; at
    /// 2^30 units, its turns there the work of one to three such
    /// components each, it was projected to finish within a doubling at 82%
    /// of its rules and again at 99.3%, and took turns of 0.73, 0.90 and
    /// 2.16 G units while `program:fanin`, which answers in 1.3 G, waited.
    pub(super) fn projected(&self) -> Option<f64> {
        if self.lumped && !self.near_finished() {
            return None;
        }
        self.paced()
    }

    /// [`Self::projected`] but for a compile's lumped attempt.
    fn paced(&self) -> Option<f64> {
        if self.near_finished() {
            return Some((self.target.max(1) as f64).log2());
        }
        if self.lost > 0 {
            let (bet, step) = self.lost_step();
            let fit = self.target.saturating_sub(self.spent).saturating_mul(2);
            if !bet || (self.left as u64).saturating_mul(step) > fit {
                return None;
            }
        }
        let &(target, done) = self.progress.last()?;
        let before = self.progress.iter().rev().find(|&&(t, _)| t <= target / 2);
        let work = self.spent.saturating_sub(self.charged);
        let (at, doublings, finished) = match before {
            Some(&(before, done_before)) => (
                target as f64,
                (target as f64 / before as f64).log2(),
                done - done_before,
            ),
            None if self.answering && self.began() >= work && done > 0.0 => {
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
        if self.lost == 0 || !self.querying || self.near_finished() {
            return PROJECTED_DOUBLINGS;
        }
        let (_, step) = self.lost_step();
        let rest = self
            .spent
            .saturating_add((self.left as u64).saturating_mul(step));
        let target = (self.target.max(1) as f64).log2();
        ((rest as f64).log2() - target).clamp(PROJECTED_DOUBLINGS, 2.0 * PROJECTED_DOUBLINGS)
    }

    /// Whether its last attempt was cut within the last [`NEAR_FINISHED`]
    /// of its phase's steps, a query phase's joins and answers together
    /// ([`Self::share`]): arith_caesar_medium's `families:0`, cut with 48
    /// of its walk's 6792 joins and its 32 answers left, near finished by
    /// its joins alone, took a turn of 65 M units for one more join.
    pub(super) fn near_finished(&self) -> bool {
        self.lost > 0 && self.share >= 1.0 - NEAR_FINISHED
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
    /// ([`Self::finish`]), where that is later: so trials all projected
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

    /// Its projected finish, for the race's earliest ([`Self::ahead`]):
    /// its projection, not before its target, or the doublings it counts
    /// for want of one past its target ([`Self::unprojected`]). A
    /// compile's lumped attempt ([`Self::lumped`]) leaves it no projection
    /// that brings its finish nearer, but one past those doublings stands:
    /// on circ__bb_zeroone_w2_w25 `program` and `program:fanin`, lumped and
    /// paced to 2^1655 and 2^2538, otherwise put the earliest at 2^31, three
    /// past their targets, and `closed`, projected at 2^35.2, waited a turn
    /// of each (1.10 times the instructions).
    pub(super) fn finish(&self) -> f64 {
        let target = (self.target.max(1) as f64).log2();
        match self.projected() {
            Some(p) if p.is_finite() => p.max(target),
            Some(_) => target + PROJECTED_DOUBLINGS,
            None => {
                let rest = target + self.unprojected();
                match self.paced().filter(|_| self.lumped) {
                    Some(p) if p.is_finite() => p.max(rest),
                    _ => rest,
                }
            }
        }
    }

    /// Its place in the turns, the least first, in a race whose earliest
    /// projected finish is `earliest`: the base-2 logarithm of its target
    /// and the doublings it is projected past it ([`Self::ahead`]), for its
    /// weight. Without projections every trial counts the most and the
    /// trials take equal shares for their weights.
    pub(super) fn key(&self, earliest: f64) -> f64 {
        (self.target.max(1) as f64).log2() + self.ahead(earliest) - (self.weight as f64).log2()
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
