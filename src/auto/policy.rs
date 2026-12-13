//! `auto`'s policy: the trials a program gets, in order ([`candidates`]),
//! their weights and first targets, and when the families trial weighs its
//! searched layout.

use crate::GroundProgram;
use crate::ground::{self, shape};
use crate::vtree::Kind;

use super::trial::Trial;

/// The pairs a trial's first turn is measured in ([`WORK_PER_PAIR`],
/// [`projected_from`]).
pub(super) const FIRST_PAIRS: usize = 1 << 20;

/// The engine work a trial's first turn gets for each of the
/// [`FIRST_PAIRS`], times its weight: 2^28 units, high enough that cheap
/// compiles (Win95pts, digit) finish there, low enough to cap what a
/// layout that does not suit the program costs before the next is tried.
pub(super) const WORK_PER_PAIR: u64 = 256;

/// The work a turn's target spends for each pair of the formulas it
/// builds: a turn of 2^28 units holds formulas of about 2^24 pairs. A
/// layout estimated past that is past what its turn may hold
/// ([`search_charge`]).
pub(super) const WORK_PER_HELD_PAIR: u64 = 16;

/// The doublings past its target within which a trial's projected finish
/// ([`Trial::projected`]) moves it ahead in the turns ([`Trial::key`]); a
/// projection further out, or none, counts this many. A trial projected
/// to finish within its next turn so takes its turns this many doublings
/// ahead of the trials that make no projection, and one projected further
/// out fewer, by how far out. The projections hold within it: over the
/// circuits, a trial projected to finish within one doubling did so 71%
/// of the time, between one and two doublings out within two doublings
/// 71%, and between four and six within four 49%, where trials projected
/// past six doublings, or making no projection, finished within four
/// doublings 16 to 29% of the time. The cap bounds what a wrong
/// projection costs: at one level, a projection puts a trial at most this
/// many doublings ahead of a trial without one; twice this many where that
/// trial lost a query step ([`Trial::unprojected`]); and the gap from its
/// projection up to its target more where, past
/// [`super::trial::RANKED_SHARE`] of its phase, it is ranked at a
/// projection before that target, which a cut may have raised doublings
/// past it.
pub(super) const PROJECTED_DOUBLINGS: f64 = 3.0;

/// The work a trial has spent from which its compile stops between
/// components where it is projected to finish more than
/// [`PROJECTED_DOUBLINGS`] doublings past its target (`tp::Horizon`): the
/// work that holds the first pairs, `first_pairs` ([`FIRST_PAIRS`] in a
/// run) times [`WORK_PER_HELD_PAIR`], 2^24 units, about a tenth of a
/// second. Before it the components done are too few to project from, and
/// a turn of less costs nothing that matters. `decision` on SPPL's markov
/// chains has finished 32 of their 24 k to 477 k components at 2^23 units,
/// and two more for each doubling past it, where the circuits it wins have
/// finished 1.3 to 16% of theirs at 2^23 and go on at about that pace or
/// faster.
///
/// In a turn whose target is at least that work, from the turn's start:
/// the turn ends at its first component kept past its target, so a
/// threshold at the target is read at that one component only, and not at
/// all where the guard stops it. bb_zeroone_w2_w25's `program:fanin`,
/// raised to 2^24 after it lost a component at 2^21, kept its last
/// component of that turn at 16.31 M units, 0.47 M short, and lost the
/// next at 27.3 M; read from the turn's start it stops at 5.5 M units
/// (0.95 times the instructions; bb_zeroone_w1_w22 0.86).
pub(super) fn projected_from(t: &Trial, first_pairs: usize) -> u64 {
    let from = (first_pairs as u64).saturating_mul(WORK_PER_HELD_PAIR);
    if t.target >= from { 0 } else { from }
}

/// Where `program` goes first, its first turn and those of the two trials
/// after it (`program:fanin` and a families or `closed` trial) are this
/// much shorter than a first turn: the circuits built gate by gate are won
/// by one of them, and the turns double, so the run costs about
/// twice the winner's work for each.
pub(super) const LEAD_SHARE: u64 = 256;

/// The share of the work `families:0` or a `decision` trial gets beside
/// each other trial, and the families trial once it lays out its searched
/// layout, whichever trial leads ([`super::search_families`]).
/// Every benchmark
/// network that no trial finishes in its first attempt is won by a
/// families trial, and on those the other trials' work was most of the
/// run; where they spend past their estimates (the weather networks) they
/// lose the weight ([`WORK_PER_ESTIMATED_PAIR`]). The bet is on networks:
/// `families:0` holds the weight only where its rewrite ties some table by
/// clauses, as a network's does ([`weight`]), whichever trial goes first.
/// Without the weight `program` took up to five times main's time beside it
/// on the UAI mastermind networks (06_08_03_0014 1.0 s to 5.0), which
/// `families:0` wins; with it `families:0` spent eight shares on circuits
/// it does not win, which tie no table by clauses, its layouts estimated
/// at up to 1e14 pairs, which no overspending reaches (Alea's pi_w12 8 s
/// to 57, disease_small 66 s to 401, sorted_list 66 s to 102), and its
/// first turn of eight shares on relational programs that `closed` wins
/// (cora8000, 2^31 units in 13 s, where `closed` then answers in 9.6 M).
pub(super) const FAMILIES_WEIGHT: u64 = 8;

/// The work a families trial may spend for each pair of its layout's
/// estimate before the estimate is taken as wrong and the trial loses its
/// weight ([`FAMILIES_WEIGHT`]), which bets on the estimate. The families
/// trials that win, alone, have spent at most 7 units a pair on the
/// networks and up to 150 on the small programs they finish in their first
/// turn (mnist_sum96); those that lose have spent 300 and more (GeNI's
/// links and weather networks, 3 600 on weather_n7), or never finish
/// (Dice's simpleCaesar, estimated at 7.9e4 pairs, where `td` finishes).
pub(super) const WORK_PER_ESTIMATED_PAIR: u64 = 64;

/// The work `t`, a families trial, may spend on its layout's estimate
/// ([`WORK_PER_ESTIMATED_PAIR`]); `None` for another trial or before its
/// layout is built.
pub(super) fn estimated_work(t: &Trial) -> Option<u64> {
    if !matches!(t.kind, Kind::Families { .. }) {
        return None;
    }
    t.estimate
        .map(|e| (e.pairs * WORK_PER_ESTIMATED_PAIR as f64).min(u64::MAX as f64) as u64)
}

/// Whether `t`, a families trial, has spent its bet on its layout's
/// estimate ([`estimated_work`]): past all but an eighth of it. A turn on
/// the rest would end short of its target and still double it. On
/// rl_network_3000 with compile work charged 5% higher, `families:0`
/// stopped just short of its estimate, took a turn of 0.47 M units on
/// the rest, lost the weight a doubling behind, and `closed` and `td` took
/// 4.3 G units of turns before it; at the estimate it answers in 51.6 M.
pub(super) fn spent_bet(t: &Trial) -> bool {
    estimated_work(t).is_some_and(|w| t.spent > w - w / 8)
}

/// The work of `left`, what its turn leaves it, that `t`'s next attempt
/// may spend: where `t` holds the weight on its layout's estimate, no more
/// than it takes to spend the estimate ([`estimated_work`]), past which it
/// loses the weight ([`spent_bet`]). The bet costs what the
/// estimate says, not a weighted turn: on Roulette's caesar, whose
/// `families:0` layout is estimated at 2.2e4 pairs and builds formulas
/// exponential in the key's copies, its first attempt otherwise spent up
/// to its whole weighted turn, 2^31 units and 6 to 13 s, where `closed`
/// answers in 0.03 to 0.5 s.
pub(super) fn bet_left(t: &Trial, left: u64) -> u64 {
    match estimated_work(t) {
        Some(w) if t.weight > 1 && t.spent <= w => left.min((w - t.spent).max(1)),
        _ => left,
    }
}

/// The base-2 logarithm of the work past which `t`'s projected finish
/// stops its compile between components (`tp::Horizon`):
/// [`PROJECTED_DOUBLINGS`] past its target over its weight, the level
/// its turns are taken at ([`Trial::key`]). The weight buys a trial a
/// larger share of the turns, not a farther projection. On Roulette's
/// hardware, which `families:0` wins in 2^25 to 2^29 units, the weighted
/// `decision` trial, projected at 2^31 to 2^34, otherwise ran on in its
/// first turn until it had spent its weighted target or projected past
/// 2^34, and at 3 000 steps ran out of memory.
///
/// After a turn so stopped ([`Trial::stopped_projected`]), from twice what
/// the trial has spent where that is less than its target, as after a turn
/// that spent its target: the target doubled from one the stop left
/// unspent.
/// bb_zeroone_w2_w21's `program:fanin`, stopped at 2^24.33 units in its
/// turn of 2^25 and projected at 2^28.8, took a turn of 29.7 M units under
/// its target of 2^26 before it was stopped again at 2^29.0, ahead of
/// `closed`, which then answered. Read from twice what they spent, its
/// turns and `program`'s were stopped at 4.1 to 7.4 M units (0.91 times the
/// instructions; bb_zeroone_w1_w20 0.93, bb_zeroone_w2_w25 0.97).
pub(super) fn horizon(t: &Trial) -> f64 {
    let at = if t.stopped_projected {
        t.target.min(t.spent.saturating_mul(2))
    } else {
        t.target
    };
    (at.max(1) as f64).log2() - (t.weight.max(1) as f64).log2() + PROJECTED_DOUBLINGS
}

/// How much smaller the searched `families` layout must be estimated than
/// `families:0`'s for the families trial to take it ([`super::search_families`]).
/// The estimate decides where the gap is wide (bn_munin1); where the gap
/// is narrow it misleads by less than it (bn_andes), and the searched
/// layout runs out of memory where min-fill's answers (UAI's csp_11, at
/// 0.91, 0.7 s on min-fill's layout; Alea's arith_book at 0.70, GeNI's
/// weather_h200 at 0.93). Past what a turn may hold both estimates
/// run far over the formulas, but the gap still points the right way
/// (pedigree7_10, and GeNI's link_12 at 4.15, where the searched layout
/// wins at its weight and `program` takes 27 s).
pub(super) const SEARCHED_GAP: f64 = 4.0;

/// goatd's search units to a unit of engine work, by their times: the
/// families searches charge about twice as many units a second as the
/// trials spend units of work (the median of the runs with a search on
/// the network sets; quartiles 1.1 and 3.8).
pub(super) const SEARCH_UNITS_PER_WORK: u64 = 2;

/// The work past which `laid`, the families trial on `families:0`'s
/// layout, has the searched `families` layout built and weighed against
/// its own ([`SEARCHED_GAP`]) before `closed` and `td` have their turns: what the
/// search charges, in units of work ([`SEARCH_UNITS_PER_WORK`]), where
/// `laid`'s layout is estimated past what its turn may hold and its
/// rewrite ties tables by clauses. Otherwise `closed` and `td` spend their
/// turns before the searched layout is built and wins (bn_munin1). The
/// relational programs whose estimates are as large (cora500, uwcse10) tie
/// no table by clauses and are won by `closed` or `td`. Until then `laid`
/// may still finish for less than the search, as in renting until the
/// rent paid equals the price.
pub(super) fn search_charge(laid: &Trial) -> Option<u64> {
    let e = laid.estimate?;
    (laid.kind == (Kind::Families { search: false })
        && e.pairs > (laid.target / WORK_PER_HELD_PAIR) as f64
        && ties_tables_by_clauses(laid))
    .then_some(e.search_units / SEARCH_UNITS_PER_WORK)
}

/// The work `laid`'s next attempt may spend, `left` by its turn, where the
/// attempt stops at the search's charge ([`search_charge`]) for the
/// searched layout to be weighed: where it would otherwise spend past
/// twice the charge. Rent is paid in whole attempts up to that, so the
/// rent paid when the search is bought is at most twice its price: an
/// attempt stopped at the charge loses the operation under way, and the
/// rest of the turn may not hold it again (mastermind's single query
/// operation of 6.9e7 units, stopped at 6.6e7 and given 6.8e7 after).
pub(super) fn search_rent(laid: &Trial, left: u64) -> Option<u64> {
    search_charge(laid)
        .filter(|&charge| {
            laid.spent < charge && laid.spent.saturating_add(left) > charge.saturating_mul(2)
        })
        .map(|charge| charge - laid.spent)
}

/// Whether `laid` has spent its [`search_charge`], or was retired before
/// it had: refused memory, it would never pay the rest of the rent, and the
/// searched layout would not be built (pedigree7_13, whose `families:0`
/// is refused at 0.14 G units, where the searched layout answers in
/// 0.86 G and `closed` and `td` run out of memory).
pub(super) fn search_due(laid: &Trial) -> bool {
    search_charge(laid).is_some_and(|charge| laid.spent >= charge || laid.disabled)
}

/// Whether `t`'s rewrite holds some table's clauses
/// ([`crate::indicators::clause_links`]): rows that partition their
/// inputs, as a Bayesian network's do.
pub(super) fn ties_tables_by_clauses(t: &Trial) -> bool {
    t.ground
        .as_ref()
        .is_some_and(|gp| !crate::indicators::clause_links(gp).is_empty())
}

/// The weight of `t`: [`FAMILIES_WEIGHT`] for `decision`, which goes first
/// where the conditioning decided ([`super::run`]), for the families trial
/// on its searched layout, which it takes only on the estimate's bet
/// ([`super::search_families`]), and for `families:0` once it has its
/// rewrite, where that ties tables by clauses
/// ([`ties_tables_by_clauses`]); 1 otherwise.
pub(super) fn weight(t: &Trial) -> u64 {
    match t.kind {
        Kind::Decision | Kind::Families { search: true } => FAMILIES_WEIGHT,
        Kind::Families { search: false } if ties_tables_by_clauses(t) => FAMILIES_WEIGHT,
        _ => 1,
    }
}

/// Concrete layouts in trial order. The families entries use rewritten
/// ground programs. They come first, over the min-fill decompositions
/// alone, except where the program has few facts and many derived atoms
/// for each ([`FEW_FACTS`]): with `closed` first the networks would pay for
/// a `closed` trial that `families` then beats, and with the decomposer's
/// search in the first families trials the small programs would pay for a
/// search that lowers nothing. There is one families trial: it starts on
/// `families:0`'s layout, and builds the searched layout only where
/// `families:0`'s estimate calls for it, once it has spent what the search
/// charges ([`search_charge`]); it takes the searched layout only where
/// that is estimated [`SEARCHED_GAP`] times smaller
/// ([`super::search_families`]).
///
/// Each trial has its own budget, so a trial that never finishes first
/// changes no answer and only costs its work.
///
/// A program whose derived atoms are one component, or one recursive
/// component that reads most of the facts, has no boundary for an
/// indicator to cut and no component order for `closed` to follow that
/// matters ([`shape::nothing_to_order`]): only an order of the
/// facts themselves can help. Where a derived atom depends on itself, its
/// trial is `dynamic`: the min-fill
/// vtree, searched by rotations between the compile's steps
/// ([`crate::tp::Compilation::dynamic`]), unprojected, since the component's cone
/// is most of the facts. The search beats the static min-fill vtree it
/// starts from on the larger random graphs; `td` does no better than
/// min-fill there, and its decomposer's least budget costs seconds on
/// programs that compile in milliseconds.
///
/// Elsewhere the one component is acyclic atoms merged because they read
/// the same facts ([`crate::ground::deps::unit_ranks`]), and the trials are
/// `td`, `dynamic` and `closed`, in that order. Where every rule reads
/// facts alone, or copies of facts, `td`'s vtree is its decomposition
/// folded ([`crate::vtree::build`]) and its compile is projected, so the
/// evidence walk conjoins each observation at the lowest vtree node over
/// its facts. `dynamic` starts from a fold too, but compiles unprojected:
/// every formula is on the global scope, and the walk conjoins every
/// observation at the root. A weighted CNF, its clauses observed true, is
/// such a program, and so are the literature's noisy-or networks and
/// databases and the TPC-H queries, where `td` first takes less trial
/// work; on the tuple-independent databases
/// ([`scripts/gen_pdb.py`](https://github.com/Tractables/tddlog/blob/baselines/scripts/gen_pdb.py))
/// `td` alone finishes pdb40. Where the atoms have a direction, a formula
/// compiled bottom up wants its facts in reverse dependency order, which
/// `closed` follows and `minfill`, `dynamic`'s start, does not see
/// (`docs/design.md`, vtrees): a noisy-or network with every finding
/// observed is one such component, and so is the growing-head program,
/// whose heads share each annotated disjunction's switches; `dynamic`
/// finishes neither, and `closed` both.
///
/// Where the program is built gate by gate ([`built_of_gates`]), as the
/// circuits Alea, Dice and pluck export are, and states its flips in the
/// order its front end created them, `program` comes first, then
/// `program:fanin`, ahead of the families trials, and `program` is no trial
/// elsewhere: the circuits compile best in the order their
/// front end built them (triangle_small 24 s to 0.7) or in the order their
/// gates read the facts (`program:fanin`: an adder's operand bits side by
/// side, addFun_sum at 19 bits in 42 M units of work against 4.3 G;
/// pluck_hmm in 1 280 pairs in the file's order, out of memory in the
/// walk's), while first on every program `program` cost the networks and
/// grids 3 to 60 times. `td` is no trial there: its order comes from a
/// decomposition of the undirected interaction graph, which does not see
/// the gates' direction, where the program's two orders and `closed`'s
/// dependency order follow it. In the timed runs of the
/// circuits, GeNI's networks and Roulette's programs `td` won none, and
/// its turns took a fifth of the time the losing trials spent on the
/// circuits of a second or more. The property is read off the program as
/// ground, whatever the grounder inlined, so that a program and the
/// ground program `tddlog --ground` prints of it get the same trials. The
/// benchmark programs did, all but 5 of the 449 whose two writings both
/// come to this choice (munin's networks, and a weather network of three
/// derived atoms), where the earlier test, whether the grounder had
/// inlined views, gave the two writings different trials on 221 of them.
/// Against that test it took 2.8% off the total
/// time of 60 s runs of both writings of 454 programs, and 57% off that of
/// the circuits whose trials it changed.
///
/// Where the program is a CNF over its facts and there are several units
/// ([`shape::clauses_over_facts`]: every derived atom a copy of a fact or
/// observed false and read by nothing), the families trials are left out
/// and the trials are those of one component, `td` first: a clause reads
/// facts or copies of facts. A weighted CNF is such a program,
/// its copies the facts the conditioning on the evidence makes equal, which
/// split its clauses into several units where without them they are one,
/// and `td` comes first above. The families trials spend their turns there
/// before another trial finishes (on weighted CNFs). `closed` lays each
/// copied fact out in a block below the clauses, away from where they read
/// it, and the conditioning's search for backbones and equal facts
/// (`src/ground/finish/sat/backbone.rs`) makes more copies, so `td` comes
/// before it. A Markov network's factors, observed true, read their
/// variables' values as copies of facts too, and keep the families trials,
/// which they win.
///
/// Every trial compiles the program written without its linear recursion
/// (`Kind::rewrite`), but the trials are chosen from the program as
/// grounded: its rewrite is acyclic, a component per atom, where the
/// families layouts are first and fail on the random graphs. On the
/// rewrite `dynamic` takes less work than `closed` on the random graphs
/// and bidirectional grids, and stays the one trial of a recursive
/// component.
///
/// A network's rules are gates by that count too where its tables read
/// their rows' classes (`crate::ground::rows`): a third to two fifths
/// of the rules of the UAI networks BN_115 to BN_125 read derived atoms
/// alone. What a network has and a circuit has not is a table whose rows
/// partition their inputs, which `families:0`'s rewrite ties by clauses
/// ([`ties_tables_by_clauses`]): 266 of the 268 benchmark networks built
/// gate by gate have one, and 5 of the 270 writings of the 135 circuits,
/// as written and as ground. `tables` is whether it does,
/// and `program` leads only where it does not. The rewrite is the
/// `families:0` trial's own, and `auto` asks it where the two orders part,
/// at the first attempt that one of them would give another trial than
/// the other ([`super::run_within`]): where an earlier trial wins first,
/// as `decision` does on the guarded circuits, the rewrite is not built.
pub(super) fn candidates(gp: &GroundProgram, tables: bool) -> Vec<Kind> {
    let nothing = shape::nothing_to_order(gp);
    if nothing {
        let by_head = gp.rules_by_head();
        let recursive = ground::deps::derived_sccs(gp, &by_head)
            .iter()
            .any(|c| ground::deps::is_cyclic(gp, &by_head, c));
        if recursive {
            return vec![Kind::Dynamic];
        }
    }
    if nothing || shape::clauses_over_facts(gp) {
        return vec![Kind::Td, Kind::Dynamic, Kind::Closed];
    }
    let laid = Kind::Families { search: false };
    let mut trials =
        if gp.num_facts() <= FEW_FACTS && gp.num_derived() >= DERIVED_PER_FACT * gp.num_facts() {
            vec![Kind::Closed, laid, Kind::Td]
        } else {
            vec![laid, Kind::Closed, Kind::Td]
        };
    if built_of_gates(gp) && !tables {
        trials.retain(|&kind| kind != Kind::Td);
        trials.splice(
            0..0,
            [
                Kind::Program { fan_in: false },
                Kind::Program { fan_in: true },
            ],
        );
    }
    trials
}

/// Facts up to which, and derived atoms per fact from which, `closed`
/// comes before the families trials. With few facts and many derived
/// atoms for each, the families rewrite copies many atoms per fact, and
/// its rewrite and layout are paid for a trial that `closed` beats
/// (ace_fs_28, mastermind10_4_8). The bound on derived atoms per fact keeps
/// `families:0` first on the networks and grids with fewer, which it wins
/// (mnist_sum4, sickness6_10, grid6); the programs `closed` wins have 16 or
/// more.
pub(super) const FEW_FACTS: usize = 64;
pub(super) const DERIVED_PER_FACT: usize = 8;

/// Whether `gp` is built gate by gate ([`candidates`]): at least one rule
/// in [`RULES_PER_GATE`] reads derived atoms alone, or at least one derived
/// atom in [`DERIVED_PER_READ_ONCE`] is read by one rule. A circuit's
/// gates above its flips read other gates, and an expression written node
/// by node is a tree of atoms each read once, where a network's or a
/// graph's rules each read a fact of their own (an entry of a table, an
/// edge) and its atoms are read by many rules. The atoms read once are
/// counted whatever their rules: those of one rule are views, which the
/// grounder inlines where it can (`src/ground/finish/inline.rs`), and those it
/// leaves are members of exclusive sets and views whose inlining would
/// grow the program, such as dnahmm's hidden states, 92% of its derived
/// atoms at 16 steps, where its rules over derived atoms alone fall from
/// 27% of its rules at 4 steps to 7% at 16; an atom of several rules is a
/// gate that reads facts, an or of ands, which the grounder keeps
/// (clinicalTrial1_w4's, 75% of its derived atoms, and string_editing's,
/// 85%, whose rules over derived atoms alone are 23% and 10%).
pub(super) fn built_of_gates(gp: &GroundProgram) -> bool {
    let gates = gp
        .rules()
        .iter()
        .filter(|r| !r.body.is_empty() && r.body.iter().all(|l| !gp.is_fact(l.atom())))
        .count();
    if gates > 0 && RULES_PER_GATE * gates >= gp.rules().len() {
        return true;
    }
    let n = gp.num_atoms();
    let (mut readers, mut last) = (vec![0u32; n], vec![usize::MAX; n]);
    for (i, r) in gp.rules().iter().enumerate() {
        for l in &r.body {
            let a = l.atom() as usize;
            if last[a] != i {
                last[a] = i;
                readers[a] += 1;
            }
        }
    }
    let read_once = (0..n)
        .filter(|&a| readers[a] == 1 && !gp.is_fact(a as ground::AtomId))
        .count();
    read_once > 0 && DERIVED_PER_READ_ONCE * read_once >= gp.num_derived()
}

/// Rules per rule over derived atoms alone, and derived atoms per atom
/// read once, at which a program is built gate by gate
/// ([`built_of_gates`]). 135 of the 141 benchmark circuits that Alea,
/// Dice and pluck export are, the others small or networks written as
/// circuits. A network whose deterministic entries are rules over derived
/// atoms alone can be too (pathfinder's are 76% of its rules), and takes
/// `program` first at little cost; of the other networks and grids, the
/// most atoms read once are the 4 × 4 grid's, 46% of its derived atoms, a
/// share that falls as a grid grows.
pub(super) const RULES_PER_GATE: usize = 4;
pub(super) const DERIVED_PER_READ_ONCE: usize = 2;
