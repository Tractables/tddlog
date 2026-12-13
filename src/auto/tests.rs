//! `auto`'s trials, their order and their bounds, on small programs.

use super::policy::*;
use super::trial::Trial;
use super::*;
use crate::ground::deps::Deps;
use crate::ground::shape;

/// [`run_within`] from the first round's `first_pairs` and the live pairs
/// at which a dynamic trial searches first, `dynamic_first_pairs`.
fn run_from(
    original: GroundProgram,
    trials: Vec<Kind>,
    projection: Projection,
    first_pairs: usize,
    dynamic_first_pairs: usize,
) -> Result<Run, Error> {
    run_within(
        Programs {
            ground: Arc::new(original),
            written: None,
            conditioned: None,
            decision: false,
        },
        trials,
        None,
        projection,
        Start {
            first_pairs,
            dynamic_first_pairs,
            memory_bytes: None,
        },
        None,
        false,
    )
}

/// [`run_within`] with every operation held to `memory_bytes` ([`Start`]):
/// the tests' way to make a trial's operations refused on a small program.
fn run_in_memory(
    original: GroundProgram,
    trials: Vec<Kind>,
    memory_bytes: u64,
) -> Result<Run, Error> {
    run_within(
        Programs {
            ground: Arc::new(original),
            written: None,
            conditioned: None,
            decision: false,
        },
        trials,
        None,
        Projection::default(),
        Start {
            memory_bytes: Some(memory_bytes),
            ..Start::default()
        },
        None,
        false,
    )
}

/// The trial of each bounded attempt in `notes`, in order.
fn attempts(notes: &[String]) -> Vec<String> {
    notes
        .iter()
        .filter_map(|n| {
            let (trial, _) = n.strip_prefix("trial: ")?.split_once(", work=")?;
            (!trial.ends_with(", alone")).then(|| trial.to_string())
        })
        .collect()
}

/// Asserts that the bounded attempts in `notes` go in turns: the trials
/// take their first turns in the order of `trials`.
fn assert_turns(notes: &[String], trials: &[Kind]) {
    let name = |k: &Kind| format!("{k} indicators={}", k.indicators_name());
    let place = |t: &str| {
        trials
            .iter()
            .position(|k| name(k) == t)
            .unwrap_or_else(|| panic!("{t} in {notes:#?}"))
    };
    let attempts = attempts(notes);
    let mut firsts: Vec<usize> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for t in &attempts {
        if seen.insert(t) {
            firsts.push(place(t));
        }
    }
    assert!(firsts.is_sorted(), "{firsts:?} in {notes:#?}");
}

#[test]
fn dynamic_is_the_one_trial_where_there_is_no_order_to_search() {
    // The programs as written, with no view inlined
    // (`GroundOptions::views`).
    let options = crate::GroundOptions {
        views: false,
        ..crate::GroundOptions::default()
    };
    let ground = |src: &str| {
        crate::ground::ground(
            &crate::syntax::parse_program(src).expect("parses"),
            &options,
        )
        .expect("grounds")
    };
    let strategies = |gp: &GroundProgram| candidates(gp, false);
    // A chain of derived atoms, each the one before it equal to a fact
    // of its own: components in a dependency order, which is an order
    // the search can move things in. Each atom has two rules, each
    // reading a fact, and is read by two, so the chain is not built gate
    // by gate (`built_of_gates`).
    let step = |i: usize| {
        if i == 0 {
            "0.5::f0. a0 :- f0.\n".to_string()
        } else {
            let p = i - 1;
            format!("0.5::f{i}. a{i} :- a{p}, f{i}. a{i} :- \\+a{p}, \\+f{i}.\n")
        }
    };
    let chain = |n: usize| {
        let src: String = (0..n).map(step).collect();
        ground(&format!("{src}query(a{}).", n - 1))
    };
    let laid = Kind::Families { search: false };
    assert_eq!(
        candidates(&chain(FEW_FACTS + 1), false),
        vec![laid, Kind::Closed, Kind::Td],
    );
    // With few facts but one derived atom per fact the families
    // layout still comes first.
    assert_eq!(candidates(&chain(4), false)[0], laid);
    // With few facts and many derived atoms per fact `closed` comes
    // first: the chain of four, read by a chain of 36 derived atoms over
    // the same four facts.
    let mut src: String = (0..4).map(step).collect();
    src += "c0 :- a0, a1.\n";
    for j in 1..36 {
        let (p, a, f) = (j - 1, j % 4, (j + 1) % 4);
        src += &format!("c{j} :- c{p}, a{a}, f{a}. c{j} :- c{p}, \\+a{a}, f{f}.\n");
    }
    let gp = ground(&format!("{src}query(c35)."));
    assert!(
        gp.num_derived() >= DERIVED_PER_FACT * gp.num_facts(),
        "{} over {}",
        gp.num_derived(),
        gp.num_facts()
    );
    assert_eq!(candidates(&gp, false), vec![Kind::Closed, laid, Kind::Td],);
    // The smokers program is one recursive component: `smokes` over
    // three people, merged with nothing to be merged with. Queried for
    // everyone, as the benchmark programs are; a query for one person is
    // grounded as the chains of influence from that person
    // (`ground::front::linear`).
    let gp = ground(
        "0.3::stress(X) :- person(X).
                     0.2::influences(X,Y) :- person(X), person(Y).
                     person(p1). person(p2). person(p3).
                     friend(p1,p2). friend(p2,p1). friend(p2,p3). friend(p3,p2).
                     smokes(X) :- stress(X).
                     smokes(X) :- friend(X,Y), influences(Y,X), smokes(Y).
                     query(smokes(p1)). query(smokes(p2)). query(smokes(p3)).",
    );
    assert_eq!(strategies(&gp), vec![Kind::Dynamic]);
    // Transitive closure over a five-node graph, queried from several
    // sources: the shape of the random graphs, whose benchmark programs
    // query a path to every node. One component as well.
    let gp = ground(
        "0.5::e(1,2). 0.5::e(2,3). 0.5::e(3,4). 0.5::e(4,5). 0.5::e(5,1).
                     0.5::e(1,3). 0.5::e(2,5). 0.5::e(3,1). 0.5::e(4,2).
                     p(X,Y) :- e(X,Y). p(X,Y) :- e(X,Z), p(Z,Y).
                     query(p(1,2)). query(p(1,3)). query(p(1,4)). query(p(1,5)).
                     query(p(2,4)). query(p(3,5)). query(p(5,3)).",
    );
    assert_eq!(candidates(&gp, false), vec![Kind::Dynamic]);
}

/// A two-bit adder and a test that its sum is 7: its sum and carry gates
/// read other gates, and the test reads a gate `p` of one rule read once,
/// a view, which the grounder inlines where views are on.
const ADDER: &str = "0.5::x0. 0.5::x1. 0.5::y0. 0.5::y1.
                     s0 :- x0, \\+y0. s0 :- \\+x0, y0.
                     c0 :- x0, y0.
                     t1 :- x1, \\+y1. t1 :- \\+x1, y1.
                     s1 :- t1, \\+c0. s1 :- \\+t1, c0.
                     c1 :- x1, y1. c1 :- t1, c0.
                     p :- s0, s1. seven :- p, c1.
                     query(s0). query(s1). query(c1). query(seven).";

#[test]
fn a_program_built_gate_by_gate_tries_its_own_orders_first() {
    // Both writings of the adder are built gate by gate (`built_of_gates`):
    // where `families:0`'s rewrite ties no table, `program` is the first
    // trial and `program:fanin` the second, and `td` is none; where it
    // ties one, the order is a network's.
    let adder = ADDER;
    // A chain of ors of ands over facts, each read negated by one rule of
    // the next: gates that read facts, none a view, which the grounder
    // keeps, so both writings are the same program.
    let ors = "0.5::f0. 0.5::f1. 0.5::f2. 0.5::f3. 0.5::f4. 0.5::f5. 0.5::f6.
               0.5::f7. 0.5::f8. 0.5::f9. 0.5::f10. 0.5::f11. 0.5::f12.
               a :- f0, f1. a :- f2, f3.
               b :- \\+a, f4. b :- f5, f6.
               c :- \\+b, f7. c :- f8, f9.
               q :- \\+c, f10. q :- f11, f12.
               query(q).";
    // A mux whose rules each read a fact, with a view `g2`: neither
    // writing is, and `program` is no trial.
    let mux = "0.5::f0. 0.5::f1. 0.5::f2. 0.5::f3. 0.5::f4. 0.5::f5.
               g1 :- f0, f1. g1 :- f2, \\+f0.
               g2 :- g1, f3.
               q :- g2, f4. q :- f5, \\+g1.
               query(q).";
    let ground = |src: &str, views: bool| {
        let options = crate::GroundOptions {
            views,
            ..crate::GroundOptions::default()
        };
        crate::ground::ground(
            &crate::syntax::parse_program(src).expect("parses"),
            &options,
        )
        .expect("grounds")
    };
    let network = vec![Kind::Families { search: false }, Kind::Closed, Kind::Td];
    for views in [true, false] {
        let gp = ground(adder, views);
        assert_eq!(gp.stats.inlined, usize::from(views));
        assert_eq!(candidates(&gp, false), program_leads());
        assert_eq!(candidates(&gp, true), network);
        let gp = ground(ors, views);
        assert_eq!(gp.stats.inlined, 0);
        assert_eq!(candidates(&gp, false), program_leads());
        let gp = ground(mux, views);
        assert_eq!(gp.stats.inlined, usize::from(views));
        assert_eq!(candidates(&gp, false), network);
        assert_eq!(candidates(&gp, true), network);
    }
}

#[test]
fn families_0_s_rewrite_settles_the_order_at_the_first_attempt_where_it_matters() {
    // Handed `program`'s order and a network's, `auto` asks `families:0`'s
    // rewrite at the first attempt, `program`'s in the one and
    // `families:0`'s in the other. A network's rewrite ties its tables by
    // clauses, and it goes on in the network's order, `families:0` first
    // and `program:fanin` gone; the adder's ties none, and `program` goes
    // first. A first round of two pairs, so that no trial finishes alone.
    let run = |gp: GroundProgram| {
        let tabled = candidates(&gp, true);
        run_within(
            Programs {
                ground: Arc::new(gp),
                written: None,
                conditioned: None,
                decision: false,
            },
            program_leads(),
            Some(tabled),
            Projection::default(),
            Start {
                first_pairs: 2,
                ..Start::default()
            },
            None,
            false,
        )
        .unwrap()
    };
    let name = |k: Kind| format!("{k} indicators={}", k.indicators_name());
    let network = run(regress(include_str!("../../examples/bn_split.pl")));
    let notes = &network.vtree_notes;
    assert!(
        notes.iter().any(|n| n
            == "turn: families:0 indicators=all ties tables by clauses, asked at program's first attempt"),
        "{notes:#?}"
    );
    let tried = attempts(notes);
    assert_eq!(
        tried.first().cloned(),
        Some(name(Kind::Families { search: false })),
        "{notes:#?}"
    );
    assert!(
        !tried
            .iter()
            .any(|t| *t == name(Kind::Program { fan_in: true })),
        "{notes:#?}"
    );
    let adder = run(regress(ADDER));
    let notes = &adder.vtree_notes;
    assert!(
        notes.iter().any(|n| n
            == "turn: families:0 indicators=all ties no tables by clauses, asked at program's first attempt"),
        "{notes:#?}"
    );
    assert_eq!(
        attempts(notes).first().cloned(),
        Some(name(Kind::Program { fan_in: false })),
        "{notes:#?}"
    );
}

/// The conditioned program goes to the layouts whose order the rules'
/// bodies do not set ([`Kind::conditioned`]); otherwise each trial rewrites
/// the program its layout compiles alone: the program with its views in
/// place for `program`, and the program as ground for the others
/// ([`Programs::of`], [`same_rewrite`]).
#[test]
fn the_conditioned_program_goes_to_the_layouts_the_bodies_do_not_order() {
    let as_ground = Arc::new(regress("0.5::f0. 0.5::f1. q :- f0, f1. query(q)."));
    let written = Arc::new(regress("0.5::f0. 0.5::f1. v :- f0, f1. q :- v. query(q)."));
    let conditioned = Arc::new(regress("0.5::f0. 0.5::f1. q :- f0. q :- f1. query(q)."));
    let program = Kind::Program { fan_in: false };
    let fan_in = Kind::Program { fan_in: true };
    let kinds = [
        Kind::Decision,
        program,
        Kind::Closed,
        Kind::Td,
        fan_in,
        Kind::Families { search: false },
        Kind::Families { search: true },
    ];
    for (kept, decision) in [(true, false), (false, false), (true, true)] {
        let programs = Programs {
            ground: as_ground.clone(),
            written: Some(written.clone()),
            conditioned: kept.then(|| conditioned.clone()),
            decision,
        };
        // Beside a `decision` trial the conditioned program is
        // `decision`'s alone.
        let takes =
            |kind: Kind| kept && kind.conditioned() && (kind == Kind::Decision || !decision);
        let reads = |kind: Kind| {
            let of = programs.of(kind);
            if Arc::ptr_eq(of, &conditioned) {
                "conditioned"
            } else if Arc::ptr_eq(of, &written) {
                "written"
            } else {
                "ground"
            }
        };
        for kind in kinds {
            let expected = if takes(kind) {
                "conditioned"
            } else if kind.views_in_place() {
                "written"
            } else {
                "ground"
            };
            assert_eq!(reads(kind), expected, "{kind} kept {kept} {decision}");
        }
        let alone = kept && !decision;
        assert_eq!(
            reads(program),
            if alone { "conditioned" } else { "written" }
        );
        assert_eq!(
            reads(Kind::Closed),
            if alone { "conditioned" } else { "ground" }
        );
        assert_eq!(reads(fan_in), "ground");
        let (a, b) = (Trial::new(program), Trial::new(fan_in));
        assert!(!same_rewrite(&a, &b, &programs));
    }
}

/// The trials [`candidates`] gives a program built gate by gate with
/// fewer than [`DERIVED_PER_FACT`] derived atoms per fact: `program`
/// leads, `program:fanin` second.
fn program_leads() -> Vec<Kind> {
    vec![
        Kind::Program { fan_in: false },
        Kind::Program { fan_in: true },
        Kind::Families { search: false },
        Kind::Closed,
    ]
}

/// A Dice diamond loop of `steps` steps, unrolled as Dice programs were
/// translated before a loop became recursion over a step index: each
/// step drops the signal with probability 1e-4 on one of its two routes,
/// so that the query keeps it with probability (1 - 0.5e-4)^steps. Its
/// views inlined, each step's two rules read facts of their own, and
/// `auto` gives it no `program` trial (`built_of_gates`); the tests of the turns
/// give it [`program_leads`]' trials, where `program` leads.
fn diamond_loop(steps: usize) -> GroundProgram {
    let mut src = String::from(
        "0.5::route.\n0.0001::drop.\nresult :- \\+route, \\+drop.\nresult_1 :- route.\nresult_1 :- result.\n",
    );
    for i in 1..steps {
        let (prev, mid, next) = (2 * i - 1, 2 * i, 2 * i + 1);
        src += &format!(
            "0.5::route_{i}.\ns2_{i} :- route_{i}, result_{prev}.\ns3_{i} :- \\+route_{i}, result_{prev}.\n0.0001::drop_{i}.\n\
             result_{mid} :- s3_{i}, \\+drop_{i}.\nresult_{next} :- s2_{i}.\nresult_{next} :- result_{mid}.\n"
        );
    }
    src += &format!("query(result_{}).\n", 2 * steps - 1);
    regress(&src)
}

#[test]
fn where_program_leads_it_and_the_next_trials_take_turns() {
    // Each step of the diamond loop reads every earlier one through the
    // step before. Every layout without indicators compiles it in the
    // square of the steps (24 M units under `program` at 400 steps), where
    // `families:0` cuts each step at an indicator and is linear. `program`
    // leads ([`program_leads`]), `program:fanin` lays out the same order
    // and is dropped, and `program` and `families:0` take turns of
    // doubling work from 2^15 units (first pairs of 2^15): one of
    // them finishes (`program`, projected to finish its compile within
    // two doublings, takes its turns ahead), and neither has spent more
    // than the other's work times two to the doublings a projection may
    // move it ahead, and one more for its turn.
    let steps = 400;
    let gp = diamond_loop(steps);
    let run = run_from(
        gp.clone(),
        program_leads(),
        Projection::default(),
        1 << 15,
        tp::DYNAMIC_FIRST_PAIRS,
    )
    .unwrap();
    let notes = &run.vtree_notes;
    assert!(
        [
            Kind::Program { fan_in: false },
            Kind::Families { search: false }
        ]
        .contains(&run.kind),
        "{notes:#?}"
    );
    let work = |t: &str| -> u64 {
        notes
            .iter()
            .filter_map(|n| {
                n.strip_prefix(&format!("trial: {t} indicators="))?
                    .split(", work=")
                    .nth(1)?
                    .split(',')
                    .next()?
                    .parse::<u64>()
                    .ok()
            })
            .sum()
    };
    let turns = attempts(notes);
    assert!(
        turns
            .iter()
            .all(|t| t.starts_with("program") || t.starts_with("families:0")),
        "{notes:#?}"
    );
    assert_eq!(work("program:fanin"), 0, "{notes:#?}");
    let ahead = 2u64 << super::policy::PROJECTED_DOUBLINGS as u32;
    assert!(
        work("program") <= ahead * work("families:0") + (1 << 15),
        "{notes:#?}"
    );
    assert!(
        work("families:0") <= ahead * work("program") + (1 << 15),
        "{notes:#?}"
    );
    let p = run.results.unwrap()[0].probability;
    assert!(
        (p - (1.0 - 0.5e-4f64).powi(steps as i32)).abs() < 1e-12,
        "{p}"
    );
}

#[test]
fn a_turn_whose_target_reaches_the_threshold_reads_its_horizon_from_its_start() {
    let mut t = Trial::new(Kind::Program { fan_in: true });
    t.spent = 3 << 20;
    t.target = 1 << 23;
    assert_eq!(projected_from(&t, FIRST_PAIRS), 1 << 24);
    t.target = 1 << 24;
    assert_eq!(projected_from(&t, FIRST_PAIRS), 0);
}

#[test]
fn a_turn_projected_past_its_horizon_ends_between_components() {
    // At first pairs of 2^4 the first turns are of 2^4 units where
    // `program` leads, and the projection is read from 2^8 units on. The
    // diamond loop's 400 steps are a component each, and `program`'s
    // compile, at the pace of its first components, is projected past its
    // target's three doublings: the turn ends between components, and the
    // trials go on in later turns to the same answer.
    let steps = 400;
    let gp = diamond_loop(steps);
    let run = run_from(
        gp.clone(),
        program_leads(),
        Projection::default(),
        1 << 4,
        tp::DYNAMIC_FIRST_PAIRS,
    )
    .unwrap();
    let notes = &run.vtree_notes;
    let projected: Vec<_> = notes
        .iter()
        .filter(|n| n.starts_with("trial: ") && n.contains(", projected, "))
        .collect();
    assert!(!projected.is_empty(), "{notes:#?}");
    // Each stopped where the work its trial had spent, for the components
    // left, went past its horizon, and after the projection's first read.
    for n in &projected {
        let reach: f64 = n
            .split(", reach 2^")
            .nth(1)
            .and_then(|r| r.split(',').next())
            .and_then(|r| r.parse().ok())
            .unwrap_or_else(|| panic!("{n}"));
        assert!(reach > 8.0 + PROJECTED_DOUBLINGS, "{n}");
    }
    let p = run.results.unwrap()[0].probability;
    assert!(
        (p - (1.0 - 0.5e-4f64).powi(steps as i32)).abs() < 1e-12,
        "{p}"
    );
}

#[test]
fn a_cnf_of_several_units_with_copies_takes_no_families_trial() {
    // Two facts made equal, one a copy of the other that a clause
    // reads, and a clause sharing no fact with the rest, kept as P(e)
    // keeps it.
    let program = crate::syntax::parse_program(include_str!(
        "../../tests/regress/condition_copies_units.pl"
    ))
    .unwrap();
    let gp = crate::ground::ground(
        &program,
        &crate::GroundOptions {
            detach: false,
            ..crate::GroundOptions::default()
        },
    )
    .unwrap();
    assert_eq!(gp.stats.conditioned.merged, 1);
    assert!(!shape::nothing_to_order(&gp) && shape::clauses_over_facts(&gp));
    assert_eq!(
        candidates(&gp, false),
        vec![Kind::Td, Kind::Dynamic, Kind::Closed]
    );
}

/// `closed` with `td` after it, for a program of facts alone, so that
/// `closed` runs within the rounds' bounds: `td` is left out of a
/// program with no rules, and `candidates` puts it first for one, which
/// leaves `closed` alone and run without bounds.
fn closed_then_td() -> Vec<Kind> {
    vec![Kind::Closed, Kind::Td]
}

#[test]
fn a_small_compile_cannot_win_before_its_evidence_fits() {
    const N: usize = 40;
    let mut source = String::new();
    // Each observed fact queried, so that the evidence is not dropped
    // as detached (src/ground/finish/detach.rs).
    for i in 0..N {
        source.push_str(&format!("0.5::f({i}).\nquery(f({i})).\n"));
        if i < N - 1 {
            source.push_str(&format!("evidence(f({i}),true).\n"));
        }
    }
    source.push_str(&format!("query(\\+f({})).\n", N - 1));
    let gp = regress(&source);
    // The smallest first turn, which the compile must outgrow: a library
    // that charges less work for it would let a larger one finish it.
    let run = run_from(
        gp.clone(),
        closed_then_td(),
        Projection::default(),
        1,
        tp::DYNAMIC_FIRST_PAIRS,
    )
    .unwrap();
    assert!(run.attempts > 1);
    assert!(
        run.vtree_notes
            .iter()
            .any(|n| n.contains("phase=query") && !n.contains("finished"))
    );
    assert!(!run.kind.indicators());
    let answers = run.results.unwrap();
    assert_eq!(answers.len(), N + 1);
    for (i, r) in answers.iter().enumerate() {
        let expected = if i < N - 1 { 1.0 } else { 0.5 };
        assert!((r.probability - expected).abs() < 1e-12, "{r:?}");
    }
}

/// Turns grow by one work unit, so where one ends depends on what the
/// library charges for each step; across chains of 11 to 40 facts some turn
/// ends before a join.
#[test]
fn a_turn_ended_before_a_join_is_charged_its_estimate_and_answers_alike() {
    let mut ended_before = 0;
    for n in 11..=40 {
        let mut source = String::new();
        for i in 0..n {
            source.push_str(&format!("0.5::f({i}).\nquery(f({i})).\n"));
            if i < n - 1 {
                source.push_str(&format!("evidence(f({i}),true).\n"));
            }
        }
        source.push_str(&format!("query(\\+f({})).\n", n - 1));
        let gp = regress(&source);
        let run = bounded_alone_on(&gp, Kind::Closed, true);
        if run.vtree_notes.iter().any(|n| n.contains("charged ahead")) {
            ended_before += 1;
        }
        let answers = run.results.unwrap();
        assert_eq!(answers.len(), n + 1);
        for (i, r) in answers.iter().enumerate() {
            let expected = if i < n - 1 { 1.0 } else { 0.5 };
            assert!((r.probability - expected).abs() < 1e-12, "{n} facts: {r:?}");
        }
    }
    assert!(ended_before > 0, "no turn ended before a join");
}

#[test]
fn competing_rewrites_preserve_the_problog_posteriors() {
    let gp = regress(include_str!("../../examples/bn_split.pl"));
    let expected = [
        ("a(x)", 0.1395817),
        ("a(y)", 0.6352757),
        ("b(z)", 0.34526339),
        ("c(p)", 0.73280394),
        ("c(q)", 0.20266189),
        ("e(t)", 0.39609663),
    ];
    let run = run_from(
        gp.clone(),
        candidates(&gp, false),
        Projection::default(),
        2,
        tp::DYNAMIC_FIRST_PAIRS,
    )
    .unwrap();
    assert!(
        run.attempts > 4,
        "the program must exercise multiple bounded trials"
    );
    assert_turns(&run.vtree_notes, &candidates(&gp, false));
    let answers = run.results.unwrap();
    assert_eq!(answers.len(), expected.len());
    for (name, p) in expected {
        let got = answers
            .iter()
            .find(|r| r.atom.to_string() == name)
            .unwrap()
            .probability;
        assert!((got - p).abs() < 1e-7, "{name}: {got} versus ProbLog {p}");
    }
}

#[test]
fn a_trial_with_indicators_ties_tables_by_clauses() {
    let gp = regress(include_str!("../../examples/bn_split.pl"));
    let rewritten: Vec<_> = candidates(&gp, false)
        .into_iter()
        .filter(|k| k.indicators())
        .collect();
    assert!(!rewritten.is_empty());
    let expected = [
        ("a(x)", 0.1395817),
        ("a(y)", 0.6352757),
        ("b(z)", 0.34526339),
        ("c(p)", 0.73280394),
        ("c(q)", 0.20266189),
        ("e(t)", 0.39609663),
    ];
    let run = run_from(
        gp.clone(),
        rewritten.clone(),
        Projection::default(),
        4,
        tp::DYNAMIC_FIRST_PAIRS,
    )
    .unwrap();
    assert!(run.kind.indicators());
    // Some reader's link is observed false as clauses.
    let links = run.ground.encoding.links();
    assert!(
        run.ground
            .evidence
            .iter()
            .any(|&(_, a, value)| !value && a.is_some_and(|a| links.contains(&a)))
    );
    let answers = run.results.unwrap();
    for (name, p) in expected {
        let got = answers
            .iter()
            .find(|r| r.atom.to_string() == name)
            .unwrap()
            .probability;
        assert!((got - p).abs() < 1e-7, "{name}: {got} versus ProbLog {p}");
    }
}

/// Trial `strategy` on `gp` written without its linear recursion, in
/// attempts held to the bounds a trial gets beside others, round after
/// round from two pairs. A trial alone runs unbounded, so this is how a
/// test makes one resume.
fn bounded_alone(gp: &GroundProgram, strategy: Kind) -> Run {
    bounded_alone_on(gp, strategy, false)
}

/// [`bounded_alone`], each turn the rent before the families search
/// ([`Bounds::rent`]) where `rent`, its turns then from one unit up, a
/// unit longer each, so that some turn ends inside a join's estimate.
fn bounded_alone_on(gp: &GroundProgram, strategy: Kind, rent: bool) -> Run {
    let programs = Programs {
        ground: Arc::new(ground::without_linear_recursion(gp.clone())),
        written: None,
        conditioned: None,
        decision: false,
    };
    let mut trials = vec![Trial::new(strategy)];
    let mut ledger = Ledger::default();
    assert!(prepare(&mut trials, 0, &programs, &mut ledger).unwrap());
    let mut bounds = Bounds {
        work: if rent { 1 } else { 2 * WORK_PER_PAIR },
        projected_from: u64::MAX,
        horizon: f64::INFINITY,
        rent,
    };
    loop {
        match attempt(
            &mut trials[0],
            Some(bounds),
            Projection::default(),
            0,
            None,
            &mut ledger,
        ) {
            Ok((results, sizes)) => return finish(&mut trials[0], results, sizes, ledger),
            Err(e) => match Stop::of(&e) {
                Some(Stop::Work) if rent => bounds.work += 1,
                Some(Stop::Work) => bounds.work *= 2,
                Some(Stop::Projected) | None => panic!("{strategy}: {e:?}"),
            },
        }
    }
}

#[test]
fn a_program_with_nothing_to_order_matches_problog_round_after_round() {
    // One component, its recursion linear: the one trial is dynamic,
    // and it compiles the program written without recursion; so does
    // `closed`. Each is held to the bounds of a trial that shares the
    // rounds ([`bounded_alone`]), from two pairs up, and fails attempt
    // after attempt before it fits. `dynamic`, searching from the
    // first step, resumes each attempt on the vtree the one before it
    // left, and only there are its formulas what they were; `closed`
    // resumes the components the one before finished.
    let source = "0.6::edge(1,2). 0.5::edge(2,3). 0.7::edge(3,1). 0.4::edge(3,4). 0.8::edge(4,5).
        0.3::edge(5,3). 0.6::edge(5,6). 0.5::edge(6,4). 0.4::edge(2,6). 0.3::edge(6,1).
        0.5::edge(4,7). 0.6::edge(7,2). 0.4::edge(7,5). 0.7::edge(1,5).
        path(X,Y) :- edge(X,Y).
        path(X,Y) :- edge(X,Z), path(Z,Y).
        query(path(1,2)). query(path(1,3)). query(path(1,4)). query(path(1,5)). query(path(1,6)). query(path(1,7)).";
    let gp = regress(source);
    assert_eq!(candidates(&gp, false), vec![Kind::Dynamic]);
    // ProbLog 2.3.0.
    let expected = [0.632256, 0.460356, 0.399624, 0.754432, 0.5716992, 0.199812];
    for trial in [Kind::Dynamic, Kind::Closed] {
        let run = bounded_alone(&gp, trial);
        assert!(run.attempts > 1, "{trial}: one attempt");
        assert!(
            run.ground.atoms().iter().any(|a| &*a.name == "$via"),
            "{trial}: no label atoms"
        );
        if trial.is_dynamic() {
            let search = run.stats.search.as_ref().unwrap();
            assert!(search.searches > 0, "{trial}: {search:?}");
        }
        let answers = run.results.unwrap();
        assert_eq!(answers.len(), expected.len());
        for (r, p) in answers.iter().zip(expected) {
            assert!(
                (r.probability - p).abs() < 1e-7,
                "{trial}: {r:?} versus ProbLog {p}"
            );
        }
    }
}

#[test]
fn a_trial_alone_runs_in_one_unbounded_attempt() {
    // The program above, whose one trial is dynamic: under a first
    // bound of two pairs it finishes in one last attempt,
    // with ProbLog's answers.
    let source = "0.6::edge(1,2). 0.5::edge(2,3). 0.7::edge(3,1). 0.4::edge(3,4). 0.8::edge(4,5).
        0.3::edge(5,3). 0.6::edge(5,6). 0.5::edge(6,4). 0.4::edge(2,6). 0.3::edge(6,1).
        0.5::edge(4,7). 0.6::edge(7,2). 0.4::edge(7,5). 0.7::edge(1,5).
        path(X,Y) :- edge(X,Y).
        path(X,Y) :- edge(X,Z), path(Z,Y).
        query(path(1,2)). query(path(1,3)). query(path(1,4)). query(path(1,5)). query(path(1,6)). query(path(1,7)).";
    let gp = regress(source);
    let run = run_from(
        gp.clone(),
        candidates(&gp, false),
        Projection::default(),
        2,
        0,
    )
    .unwrap();
    assert_eq!(run.attempts, 1, "{:?}", run.vtree_notes);
    assert!(
        run.vtree_notes
            .iter()
            .any(|n| n.starts_with("trial: dynamic") && n.contains(", alone, ")),
        "{:?}",
        run.vtree_notes
    );
    // ProbLog 2.3.0.
    let expected = [0.632256, 0.460356, 0.399624, 0.754432, 0.5716992, 0.199812];
    for (r, p) in run.results.unwrap().iter().zip(expected) {
        assert!((r.probability - p).abs() < 1e-7, "{r:?} versus ProbLog {p}");
    }
}

#[test]
fn a_dynamic_trial_compiles_primal_and_the_others_dual() {
    // The programs as written: the chain below, its views inlined, is
    // one rule (`GroundOptions::views`).
    let options = crate::GroundOptions {
        views: false,
        ..crate::GroundOptions::default()
    };
    let run = |source: &str| {
        let gp = crate::ground::ground(&crate::syntax::parse_program(source).unwrap(), &options)
            .unwrap();
        crate::solve_ground(gp, &crate::Options::default()).unwrap()
    };
    // Reachability over a graph with cycles: one component, one trial,
    // dynamic.
    let graph = "0.6::edge(1,2). 0.5::edge(2,3). 0.7::edge(3,1). 0.4::edge(3,4). 0.8::edge(4,5).
        0.3::edge(5,3). 0.6::edge(5,6). 0.5::edge(6,4). 0.4::edge(2,6). 0.3::edge(6,1).
        path(X,Y) :- edge(X,Y).
        path(X,Y) :- edge(X,Z), path(Z,Y).
        query(path(1,3)). query(path(1,5)). query(path(1,6)).";
    // ProbLog 2.3.0.
    let expected = [0.3144, 0.1728, 0.27456];
    let r = run(graph);
    assert!(r.kind.is_dynamic(), "{}", r.kind);
    assert_eq!(r.kind.formulation(), tp::Formulation::Primal);
    for (q, p) in r.results.unwrap().iter().zip(expected) {
        assert!((q.probability - p).abs() < 1e-7, "{q:?} versus ProbLog {p}");
    }
    // A chain of components has an order to search, and its trials
    // compile under the dual.
    let r = run("0.5::a. 0.5::b. 0.5::c. p :- a. q :- p, b. r :- q, c. query(r).");
    assert!(!r.kind.is_dynamic(), "{}", r.kind);
    assert_eq!(r.kind.formulation(), tp::Formulation::Dual);
    assert!((r.results.unwrap()[0].probability - 0.125).abs() < 1e-12);
}

#[test]
fn a_families_trial_within_an_eighth_of_its_estimate_has_spent_its_bet() {
    let estimated = |kind, spent| {
        let mut t = Trial::new(kind);
        t.estimate = Some(vtree::Estimate {
            pairs: 100.0,
            search_units: 0,
        });
        t.spent = spent;
        spent_bet(&t)
    };
    let laid = Kind::Families { search: false };
    let bet = 100 * WORK_PER_ESTIMATED_PAIR;
    assert!(!estimated(laid, bet - bet / 8));
    assert!(estimated(laid, bet - bet / 8 + 1));
    assert!(estimated(
        Kind::Families { search: true },
        bet - bet / 8 + 1
    ));
    assert!(!estimated(Kind::Closed, bet + 1));
    assert!(!spent_bet(&Trial {
        spent: u64::MAX,
        ..Trial::new(laid)
    }));
}

/// A families trial laid out with an estimate of `pairs`, of `weight`,
/// having spent `spent`.
fn with_estimate(kind: Kind, pairs: f64, weight: u64, spent: u64) -> Trial {
    let mut t = Trial::new(kind);
    t.estimate = Some(vtree::Estimate {
        pairs,
        search_units: 0,
    });
    (t.weight, t.spent) = (weight, spent);
    t
}

#[test]
fn a_weighted_families_attempt_spends_no_more_than_its_estimate_allows() {
    let laid = Kind::Families { search: false };
    let w = 100 * WORK_PER_ESTIMATED_PAIR;
    // Weighted, it may spend what is left of the estimate's work, at least
    // one unit, so that the attempt ends past it and the weight goes.
    assert_eq!(
        bet_left(&with_estimate(laid, 100.0, FAMILIES_WEIGHT, 0), 1 << 31),
        w
    );
    assert_eq!(
        bet_left(&with_estimate(laid, 100.0, FAMILIES_WEIGHT, w - 5), 1 << 31),
        5
    );
    assert_eq!(
        bet_left(&with_estimate(laid, 100.0, FAMILIES_WEIGHT, w), 1 << 31),
        1
    );
    // The turn's own bound holds where it is the smaller.
    assert_eq!(
        bet_left(&with_estimate(laid, 100.0, FAMILIES_WEIGHT, 0), 10),
        10
    );
    // Unweighted, past its estimate, or without one, only the turn bounds it.
    assert_eq!(
        bet_left(&with_estimate(laid, 100.0, 1, 0), 1 << 31),
        1 << 31
    );
    assert_eq!(
        bet_left(&with_estimate(laid, 100.0, FAMILIES_WEIGHT, w + 1), 1 << 31),
        1 << 31
    );
    let unlaid = Trial {
        weight: FAMILIES_WEIGHT,
        ..Trial::new(laid)
    };
    assert_eq!(bet_left(&unlaid, 1 << 31), 1 << 31);
    // Another trial's weight is no bet on an estimate.
    let decision = Trial {
        weight: FAMILIES_WEIGHT,
        ..Trial::new(Kind::Decision)
    };
    assert_eq!(bet_left(&decision, 1 << 31), 1 << 31);
}

#[test]
fn a_weighted_trials_horizon_is_that_of_its_level() {
    let at = |weight, target| {
        let mut t = Trial::new(Kind::Decision);
        (t.weight, t.target) = (weight, target);
        horizon(&t)
    };
    assert_eq!(at(1, 1 << 28), 28.0 + PROJECTED_DOUBLINGS);
    assert_eq!(
        at(FAMILIES_WEIGHT, FAMILIES_WEIGHT << 28),
        28.0 + PROJECTED_DOUBLINGS
    );
    assert_eq!(at(FAMILIES_WEIGHT, 1 << 34), 31.0 + PROJECTED_DOUBLINGS);
}

#[test]
fn a_turn_after_a_projected_stop_reads_its_horizon_from_twice_what_it_spent() {
    // bb_zeroone_w2_w21's `program:fanin`: stopped at 2^24.33 units in its
    // turn of 2^25, its target doubled to 2^26.
    let mut t = Trial::new(Kind::Program { fan_in: true });
    (t.target, t.spent) = (1 << 26, 21 << 20);
    assert_eq!(horizon(&t), 26.0 + PROJECTED_DOUBLINGS);
    t.stopped_projected = true;
    assert!(close(
        Some(horizon(&t)),
        (42.0f64 * 1024.0 * 1024.0).log2() + PROJECTED_DOUBLINGS
    ));
    // Stopped past half its target, it reads from its target.
    t.spent = 40 << 20;
    assert_eq!(horizon(&t), 26.0 + PROJECTED_DOUBLINGS);
}

#[test]
fn a_trial_that_loses_its_bet_at_a_kept_step_takes_its_turns_at_its_level() {
    // A weighted families trial at its first target, stopped by the bet
    // just past its estimate's work, beside an unweighted trial at its
    // first target.
    let laid = Kind::Families { search: false };
    let w = 100 * WORK_PER_ESTIMATED_PAIR;
    let first = 1u64 << 28;
    let stopped = |lost| {
        let mut t = with_estimate(laid, 100.0, FAMILIES_WEIGHT, w + 1);
        (t.target, t.lost) = (FAMILIES_WEIGHT * first, lost);
        assert!(spent_bet(&t));
        t.lose_weight();
        t
    };
    let level = Trial {
        target: first,
        ..Trial::new(Kind::Closed)
    };
    // Stopped at a step it kept, it lost nothing: the bet ended the
    // attempt before its turn did, and it takes its next turn at the
    // other's level, not three doublings behind it (Circulette's mac5,
    // whose `families:0` answers in 2.7e8 units where `closed` took 5.6e9).
    let kept = stopped(0);
    assert_eq!((kept.weight, kept.target), (1, first));
    assert_eq!(kept.key(0.0), level.key(0.0));
    // Where the guard cut an operation short, that operation outgrew the
    // whole bet: the trial keeps its target (Roulette's caesar).
    let cut = stopped(w);
    assert_eq!((cut.weight, cut.target), (1, FAMILIES_WEIGHT * first));
    // Where the turn's end cut it short, it resumes at the other's level,
    // its target at least twice what it will have spent once it has done
    // that step again (dog_pedigree).
    let mut once = with_estimate(laid, 100.0, FAMILIES_WEIGHT, w + 1);
    (once.target, once.lost, once.cut_once) = (FAMILIES_WEIGHT * first, w, true);
    once.lose_weight();
    assert_eq!((once.weight, once.target), (1, first));
    once.target = FAMILIES_WEIGHT * first;
    (once.weight, once.lost) = (FAMILIES_WEIGHT, first);
    once.lose_weight();
    assert_eq!(once.target, 4 * first);
    assert_eq!(
        cut.key(0.0),
        level.key(0.0) + (FAMILIES_WEIGHT as f64).log2()
    );
    // Its target stays past what it has spent.
    let mut spent = with_estimate(laid, 100.0, FAMILIES_WEIGHT, 3 * first);
    spent.target = FAMILIES_WEIGHT * first;
    spent.lose_weight();
    assert_eq!((spent.weight, spent.target), (1, 4 * first));
}

#[test]
fn a_families_trial_that_would_not_search_builds_no_searched_layout() {
    let gp = regress(include_str!("../../examples/bn_split.pl"));
    let programs = Programs {
        ground: Arc::new(ground::without_linear_recursion(gp)),
        written: None,
        conditioned: None,
        decision: false,
    };
    let mut trials = vec![Trial::new(Kind::Families { search: false })];
    let mut ledger = Ledger::default();
    assert!(prepare(&mut trials, 0, &programs, &mut ledger).unwrap());
    assert!(trials[0].estimate.is_some_and(|e| e.search_units == 0));
    let notes = ledger.notes.len();
    search_families(&mut trials, 1 << 28, &programs, &mut ledger).unwrap();
    assert_eq!(trials[0].kind, Kind::Families { search: false });
    assert_eq!(ledger.notes.len(), notes);
    // The layout it would have built is `families:0`'s.
    let (searched, _) = vtree::build(
        trials[0].ground.as_ref().unwrap(),
        trials[0].deps.as_deref().unwrap(),
        Kind::Families { search: true },
    )
    .unwrap();
    assert!(same_layout(trials[0].built.as_ref().unwrap(), &searched));
}

#[test]
fn the_searched_layout_is_due_only_once_its_charge_is_spent() {
    // The race builds the searched layout at one point: after the attempt
    // of `families:0` that spends what the search charges. A network's
    // rewrite ties its tables by clauses, and with an estimate past what
    // its turn may hold the search is due from its charge on; UW-CSE's ties
    // none, and the search is never due, whatever the trial spends.
    let laid_out = |source: &str| {
        let programs = Programs {
            ground: Arc::new(ground::without_linear_recursion(regress(source))),
            written: None,
            conditioned: None,
            decision: false,
        };
        let mut trials = vec![Trial::new(Kind::Families { search: false })];
        let mut ledger = Ledger::default();
        assert!(prepare(&mut trials, 0, &programs, &mut ledger).unwrap());
        let mut t = trials.pop().unwrap();
        t.estimate = Some(vtree::Estimate {
            pairs: 1e12,
            search_units: 1 << 30,
        });
        t.target = 1 << 28;
        t
    };
    let charge = (1 << 30) / SEARCH_UNITS_PER_WORK;
    let mut network = laid_out(include_str!("../../examples/bn_split.pl"));
    assert!(ties_tables_by_clauses(&network));
    assert_eq!(search_charge(&network), Some(charge));
    network.spent = charge - 1;
    assert!(!search_due(&network));
    network.spent = charge;
    assert!(search_due(&network));
    // Retired for memory before it has spent the charge, it would never
    // spend the rest: the search is due then.
    network.spent = 1;
    network.retire();
    assert!(search_due(&network));
    let mut relational = laid_out(include_str!("../../examples/uwcse.pl"));
    assert!(!ties_tables_by_clauses(&relational));
    relational.spent = u64::MAX;
    assert!(!search_due(&relational));
    relational.retire();
    assert!(!search_due(&relational));
}

#[test]
fn a_grid_answers_round_after_round() {
    // Reachability across a 4 × 4 grid, as tests/it/layouts/grid.rs builds
    // it, under a first round of two pairs. ProbLog 2.3.0 gives
    // 0.13566659, and the frontier program of tests/it/layouts/grid.rs
    // 0.13566659244461016.
    let n = 4;
    let edge = |k: usize, down: bool| ((2 * k + down as usize) * 37 % 89 + 5) as f64 / 100.0;
    let mut source = String::new();
    for i in 0..n {
        for j in 0..n {
            let k = i * n + j;
            if j + 1 < n {
                source += &format!("{}::edge(n{i}_{j},n{i}_{}).\n", edge(k, false), j + 1);
            }
            if i + 1 < n {
                source += &format!("{}::edge(n{i}_{j},n{}_{j}).\n", edge(k, true), i + 1);
            }
        }
    }
    source +=
        "path(X,Y) :- edge(X,Y).\npath(X,Y) :- edge(X,Z), path(Z,Y).\nquery(path(n0_0,n3_3)).\n";
    let gp = regress(&source);
    let run = run_from(
        gp.clone(),
        candidates(&gp, false),
        Projection::default(),
        2,
        tp::DYNAMIC_FIRST_PAIRS,
    )
    .unwrap();
    assert!(run.attempts > 1);
    assert_turns(&run.vtree_notes, &candidates(&gp, false));
    let answers = run.results.unwrap();
    assert!(
        (answers[0].probability - 0.13566659244461016).abs() < 1e-12,
        "{:?}",
        answers[0]
    );
}

#[test]
fn a_markov_network_answers_round_after_round() {
    // A Markov network over six binary x and six binary y with a factor
    // on each pair (x_i, y_j), written as the network reader writes one,
    // under a first round of two pairs: `families:0`'s evidence takes
    // 2048.
    let n = 6;
    let mut source = String::new();
    for t in 0..2 * n {
        let v = if t < n {
            format!("x{t}")
        } else {
            format!("y{}", t - n)
        };
        let k = 10 + 8 * ((7 * t + 3) % 11);
        source += &format!("0.{k:02}::{v}(v_0); 0.{:02}::{v}(v_1).\n", 100 - k);
    }
    for i in 0..n {
        for j in 0..n {
            let f = i * n + j;
            let w = 5 + 7 * ((5 * i + 3 * j + 1) % 13);
            for (a, b) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                let weight = if (a == b) == ((i + j) % 2 == 0) {
                    format!("0.{w:02}::")
                } else {
                    String::new()
                };
                source += &format!("{weight}f{f}(ok) :- x{i}(v_{a}), y{j}(v_{b}).\n");
            }
            source += &format!("evidence(f{f}(ok)).\n");
        }
    }
    for j in 0..n {
        source += &format!("query(y{j}(v_1)).\n");
    }
    let gp = regress(&source);
    let run = run_from(
        gp.clone(),
        candidates(&gp, false),
        Projection::default(),
        2,
        tp::DYNAMIC_FIRST_PAIRS,
    )
    .unwrap();
    assert!(run.attempts > 1);
    assert_turns(&run.vtree_notes, &candidates(&gp, false));
    // By enumeration of the 4096 worlds; ProbLog 2.3.0 agrees to the
    // eight digits it prints, one query at a time.
    let expected = [
        0.4655495472923504,
        0.5317696857456016,
        0.47636259024250643,
        0.6998651074612225,
        0.45981911579427037,
        0.5368963839653353,
    ];
    let answers = run.results.unwrap();
    assert_eq!(answers.len(), n);
    for (j, (r, p)) in answers.iter().zip(expected).enumerate() {
        assert_eq!(r.atom.to_string(), format!("y{j}(v_1)"));
        assert!((r.probability - p).abs() < 1e-12, "{r:?} against {p}");
    }
}

#[test]
fn the_shared_noisy_or_network_answers_round_after_round() {
    // Under a first round of eight pairs, the trials listed so that `td`
    // does not come first. ProbLog 2.3.0.
    let gp = regress(include_str!("../../tests/regress/noisy_or_shared.pl"));
    let trials = vec![Kind::Dynamic, Kind::Closed, Kind::Td];
    let run = run_from(
        gp,
        trials.clone(),
        Projection::default(),
        8,
        tp::DYNAMIC_FIRST_PAIRS,
    )
    .unwrap();
    assert!(run.attempts > 1);
    assert_turns(&run.vtree_notes, &trials);
    let noisy_or = [
        0.017102703623876402,
        0.047666462243650835,
        0.4864437251327412,
        0.036335917991856474,
        0.18418349718033797,
        0.3911484812873504,
        0.825511143943469,
        0.030648119100867094,
    ];
    let answers = run.results.unwrap();
    assert_eq!(answers.len(), noisy_or.len());
    for (i, (r, p)) in answers.iter().zip(noisy_or).enumerate() {
        assert_eq!(r.atom.to_string(), format!("disease(d{i})"));
        assert!((r.probability - p).abs() < 1e-8, "{r:?} against {p}");
    }
}

#[test]
fn a_noisy_or_network_from_the_literature_answers_round_after_round() {
    // noisyor15_22 of the programs from the literature under a first
    // round of 256 pairs. [`scripts/lit_exact.py`](https://github.com/Tractables/tddlog/blob/baselines/scripts/lit_exact.py); ProbLog 2.3.0 agrees to
    // the eight digits it prints, one query at a time.
    let gp = regress(include_str!("../../tests/regress/noisyor15_22.pl"));
    let run = run_from(
        gp.clone(),
        candidates(&gp, false),
        Projection::default(),
        256,
        tp::DYNAMIC_FIRST_PAIRS,
    )
    .unwrap();
    assert!(run.attempts > 1);
    assert_turns(&run.vtree_notes, &candidates(&gp, false));
    let expected = [
        0.02061970492365235,
        0.9064593852653364,
        0.4826818953335637,
        0.16321971769033045,
        0.22367375497784964,
        0.04255030926874283,
        0.4484375961547964,
        0.01151275859156349,
        0.8716836788951766,
        0.9782458408739202,
        0.7306036455854469,
        0.11661510033660244,
        0.7432533855001254,
        0.00696468820956061,
        0.05062260203705159,
    ];
    let answers = run.results.unwrap();
    assert_eq!(answers.len(), expected.len());
    for (i, (r, p)) in answers.iter().zip(expected).enumerate() {
        assert_eq!(r.atom.to_string(), format!("disease(d{i})"));
        assert!((r.probability - p).abs() < 1e-9, "{r:?} against {p}");
    }
}

#[test]
fn mastermind_answers_round_after_round() {
    // mastermind3_4_3 under a first round of 256 pairs.
    // [`scripts/lit_exact.py`](https://github.com/Tractables/tddlog/blob/baselines/scripts/lit_exact.py); ProbLog 2.3.0 gives the same, one query at a
    // time.
    let gp = regress(include_str!("../../tests/regress/mastermind3_4_3.pl"));
    let run = run_from(
        gp.clone(),
        candidates(&gp, false),
        Projection::default(),
        256,
        tp::DYNAMIC_FIRST_PAIRS,
    )
    .unwrap();
    assert!(run.attempts > 1);
    assert_turns(&run.vtree_notes, &candidates(&gp, false));
    let expected = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.5, 0.5, 0.0, 0.5, 0.5, 0.0];
    let answers = run.results.unwrap();
    assert_eq!(answers.len(), expected.len());
    for (r, p) in answers.iter().zip(expected) {
        assert!((r.probability - p).abs() < 1e-9, "{r:?} against {p}");
    }
}

#[test]
fn a_lost_query_operation_is_not_lost_again_under_the_same_bounds() {
    // UW-CSE with four students under a first round of 128 pairs: the
    // compiled `families:0` trial loses evidence conjunctions in flight
    // to the round's work. No attempt repeats a stopped one under the
    // same bounds after the same work, which would lose
    // the same operation twice: every round doubles both. ProbLog:
    // 0.094006751.
    let source = include_str!("../../examples/uwcse.pl")
        .replace("student(s2).", "student(s2).\nstudent(s3).\nstudent(s4).");
    let gp = regress(&source);
    let run = run_from(
        gp.clone(),
        candidates(&gp, false),
        Projection::default(),
        128,
        tp::DYNAMIC_FIRST_PAIRS,
    )
    .unwrap();
    let stopped: Vec<String> = run
        .vtree_notes
        .iter()
        .filter(|n| {
            n.starts_with("trial: ")
                && n.contains(", phase=query, ")
                && n.contains(", stopped, ")
                && !n.contains(", work=0,")
        })
        .map(|n| n.rsplit_once(", ").unwrap().0.to_string())
        .collect();
    for (k, a) in stopped.iter().enumerate() {
        assert!(
            !stopped[..k].contains(a),
            "{a} twice in {:#?}",
            run.vtree_notes
        );
    }
    let answers = run.results.unwrap();
    assert!(
        (answers[0].probability - 0.094006751).abs() < 1e-8,
        "{:?}",
        answers[0]
    );
}

#[test]
fn a_dynamic_trial_resumes_on_the_vtree_it_reached() {
    // The graph above plus `edge(6,5)`, with `path(6,7)` observed
    // false, two components. Searching from the min-fill vtree, an
    // attempt gets past its first step, a round or a component,
    // searches and stops, and the next resumes on the vtree the search
    // reached. A search stopped part way keeps its moves, and the
    // backend must follow them, or the next attempt fails with a vtree
    // mismatch. The extra edge gives the search moves to accept within
    // its budget (with `edge(3,6)` instead it keeps none since the pool
    // search charges its reductions). The answers enumerate the 2^15
    // worlds and are ProbLog's, one query at a time.
    let source = "0.6::edge(1,2). 0.5::edge(2,3). 0.7::edge(3,1). 0.4::edge(3,4). 0.8::edge(4,5).
        0.3::edge(5,3). 0.6::edge(5,6). 0.5::edge(6,4). 0.4::edge(2,6). 0.3::edge(6,1).
        0.5::edge(4,7). 0.6::edge(7,2). 0.4::edge(7,5). 0.7::edge(1,5). 0.5::edge(6,5).
        path(X,Y) :- edge(X,Y).
        path(X,Y) :- edge(X,Z), path(Z,Y).
        evidence(path(6,7), false).
        query(path(1,2)). query(path(1,3)). query(path(1,4)). query(path(1,5)). query(path(1,6)). query(path(1,7)).";
    let gp = regress(source);
    let expected = [
        0.598734046294,
        0.438719152721,
        0.308003226941,
        0.763568996546,
        0.567766038516,
        0.031710899199,
    ];
    let run = bounded_alone(&gp, Kind::Dynamic);
    let search = run.stats.search.as_ref().unwrap();
    assert!(search.accepts > 0, "{search:?}");
    let resumed = run.vtree_notes.iter().any(|n| {
        let stopped = n.contains(", size,") || n.contains(", stopped,");
        let past_first = n
            .split("components ")
            .nth(1)
            .is_some_and(|c| !c.starts_with("0/"))
            || n.split(" at round ")
                .nth(1)
                .and_then(|r| r.split(',').next()?.parse::<usize>().ok())
                .is_some_and(|r| r >= 2);
        stopped && (n.contains("phase=query") || past_first)
    });
    assert!(
        resumed,
        "no attempt stopped past its first step: {:?}",
        run.vtree_notes
    );
    let answers = run.results.unwrap();
    assert_eq!(answers.len(), expected.len());
    for (r, p) in answers.iter().zip(expected) {
        assert!((r.probability - p).abs() < 1e-9, "{r:?} versus {p}");
    }
}

#[test]
fn query_counting_obeys_the_batch_work_limit() {
    // The compile counts `q`; the query phase counts the literal of `a`.
    let source = "0.5::a. 0.4::b. q :- a,b. query(q). query(a).";
    let gp = regress(source);
    let (
        vtree::Layout {
            vtree: tree, order, ..
        },
        _,
    ) = vtree::build(&gp, &Deps::of(&gp), Kind::Closed).unwrap();
    tree.context().run(|engine| {
        let backend = tp::TddBackend::new(engine, tree.clone());
        let mut compiled = tp::compile(
            &gp,
            tp::fact_variables(&gp, &order),
            tp::Formulation::Dual,
            &backend,
            Projection::default(),
        )
        .unwrap();
        let stopped = LimitConfig::none().with_stop_rules(
            StopRules::default()
                .with_unconditional(Some(StopAt::WorkUnits(engine.limits().work_units()))),
        );
        {
            let _guard = engine.limits().scope(stopped);
            assert!(matches!(
                query::query_probabilities(&gp, &backend, &mut compiled),
                Err(tp::CompileError::Tdd(tididi::OperationError::Stopped))
            ));
        }
        let (answers, _) = query::query_probabilities(&gp, &backend, &mut compiled).unwrap();
        let answers = answers.unwrap();
        assert!((answers[0].probability - 0.2).abs() < 1e-12);
        assert!((answers[1].probability - 0.5).abs() < 1e-12);
    });
}

/// The ground program of a regression program in `tests/regress/`.
fn regress(source: &str) -> GroundProgram {
    crate::ground::ground(
        &crate::syntax::parse_program(source).unwrap(),
        &crate::GroundOptions::default(),
    )
    .unwrap()
}

fn refused(result: &Result<Run, Error>) -> bool {
    matches!(
        result,
        Err(Error::Trials {
            error: tp::CompileError::Tdd(tididi::OperationError::OverBudget),
            ..
        })
    )
}

#[test]
fn a_trial_refused_memory_is_retired_and_the_next_answers() {
    // As gnb30's `families:0` is refused memory in its query phase,
    // where `closed`, the next trial, answers. A byte budget of 6 KiB per
    // operation does the same to `beside_evidence`: `families:0` needs
    // more, `closed` less (tididi's soft budget, counted in reservations,
    // which a level array the engine recycles does not make).
    let gp = beside_evidence();
    let laid = Kind::Families { search: false };
    let trials = vec![laid, Kind::Closed];
    let run = run_in_memory(gp.clone(), trials.clone(), 6 << 10).unwrap();
    assert!(
        run.vtree_notes
            .iter()
            .any(|n| n.starts_with("retired: families:0 indicators=all ")),
        "{:#?}",
        run.vtree_notes
    );
    assert_eq!(run.kind, Kind::Closed);
    let answers = run.results.unwrap();
    assert!(
        (answers[0].probability - BESIDE_W).abs() < 1e-9
            && (answers[1].probability - 0.29).abs() < 1e-9,
        "{answers:?}"
    );
    // Where every trial is refused, the run fails with the refusal
    // rather than raising the bounds of no trial for ever, and with the
    // trials' notes, which `--stats` prints before the error.
    let failed = run_in_memory(gp, trials, 1 << 10);
    assert!(refused(&failed));
    let Err(Error::Trials { notes, .. }) = failed else {
        unreachable!()
    };
    for trial in ["families:0 indicators=all", "closed indicators=off"] {
        assert!(
            notes
                .iter()
                .any(|n| n.starts_with(&format!("trial: {trial},"))),
            "{notes:#?}"
        );
        assert!(
            notes
                .iter()
                .any(|n| n.starts_with(&format!("retired: {trial} "))),
            "{notes:#?}"
        );
    }
}

/// examples/query_beside_evidence.pl with `e(on) :- c(z).` for its second
/// rule: as written, both rules of `e(on)` read `b(f)`, which the evidence
/// then makes hold, and `w` is false before any compile. By hand, `e(on)`
/// holds with probability `0.5 0.6 0.6 + 0.5 0.4 0.5 = 0.28`, and `w`
/// beside it only under `b(t)`, where `c(z)` holds: `P(w | e) = 0.18 (1 -
/// 0.82^4) / 0.28` ([`BESIDE_W`]); `d`, which reads neither, `0.29`.
fn beside_evidence() -> GroundProgram {
    let source = include_str!("../../examples/query_beside_evidence.pl");
    let rule = "e(on) :- c(z), b(f).";
    assert!(source.contains(rule));
    regress(&source.replace(rule, "e(on) :- c(z)."))
}

const BESIDE_W: f64 = 0.18 * (1.0 - 0.452_121_76) / 0.28;

#[test]
fn closed_follows_dynamic_where_nothing_to_order_has_no_recursion() {
    // One component of acyclic atoms merged by the facts they share,
    // as gh20 is. A byte budget per operation that the min-fill vtree
    // outgrows and `closed`'s does not stands in for the host that
    // refused the `dynamic` trial memory: with `dynamic` alone the run
    // fails, and with `closed` after it `closed` answers.
    let growing_head = [("a0", 1.0 - 0.5f64.powi(7))];
    let cases = [
        // Hand-computed (the program's comment); `closed` needs 128 KiB,
        // `dynamic` 1 MiB.
        (
            include_str!("../../tests/regress/growing_head.pl"),
            &growing_head[..],
            1 << 18,
        ),
    ];
    for (source, expected, budget) in cases {
        let gp = regress(source);
        assert_eq!(
            candidates(&gp, false),
            vec![Kind::Td, Kind::Dynamic, Kind::Closed]
        );
        let alone = run_in_memory(gp.clone(), vec![Kind::Dynamic], budget);
        assert!(refused(&alone), "{:?}", alone.map(|r| r.kind));
        let run = run_in_memory(gp.clone(), candidates(&gp, false), budget).unwrap();
        assert_eq!(run.kind, Kind::Closed);
        assert!(
            run.vtree_notes
                .iter()
                .any(|n| n.starts_with("retired: dynamic:minfill ")),
            "{:#?}",
            run.vtree_notes
        );
        let answers = run.results.unwrap();
        assert_eq!(answers.len(), expected.len());
        for (r, (name, p)) in answers.iter().zip(expected) {
            assert_eq!(r.atom.to_string(), *name);
            assert!((r.probability - p).abs() < 1e-8, "{r:?} against {p}");
        }
    }
}

#[test]
fn td_comes_first_where_the_rules_read_copies_of_facts() {
    // Clauses observed true, two of which make x(1) and x(2) equal: the
    // conditioning makes one a copy of the other, which a clause of
    // three literals reads. The copy's formula is a literal of a fact,
    // so every rule reads facts alone and `td`'s vtree is its
    // decomposition folded. `td` is first and answers.
    // By hand in the program's comment; ProbLog 2.3.0 agrees to the
    // eight digits it prints.
    let gp = regress(include_str!("../../tests/regress/condition_copies.pl"));
    assert_eq!(
        (gp.stats.conditioned.merged, gp.stats.conditioned.into),
        (1, 1)
    );
    assert!(
        gp.rules()
            .iter()
            .any(|r| r.body.iter().any(|l| !gp.is_fact(l.atom()))),
        "a rule reads the copy"
    );
    let trials = candidates(&gp, false);
    assert_eq!(trials, vec![Kind::Td, Kind::Dynamic, Kind::Closed]);
    let run = run_from(
        gp,
        trials,
        Projection::default(),
        FIRST_PAIRS,
        tp::DYNAMIC_FIRST_PAIRS,
    )
    .unwrap();
    assert_eq!(run.kind, Kind::Td);
    let expected = [
        ("x(1)", 0.162 / 0.33),
        ("x(3)", 0.074 / 0.33),
        ("x(4)", 0.212 / 0.33),
    ];
    let answers = run.results.unwrap();
    assert_eq!(answers.len(), expected.len());
    for (r, (name, p)) in answers.iter().zip(expected) {
        assert_eq!(r.atom.to_string(), name);
        assert!((r.probability - p).abs() < 1e-12, "{r:?} against {p}");
    }
}

#[test]
fn dynamic_answers_a_database_query_from_its_elimination_tree() {
    // A tuple-independent database ([`scripts/gen_pdb.py`](https://github.com/Tractables/tddlog/blob/baselines/scripts/gen_pdb.py), domain 40):
    // three acyclic components over the facts r, s and t, nothing to
    // order. Every rule reads facts alone, so `dynamic` starts from the
    // min-fill elimination tree folded bushy and finishes in the first
    // round. `td`, first there, keeps its decomposition's fold too, and
    // finishes in the first round as well. [`scripts/lit_exact.py`](https://github.com/Tractables/tddlog/blob/baselines/scripts/lit_exact.py).
    let gp = regress(include_str!("../../tests/regress/pdb40.pl"));
    assert_eq!(
        candidates(&gp, false),
        vec![Kind::Td, Kind::Dynamic, Kind::Closed]
    );
    let expected = [
        ("h0", 0.389617084615),
        ("h1", 0.795336660308),
        ("safe", 0.656349231681),
    ];
    for (trials, strategy) in [
        (candidates(&gp, false), Kind::Td),
        (vec![Kind::Dynamic], Kind::Dynamic),
    ] {
        let run = run_from(
            gp.clone(),
            trials,
            Projection::default(),
            FIRST_PAIRS,
            tp::DYNAMIC_FIRST_PAIRS,
        )
        .unwrap();
        assert_eq!(run.kind, strategy);
        assert_eq!(run.attempts, 1);
        let answers = run.results.unwrap();
        assert_eq!(answers.len(), expected.len());
        for (r, (name, p)) in answers.iter().zip(expected) {
            assert_eq!(r.atom.to_string(), name);
            assert!((r.probability - p).abs() < 1e-9, "{r:?} against {p}");
        }
    }
}

#[test]
fn dynamic_answers_a_noisy_or_network() {
    // A noisy-or diagnosis network ([`scripts/gen_noisyor.py`](https://github.com/Tractables/tddlog/blob/baselines/scripts/gen_noisyor.py), 20
    // diseases, 30 findings, every finding observed). The findings
    // observed absent tie no causes together in the interaction graph,
    // and `dynamic` reads the facts in a pre-order of the elimination
    // tree, each disease's links beside it, and answers.
    // [`scripts/lit_exact.py`](https://github.com/Tractables/tddlog/blob/baselines/scripts/lit_exact.py). `td` is its first trial;
    // `dynamic` alone is the run below.
    let gp = regress(include_str!("../../tests/regress/noisyor20_30.pl"));
    assert_eq!(candidates(&gp, false)[0], Kind::Td);
    let run = run_from(
        gp,
        vec![Kind::Dynamic],
        Projection::default(),
        FIRST_PAIRS,
        tp::DYNAMIC_FIRST_PAIRS,
    )
    .unwrap();
    assert_eq!(run.kind, Kind::Dynamic);
    let expected = [
        0.021397961040,
        0.983240786654,
        0.403124776690,
        0.114000000000,
        0.120597397565,
        0.007920903326,
        0.087476070496,
        0.101989917348,
        0.016707165150,
        0.013995918503,
        0.047772994887,
        0.068645554783,
        0.058151457812,
        0.000164305970,
        0.055739131943,
        0.586646654509,
        0.041429134770,
        0.993691231689,
        0.997931977411,
        0.006331263015,
    ];
    let answers = run.results.unwrap();
    assert_eq!(answers.len(), expected.len());
    for (i, (r, p)) in answers.iter().zip(expected).enumerate() {
        assert_eq!(r.atom.to_string(), format!("disease(d{i})"));
        assert!((r.probability - p).abs() < 1e-9, "{r:?} against {p}");
    }
    // Under a byte budget of 1 MiB per operation it answers alone.
    // ProbLog 2.3.0.
    let noisy_or = [
        ("disease(d0)", 0.017102703623876402),
        ("disease(d1)", 0.047666462243650835),
        ("disease(d2)", 0.4864437251327412),
        ("disease(d3)", 0.036335917991856474),
        ("disease(d4)", 0.18418349718033797),
        ("disease(d5)", 0.3911484812873504),
        ("disease(d6)", 0.825511143943469),
        ("disease(d7)", 0.030648119100867094),
    ];
    let gp = regress(include_str!("../../tests/regress/noisy_or_shared.pl"));
    let run = run_in_memory(gp, vec![Kind::Dynamic], 1 << 20).unwrap();
    let answers = run.results.unwrap();
    assert_eq!(answers.len(), noisy_or.len());
    for (r, (name, p)) in answers.iter().zip(noisy_or) {
        assert_eq!(r.atom.to_string(), name);
        assert!((r.probability - p).abs() < 1e-8, "{r:?} against {p}");
    }
}

#[test]
fn auto_compiles_an_already_rewritten_program_as_it_is() {
    // `h` read as written, not inlined (`GroundOptions::views`) nor
    // read as a fact (`contexts`). As under one layout
    // (`Kind::rewrite`), every trial compiles the program with its
    // indicators.
    let source = "0.5::a. 0.5::b. 0.5::d. h :- a,b. q :- h,d. query(q).";
    let options = crate::GroundOptions {
        views: false,
        contexts: false,
        ..crate::GroundOptions::default()
    };
    let gp =
        crate::ground::ground(&crate::syntax::parse_program(source).unwrap(), &options).unwrap();
    let gp = crate::indicators::introduce(&gp).unwrap();
    assert!(!gp.encoding.is_empty());
    let run = run(gp, Projection::default(), Ready::default(), false).unwrap();
    assert!(!run.ground.encoding.is_empty());
    let answers = run.results.unwrap();
    assert!(
        (answers[0].probability - 0.125).abs() < 1e-12,
        "{answers:?}"
    );
}

fn close(p: Option<f64>, want: f64) -> bool {
    p.is_some_and(|p| (p - want).abs() < 1e-9)
}

/// A race whose earliest projected finish is before every trial's target
/// ([`Trial::ahead`]): each trial counts from its own target.
const SOONER: f64 = f64::NEG_INFINITY;

#[test]
fn a_trial_is_projected_from_its_last_doubling() {
    // A share of the components per doubling of its target, over the last
    // doubling: 0.2 from a target of 2^21 units to 2^22, so the 0.6 left
    // takes three more doublings, to 2^25 units.
    let mut t = Trial::new(Kind::Closed);
    assert_eq!(t.projected(), None);
    t.progress = vec![(1 << 20, 0.1), (1 << 21, 0.2), (1 << 22, 0.4)];
    assert!(close(t.projected(), 25.0), "{:?}", t.projected());
    // Over two doublings the pace is per doubling.
    t.progress = vec![(1 << 20, 0.2), (3 << 20, 0.3), (1 << 22, 0.6)];
    assert!(close(t.projected(), 24.0), "{:?}", t.projected());
    // A doubling that finished no component projects no finish.
    t.progress = vec![(1 << 20, 0.5), (1 << 21, 0.5)];
    assert_eq!(t.projected(), Some(f64::INFINITY));
    // Nor does a trial that has not doubled its work in its compile.
    t.progress = vec![(3 << 20, 0.5), (1 << 22, 0.6)];
    assert_eq!(t.projected(), None);
    // A trial's place in the turns is its projected finish, at most
    // `PROJECTED_DOUBLINGS` past its target, for its weight.
    let d = super::policy::PROJECTED_DOUBLINGS;
    t.progress = vec![(1 << 21, 0.5), (1 << 22, 0.9)];
    assert!(close(t.projected(), 22.25), "{:?}", t.projected());
    t.target = 1 << 23;
    assert_eq!(t.ahead(SOONER), 0.0);
    assert!(close(Some(t.key(SOONER)), 23.0));
    t.share = 0.9;
    assert!(close(Some(t.key(SOONER)), 22.25));
    t.share = 0.0;
    t.progress = vec![(1 << 20, 0.1), (1 << 21, 0.2), (1 << 22, 0.4)];
    assert!(close(Some(t.ahead(SOONER)), 2.0));
    t.weight = 8;
    assert!(close(Some(t.key(SOONER)), 22.0));
    t.weight = 1;
    t.target = 1 << 25;
    assert_eq!(t.ahead(SOONER), 0.0);
    // A doubling that finished no component and a trial that has not
    // doubled its target count the most, whatever its target, and so does
    // a projection further out.
    t.progress = vec![(1 << 20, 0.5), (1 << 21, 0.5)];
    assert_eq!(t.ahead(SOONER), d);
    t.progress = vec![(3 << 20, 0.5), (1 << 22, 0.6)];
    assert_eq!(t.ahead(SOONER), d);
    t.progress = vec![(1 << 20, 0.01), (1 << 21, 0.02)];
    assert_eq!(t.ahead(SOONER), d);
    assert!(close(Some(t.key(SOONER)), 25.0 + d));
}

#[test]
fn a_compile_attempt_of_a_few_components_projects_nothing() {
    let mut t = Trial::new(Kind::Program { fan_in: false });
    t.target = 1 << 23;
    t.progress = vec![(1 << 21, 0.5), (1 << 22, 0.9)];
    assert!(close(t.projected(), 22.25), "{:?}", t.projected());
    t.lumped = true;
    assert_eq!(t.projected(), None);
    assert_eq!(t.ahead(SOONER), super::policy::PROJECTED_DOUBLINGS);
    // A cut near finished is still projected into its next turn.
    t.lost = 1;
    t.progress = vec![(1 << 21, 0.5), (1 << 22, 0.999)];
    t.share = 0.999;
    assert!(close(t.projected(), 23.0), "{:?}", t.projected());
}

#[test]
fn a_lumped_attempt_finishes_where_an_unprojected_trial_does() {
    let d = super::policy::PROJECTED_DOUBLINGS;
    let mut lumped = Trial::new(Kind::Closed);
    (lumped.target, lumped.spent) = (1 << 22, 1 << 21);
    lumped.lumped = true;
    // Paced far past the doublings it counts for want of a projection, or
    // nearer, its finish is at those doublings.
    lumped.progress = vec![(1 << 21, 0.5), (1 << 22, 0.51)];
    assert_eq!(lumped.projected(), None);
    assert_eq!(lumped.finish(), 22.0 + d);
    assert_eq!(lumped.key(SOONER), 22.0 + d);
    lumped.progress = vec![(1 << 21, 0.5), (1 << 22, 0.9)];
    assert_eq!(lumped.finish(), 22.0 + d);
    // Beside it, a trial projected far past the same target counts the
    // most, as it does from that target alone (bb_zeroone_w2_w17's
    // `program` beside `closed`).
    let mut far = Trial::new(Kind::Program { fan_in: false });
    (far.target, far.spent) = (1 << 22, 1 << 21);
    far.progress = vec![(1 << 21, 0.1), (1 << 22, 0.11)];
    assert!(far.projected().is_some_and(|p| p > 22.0 + 2.0 * d));
    let race = [far, lumped];
    let earliest = super::trial::earliest(&race);
    assert_eq!(earliest, 22.0 + d);
    assert_eq!(race[0].ahead(earliest), d);
    let [_, mut paced] = race;
    paced.lumped = false;
    assert!((paced.finish() - 22.25).abs() < 1e-9, "{}", paced.finish());
}

#[test]
fn a_lumped_attempt_keeps_its_projection_where_its_costliest_hold_enough_rules() {
    // nodice_water's `program:fanin` at 2^24 units: projected at 2^27.45
    // after its attempt at 2^23, then lumped.
    let d = super::policy::PROJECTED_DOUBLINGS;
    let mut fanin = Trial::new(Kind::Program { fan_in: true });
    (fanin.target, fanin.spent) = (1 << 25, 1 << 24);
    fanin.progress = vec![(1 << 23, 0.5534), (1 << 24, 0.5976)];
    fanin.lumped = true;
    fanin.unlumped = Some((27.45, 23.0, 0.5534));
    assert_eq!(fanin.projected(), None);
    assert_eq!(fanin.finish(), 25.0 + d);
    fanin.kept_projection = true;
    assert_eq!(fanin.projected(), Some(27.45));
    assert_eq!(fanin.finish(), 27.45);
    // Kept, it finishes no later than an unprojected trial.
    fanin.unlumped = Some((40.0, 23.0, 0.5534));
    assert_eq!(fanin.finish(), 25.0 + d);
    fanin.unlumped = Some((f64::INFINITY, 23.0, 0.5534));
    assert_eq!(fanin.finish(), 25.0 + d);
    // Ahead of `program`, lumped with nothing kept, at the target before.
    fanin.unlumped = Some((27.45, 23.0, 0.5534));
    let mut program = Trial::new(Kind::Program { fan_in: false });
    (program.target, program.spent) = (1 << 24, 1 << 23);
    program.progress = vec![(1 << 22, 0.5132), (1 << 23, 0.5578)];
    program.lumped = true;
    program.unlumped = Some((37.53, 22.0, 0.5132));
    let race = [program, fanin];
    let earliest = super::trial::earliest(&race);
    assert_eq!(super::trial::next(earliest, &race), Some(1));
}

#[test]
fn a_lumped_compile_keeps_its_projection_where_its_lump_holds_rules_and_its_share_moves() {
    // nodice_water's `program:fanin` at 2^24 units: 7 of 41 rules in its
    // costliest half, 4.4% of its rules where 10% were counted.
    let mut fanin = Trial::new(Kind::Program { fan_in: true });
    (fanin.target, fanin.share) = (1 << 24, 0.5976);
    fanin.unlumped = Some((27.45, 23.0, 0.5534));
    assert!(fanin.keeps_projection(7.0 / 41.0));
    assert!(!fanin.keeps_projection(1.0 / 41.0));
    // Nothing kept, or the projection's own attempt.
    fanin.target = 1 << 23;
    assert!(!fanin.keeps_projection(1.0));
    (fanin.target, fanin.unlumped) = (1 << 24, None);
    assert!(!fanin.keeps_projection(1.0));
    // bb_trueskill_w10's `closed` at 2^30: its share all but stalled.
    let mut closed = Trial::new(Kind::Closed);
    (closed.target, closed.share) = (1 << 30, 0.7168);
    closed.unlumped = Some((30.10, 29.0, 0.7124));
    assert!(!closed.keeps_projection(2.0 / 18.0));
    // arith_triangle_large's `program:fanin` at 2^26.
    let mut triangle = Trial::new(Kind::Program { fan_in: true });
    (triangle.target, triangle.share) = (1 << 26, 0.7437);
    triangle.unlumped = Some((27.08, 25.0, 0.7185));
    assert!(triangle.keeps_projection(2.0 / 22.0));
}

#[test]
fn trials_projected_past_their_targets_count_from_the_earliest_finish() {
    // Two trials at a target of 2^30 units, projected to finish at 2^38
    // and 2^39: from their targets each counts the most, as an unprojected
    // trial does; from the earliest finish, 2^38, the first counts none and
    // the second one doubling.
    let d = super::policy::PROJECTED_DOUBLINGS;
    let projected = |before, done| {
        let mut t = Trial::new(Kind::Closed);
        (t.target, t.spent) = (1 << 30, 1 << 30);
        t.progress = vec![(1 << 29, before), (1 << 30, done)];
        t
    };
    let first = projected(0.4375, 0.5);
    let second = projected(0.375, 0.4375);
    assert!(close(first.projected(), 38.0), "{:?}", first.projected());
    assert!(close(second.projected(), 39.0), "{:?}", second.projected());
    assert_eq!((first.ahead(SOONER), second.ahead(SOONER)), (d, d));
    let earliest = first.finish().min(second.finish());
    assert!(close(Some(earliest), 38.0));
    assert_eq!(first.ahead(earliest), 0.0);
    assert!(close(Some(second.ahead(earliest)), 1.0));
    // An unprojected trial at the same target finishes at 2^(30 + d) for
    // the race, earlier than both: each counts from it the most again.
    let blind = Trial {
        target: 1 << 30,
        spent: 1 << 29,
        ..Trial::new(Kind::Closed)
    };
    assert!(close(Some(blind.finish()), 30.0 + d));
    let race = [first, second, blind];
    let earliest = super::trial::earliest(&race);
    assert!(close(Some(earliest), 30.0 + d));
    assert_eq!((race[0].ahead(earliest), race[1].ahead(earliest)), (d, d));
    // Untried, it sets no finish of the tried trials (arith_gcd_small's
    // `families:0`).
    let [first, second, mut blind] = race;
    blind.spent = 0;
    let race = [first, second, blind];
    assert!(close(Some(super::trial::earliest(&race)), 38.0));
    let [first, second, mut blind] = race;
    blind.disabled = true;
    blind.spent = 1;
    let earliest = super::trial::earliest(&[first, second, blind]);
    assert!(close(Some(earliest), 38.0));
    assert_eq!(super::trial::earliest(&[]), f64::NEG_INFINITY);
    // A projection within the target counts from the target, earlier or
    // not: the earliest finish is never before the targets.
    let mut soon = projected(0.4375, 0.5);
    soon.target = 1 << 39;
    assert_eq!(soon.finish(), 39.0);
    assert_eq!(soon.ahead(soon.finish()), 0.0);
}

#[test]
fn a_trial_projected_before_its_target_is_ranked_at_its_projection() {
    // Half of its phase from 2^26 units to 2^27, a quarter left: projected
    // at 2^27.5, and after a cut raised to 2^30. It is ranked there, not at
    // its target, and not before what it has spent.
    let mut t = Trial::new(Kind::Families { search: false });
    (t.target, t.spent) = (1 << 30, (1 << 27) + (1 << 25));
    t.progress = vec![(1 << 26, 0.25), (1 << 27, 0.75)];
    t.share = 0.75;
    assert!(close(t.projected(), 27.5), "{:?}", t.projected());
    assert_eq!(t.ahead(SOONER), 0.0);
    assert!(close(Some(t.key(SOONER)), 27.5), "{}", t.key(SOONER));
    assert!(close(Some(t.key(29.0)), 27.5));
    t.spent = 1 << 28;
    assert!(close(Some(t.key(SOONER)), 28.0));
    t.weight = 4;
    assert!(close(Some(t.key(SOONER)), 26.0));
    // Short of `RANKED_SHARE` of its steps, it counts from its target.
    t.share = 0.375;
    assert!(close(Some(t.key(SOONER)), 28.0));
    t.share = 0.75;
    // Projected past its target, it counts from the target as before.
    (t.target, t.weight) = (1 << 27, 1);
    assert!(close(Some(t.key(SOONER)), 27.5));
    t.target = 1 << 26;
    assert!(close(Some(t.key(SOONER)), 27.5));
    // Without a projection it counts from its target.
    t.progress.clear();
    assert_eq!(t.key(SOONER), 26.0 + super::policy::PROJECTED_DOUBLINGS);
}

#[test]
fn an_untried_trial_sets_no_earliest_finish() {
    let projected = |target: u64, before, done| {
        let mut t = Trial::new(Kind::Program { fan_in: false });
        (t.target, t.spent) = (target, target);
        t.progress = vec![(target / 2, before), (target, done)];
        t
    };
    let mut untried = Trial::new(Kind::Closed);
    untried.target = 1 << 28;
    let keys = |race: &[Trial]| {
        let e = super::trial::earliest(race);
        (e, race.iter().map(|t| t.key(e)).collect::<Vec<_>>())
    };
    // clinicalTrial1_w10's `program` at 2^30, projected at 2^33, is the
    // earliest and counts none: key 30, before the untried key of 31.
    let mut race = vec![projected(1 << 30, 0.4, 0.55), untried];
    assert!(
        close(race[0].projected(), 33.0),
        "{:?}",
        race[0].projected()
    );
    let (e, k) = keys(&race);
    assert!(close(Some(e), 33.0));
    assert_eq!((k[0], k[1]), (30.0, 31.0));
    // arith_gcd_small: trials projected far past the untried trial's
    // finish take shares by their projections: the earliest, at 2^33,
    // leads by the most.
    race[0] = projected(1 << 25, 0.1, 0.2);
    race.push(projected(1 << 25, 0.1, 0.11));
    let (e, k) = keys(&race);
    assert!(close(Some(e), 33.0));
    assert_eq!((k[0], k[2]), (25.0, 28.0));
}

#[test]
fn a_cut_trial_projects_only_where_the_steps_left_fit_its_turn() {
    // The compile finished 0.35 of its components at a target of 2^30
    // units and 0.55 at 2^31: 0.2 a doubling, so the 0.45 left takes 2.25
    // doublings more.
    let turns = |records: &[(u64, usize)]| {
        let mut t = Trial::new(Kind::Closed);
        for &(target, done) in records {
            t.target = target;
            t.spent = target;
            t.record(false, Some((done, 100)));
        }
        t
    };
    let mut t = turns(&[(1 << 30, 35), (1 << 31, 55)]);
    assert_eq!(t.progress, vec![(1 << 30, 0.35), (1 << 31, 0.55)]);
    assert!(close(t.projected(), 33.25), "{:?}", t.projected());
    // An attempt that lost its operation at the guard projects nothing
    // where its 45 steps left, at the 2^29 units that one lost, would not
    // fit in its next turn, until an attempt keeps a step again.
    assert_eq!(t.left, 45);
    t.lost = 1 << 29;
    t.target = 1 << 33;
    assert_eq!(t.projected(), None);
    assert_eq!(t.ahead(SOONER), PROJECTED_DOUBLINGS);
    assert_eq!(t.finish(), 33.0 + PROJECTED_DOUBLINGS);
    t.lost = 0;
    assert!(close(t.projected(), 33.25), "{:?}", t.projected());
    // Cut on the last of 100 steps, a trial that holds the weight keeps
    // its projection: the step fits in the next turn, 2^33 units past the
    // 2^31 spent. At weight 1 it projects nothing.
    let mut late = Trial::new(Kind::Families { search: false });
    for (target, done) in [(1 << 30, 70), (1 << 31, 99)] {
        late.target = target;
        late.spent = target;
        late.record(false, Some((done, 100)));
    }
    late.lost = 1 << 30;
    late.target = 1 << 33;
    assert_eq!(late.projected(), None);
    late.weight = FAMILIES_WEIGHT;
    assert!(
        close(late.projected(), 31.0 + 1.0 / 29.0),
        "{:?}",
        late.projected()
    );
    // Five steps left at that cost would not fit in twice a turn of 2^31,
    // three would.
    late.target = 1 << 32;
    late.left = 5;
    assert_eq!(late.projected(), None);
    late.left = 3;
    assert!(late.projected().is_some());
    // Cut within its last 1/128 of the phase, a trial is projected to
    // finish in its next turn at any weight and any loss.
    late.weight = 1;
    late.record(false, Some((990, 1000)));
    assert_eq!(late.projected(), None);
    late.record(false, Some((995, 1000)));
    assert_eq!(late.progress.last(), Some(&(1 << 32, 0.995)));
    assert_eq!(late.projected(), Some(32.0));
    // It takes the next attempt ahead of every trial, once.
    assert!(late.rushes());
    late.rushed = true;
    assert!(!late.rushes());
    late.weight = FAMILIES_WEIGHT;
    // Its target doubled, it takes its turns ahead of an unprojected trial
    // of its weight by 1.75 doublings.
    t.target = 1 << 32;
    assert!(close(Some(t.ahead(SOONER)), 1.25));
    // A first turn alone projects nothing.
    assert_eq!(turns(&[(1 << 31, 55)]).projected(), None);
}

#[test]
fn a_trial_cut_at_its_turns_end_keeps_its_projection_once() {
    // 0.2 of its phase a doubling, at weight 1, with 45 steps left, a step
    // under way lost: no projection.
    let mut t = Trial::new(Kind::Program { fan_in: true });
    for (target, done) in [(1 << 30, 35), (1 << 31, 55)] {
        t.target = target;
        t.spent = target;
        t.record(false, Some((done, 100)));
    }
    t.lost = 1 << 31;
    t.target = 1 << 34;
    assert_eq!(t.projected(), None);
    // The turn's end cut that step, which had spent 2^29 units: projected
    // from its pace, as after a pause at a kept step, since 45 such steps
    // fit in twice its next turn.
    t.cut_once = true;
    t.cut = (1 << 31) - (1 << 29);
    assert!(close(t.projected(), 33.25), "{:?}", t.projected());
    assert_eq!(t.ahead(SOONER), 0.0);
    // 45 steps of 2^30 do not.
    t.cut = 1 << 30;
    assert_eq!(t.projected(), None);
}

#[test]
fn a_cut_trial_paced_to_finish_before_its_cut_step_is_done_projects_nothing() {
    // 0.85 of its phase a doubling, 5 steps left: paced to finish at
    // 2^31.06 units, 2^31 spent.
    let paced = 31.0 + 0.05 / 0.85;
    let mut t = Trial::new(Kind::Program { fan_in: true });
    for (target, done) in [(1 << 30, 10), (1 << 31, 95)] {
        t.target = target;
        t.spent = target;
        t.record(false, Some((done, 100)));
    }
    assert!(close(t.projected(), paced), "{:?}", t.projected());
    t.target = 1 << 33;
    t.cut_once = true;
    // The step cut had spent 2^25 units: done again, it leaves the pace's
    // finish ahead.
    t.lost = 1 << 26;
    t.cut = (1 << 26) - (1 << 25);
    assert!(close(t.projected(), paced), "{:?}", t.projected());
    // It had spent 2^29: the pace's finish is before it is done again.
    t.lost = 1 << 30;
    t.cut = 1 << 29;
    assert_eq!(t.projected(), None);
    assert_eq!(t.ahead(SOONER), PROJECTED_DOUBLINGS);
    // Unless it is the last step left; and a loss not cut once, a bet,
    // keeps its pace.
    t.left = 1;
    assert!(close(t.projected(), paced), "{:?}", t.projected());
    t.left = 5;
    t.cut_once = false;
    t.weight = FAMILIES_WEIGHT;
    assert!(close(t.projected(), paced), "{:?}", t.projected());
}

#[test]
fn a_cut_once_floors_its_target_without_its_charge() {
    // pluck_string_editing's `families:0`: 1.10 M units spent in its turn
    // of 2^20, cut on a step of 0.13 M, charged 1.0 M up to the run's stop.
    let mut t = Trial::new(Kind::Families { search: false });
    let (work, step, cut) = (1_097_802, 131_986, 999_350);
    (t.target, t.spent) = (1 << 20, work + cut);
    (t.lost, t.cut, t.cut_once) = (step + cut, cut, true);
    assert_eq!(t.target_floor(), 2 * (work + step));
    // Not cut once, the loss and what it spent count whole.
    t.cut_once = false;
    assert_eq!(t.target_floor(), 2 * (work + cut + step + cut));
}

#[test]
fn a_cut_is_once_where_its_step_was_not_lost_before_nor_dwarfs_its_phase() {
    let mut t = Trial::new(Kind::Families { search: false });
    t.evaluation.query_work = 9 << 20;
    // Its query phase kept 1 M units before the step cut, of 8 M.
    t.record_cut(Some(1 << 20), 8 << 20, 0);
    assert!(t.cut_once);
    // No cut, or a step that spent more than 8 times what the phase kept.
    t.lost = 0;
    t.record_cut(None, 8 << 20, 0);
    assert!(!t.cut_once);
    t.lost = 0;
    t.record_cut(Some(1 << 20), 9 << 20, 0);
    assert!(!t.cut_once);
    // A step stopped at the run's stop, 2 M units past the turn's end, is
    // measured at the turn's end.
    t.lost = 0;
    t.evaluation.query_work = 11 << 20;
    t.record_cut(Some(0), 10 << 20, 2 << 20);
    assert!(t.cut_once);
    t.evaluation.query_work = 9 << 20;
    // After an attempt that lost a step, a cut is not once.
    t.lost = 1 << 22;
    t.record_cut(Some(1 << 20), 8 << 20, 0);
    assert!(!t.cut_once);
}

#[test]
fn a_tie_goes_to_a_near_projection_then_to_an_untried_trial() {
    // zeroone_w2_w25's `closed` after its turn at 2^27: 40.5% to 47% of its
    // compile in that doubling, projected at 2^35.2, raised to 2^28.
    let mut closed = Trial::new(Kind::Closed);
    for (target, done) in [(1 << 25, 181), (1 << 26, 405), (1 << 27, 470)] {
        (closed.target, closed.spent) = (target, target);
        closed.record(false, Some((done, 1000)));
    }
    closed.target = 1 << 28;
    let mut untried = Trial::new(Kind::Families { search: false });
    untried.target = 1 << 28;
    let earliest = untried.finish();
    assert_eq!(earliest, 31.0);
    assert_eq!(closed.key(earliest), untried.key(earliest));
    assert_eq!(closed.ahead(earliest), untried.ahead(earliest));
    assert_eq!(Some(closed.doubt(earliest) + earliest), closed.projected());
    assert_eq!(
        untried.doubt(earliest),
        2.0 * super::policy::PROJECTED_DOUBLINGS
    );
    // arith_gcd_small's `program`, 16% of its compile in two doublings,
    // projected 11.5 past the earliest: the untried trial goes first.
    let mut program = Trial::new(Kind::Program { fan_in: false });
    for (target, done) in [(1 << 26, 190), (1 << 27, 239)] {
        (program.target, program.spent) = (target, target);
        program.record(false, Some((done, 1000)));
    }
    program.target = 1 << 28;
    assert_eq!(program.key(earliest), untried.key(earliest));
    assert_eq!(program.doubt(earliest), f64::INFINITY);
}

#[test]
fn a_tie_of_doubts_goes_to_the_trial_further_through_its_phase() {
    // bb_zeroone_w1_w18 at 2^24 units: `program:fanin`, projected at 2^63.5
    // at 6.8% of its compile, and `closed`, lumped at 21% of its own.
    let d = super::policy::PROJECTED_DOUBLINGS;
    let mut fanin = Trial::new(Kind::Program { fan_in: true });
    for (target, done) in [(1 << 22, 45), (1 << 23, 68)] {
        (fanin.target, fanin.spent) = (target, target);
        fanin.record(false, Some((done, 1000)));
    }
    fanin.target = 1 << 24;
    assert!(
        close(fanin.projected(), 23.0 + 0.932 / 0.023),
        "{:?}",
        fanin.projected()
    );
    let mut closed = Trial::new(Kind::Closed);
    (closed.target, closed.spent) = (1 << 23, 1 << 23);
    closed.record(false, Some((210, 1000)));
    closed.target = 1 << 24;
    closed.lumped = true;
    let mut pair = [fanin, closed];
    let earliest = super::trial::earliest(&pair);
    let next = |race: &[Trial]| super::trial::next(earliest, race);
    assert_eq!(earliest, 24.0 + d);
    assert_eq!(pair[0].key(earliest), pair[1].key(earliest));
    assert_eq!(pair[0].doubt(earliest), f64::INFINITY);
    assert_eq!(pair[1].doubt(earliest), f64::INFINITY);
    assert_eq!(next(&pair), Some(1));
    pair.swap(0, 1);
    assert_eq!(next(&pair), Some(0));
    // Equally far through, the first in order goes first.
    pair[0].share = pair[1].share;
    assert_eq!(next(&pair), Some(0));
    pair.swap(0, 1);
    assert_eq!(next(&pair), Some(0));
}

#[test]
fn a_tie_of_two_lumped_compiles_goes_to_the_first_in_order() {
    // bb_trueskill_w10 at 2^31 units: `program`, lumped at 46% of its
    // compile, and `closed`, lumped at 72% of its own.
    let program = lumped(Kind::Program { fan_in: false }, 462);
    let closed = lumped(Kind::Closed, 717);
    let mut race = [program, closed];
    assert_eq!(race[0].key(34.0), race[1].key(34.0));
    assert_eq!(race[0].doubt(34.0), f64::INFINITY);
    assert_eq!(race[1].doubt(34.0), f64::INFINITY);
    assert_eq!(super::trial::next(34.0, &race), Some(0));
    // With one of them not lumped, the share decides.
    race[1].lumped = false;
    assert_eq!(super::trial::next(34.0, &race), Some(1));
}

#[test]
fn a_tie_weighs_one_lumped_compile_by_its_share() {
    // arith_triangle_large at 2^29 units: `program` and `program:fanin`,
    // lumped at 36% and 74% of their compiles, their costliest components
    // grown 1.22 and 1.18 doublings per doubling, and `families:0`, not
    // lumped, at 38% of its own. By pairs, fanin goes before `families:0`,
    // `families:0` before `program`, and `program` ties with fanin.
    let mut program = lumped(Kind::Program { fan_in: false }, 360);
    program.costliest = [(1 << 28, 1000), (1 << 29, 2330)];
    let mut fanin = lumped(Kind::Program { fan_in: true }, 740);
    fanin.costliest = [(1 << 28, 1000), (1 << 29, 2264)];
    let mut families = lumped(Kind::Families { search: false }, 380);
    families.lumped = false;
    let mut race = [program, fanin, families];
    assert!(race.iter().all(|t| t.key(34.0) == race[0].key(34.0)));
    assert!(race.iter().all(|t| t.doubt(34.0) == f64::INFINITY));
    assert_eq!(super::trial::next(34.0, &race), Some(1));
    race.swap(0, 2);
    assert_eq!(super::trial::next(34.0, &race), Some(1));
    // Without fanin's growth, the first lumped in order, `program`, is
    // weighed, and `families:0` is further through.
    race.swap(0, 2);
    race[1].costliest[0].1 = 0;
    assert_eq!(super::trial::next(34.0, &race), Some(2));
}

#[test]
fn a_tie_of_lumped_compiles_goes_to_the_least_growth_of_its_costliest() {
    // bb_tug_of_war_w16 at 2^22 units: `program`, its costliest component
    // from 0.24 M to 0.56 M units as it spent 2^20.17 to 2^21.02, and
    // `program:fanin`, from 0.49 M to 0.64 M over 2^20.47 to 2^21.13.
    let grown = |kind, done, from: (f64, u64), to: (f64, u64)| {
        let mut t = lumped(kind, done);
        t.costliest = [
            (2f64.powf(from.0) as u64, from.1),
            (2f64.powf(to.0) as u64, to.1),
        ];
        t
    };
    let program = grown(
        Kind::Program { fan_in: false },
        380,
        (20.17, 239_112),
        (21.02, 563_797),
    );
    let fanin = grown(
        Kind::Program { fan_in: true },
        396,
        (20.47, 494_085),
        (21.13, 644_805),
    );
    let near = |g: Option<f64>, want: f64| g.is_some_and(|g| (g - want).abs() < 1e-3);
    assert!(near(program.growth(), 1.456), "{:?}", program.growth());
    assert!(near(fanin.growth(), 0.582), "{:?}", fanin.growth());
    let mut race = [program, fanin];
    assert_eq!(super::trial::next(34.0, &race), Some(1));
    race.swap(0, 1);
    assert_eq!(super::trial::next(34.0, &race), Some(0));
    // Without a component finished at the record before, the order decides.
    race[0].costliest[0].1 = 0;
    assert_eq!(race[0].growth(), None);
    race.swap(0, 1);
    assert_eq!(super::trial::next(34.0, &race), Some(0));
}

/// A compile at `done` of 1000 rules at 2^30 units, its target raised to
/// 2^31, lumped at that attempt.
fn lumped(kind: Kind, done: usize) -> Trial {
    let mut t = Trial::new(kind);
    (t.target, t.spent) = (1 << 30, 1 << 30);
    t.record(false, Some((done, 1000)));
    t.target = 1 << 31;
    t.lumped = true;
    t
}

#[test]
fn a_cut_charge_is_its_query_phases_work() {
    // zeroone_w2_w25's `families:0`: a compile of 2 M units, then a turn
    // of 2^28 that keeps 62% of the query phase and is cut on a step of
    // 2^27, charged 2^28 more up to the run's stop.
    let mut t = Trial::new(Kind::Families { search: false });
    (t.target, t.spent) = (1 << 31, 1 << 29);
    t.evaluation.query_work = (1 << 28) - (2 << 20);
    t.record_cut(Some(1 << 28), 1 << 27, 0);
    assert!(t.cut_once);
    assert_eq!((t.lost, t.cut, t.charged), (3 << 27, 1 << 28, 1 << 28));
    // Its phase began at 2 M units, not at 2 M plus the charge.
    assert_eq!(t.began(), 2 << 20);
    // 38 steps of 2^27 do not fit in twice its turn of 2^31 - 2^29.
    t.record(true, Some((62, 100)));
    assert_eq!(t.projected(), None);
    // One does: 99% in the 7 doublings its work took, not in one.
    t.record(true, Some((99, 100)));
    assert!(
        close(t.projected(), 29.0 + 0.01 * 7.0 / 0.99),
        "{:?}",
        t.projected()
    );
}

#[test]
fn a_lost_query_step_counts_to_where_the_steps_left_take_it() {
    // clinicalTrial1_w8's `program:fanin`: its query phase cut once at 13
    // of 400 steps on a step of 1.9 M units, charged 1.1 M more, its target
    // raised to 2^25 with 6.3 M spent.
    let mut t = Trial::new(Kind::Program { fan_in: true });
    (t.target, t.spent) = (1 << 22, 6_290_178);
    t.evaluation.query_work = 2_774_199;
    t.record(true, Some((0, 400)));
    t.record_cut(Some(1_064_064), 1_914_439, 0);
    t.record(true, Some((13, 400)));
    assert!(t.cut_once);
    t.target = 1 << 25;
    assert_eq!(t.projected(), None);
    // 387 steps of 1.9 M units take it to 2^29.5: 4.5 doublings past its
    // target, so it waits behind `program`, at 2^26 and projected far.
    let want = ((6_290_178u64 + 387 * 1_914_439) as f64).log2() - 25.0;
    assert!((t.ahead(SOONER) - want).abs() < 1e-9, "{}", t.ahead(SOONER));
    assert!((t.finish() - 25.0 - want).abs() < 1e-9);
    let mut program = Trial::new(Kind::Program { fan_in: false });
    program.target = 1 << 26;
    assert!(t.key(SOONER) > program.key(SOONER));
    // No more than twice the doublings a trial without a projection counts,
    // though its finish is where its steps left take it.
    t.left = 400_000;
    assert_eq!(t.ahead(SOONER), 2.0 * PROJECTED_DOUBLINGS);
    let reach = ((6_290_178u64 + 400_000 * 1_914_439) as f64).log2();
    assert!((t.finish() - reach).abs() < 1e-9, "{}", t.finish());
    // A few steps left count no fewer than that many.
    t.left = 2;
    assert_eq!(t.ahead(SOONER), PROJECTED_DOUBLINGS);
    // Nor do a compile's components, nor a step near the phase's end.
    t.left = 387;
    t.querying = false;
    assert_eq!(t.unprojected(), PROJECTED_DOUBLINGS);
    t.querying = true;
    t.record(true, Some((399, 400)));
    assert!(t.near_finished());
    assert_eq!(t.unprojected(), PROJECTED_DOUBLINGS);
}

#[test]
fn answers_on_no_work_are_projected_where_the_trial_is() {
    // The walk finished in the first turn of 2^28 units, and `done` of its
    // `all` steps were finished at no work before the turn ended.
    let first_turn = |answering: bool, done: usize, all: usize| {
        let mut t = Trial::new(Kind::Td);
        t.target = 1 << 28;
        t.spent = 1 << 28;
        t.querying = true;
        t.answering = answering;
        t.record(true, Some((done, all)));
        t
    };
    // 105 of 240 answers read off the counted evidence.
    let mut t = first_turn(true, 105, 240);
    assert!(close(t.projected(), 28.0), "{:?}", t.projected());
    t.target = 1 << 29;
    assert_eq!(t.ahead(SOONER), 0.0);
    // No answer yet: the turn ended where the walk did.
    assert!(close(first_turn(true, 0, 240).projected(), 28.0));
    // Answers that spent work and finished none are paced to no finish.
    let mut t = first_turn(true, 0, 240);
    t.evaluation.query_work = 1 << 26;
    assert_eq!(t.projected(), Some(f64::INFINITY));
    // The walk's joins on no work project nothing, but for a walk not
    // begun: the compile finished at the turn's end.
    assert_eq!(first_turn(false, 105, 359).projected(), None);
    assert!(close(first_turn(false, 0, 359).projected(), 28.0));
}

#[test]
fn a_query_phase_not_begun_gets_a_turn_of_an_eighth_of_its_target() {
    // nodice_coupon2-10-obs's `program:fanin`: its compile finished at
    // 2.07 M units in a first turn of 2^20; 2^21 would leave 27 K units.
    let mut t = Trial::new(Kind::Program { fan_in: true });
    (t.target, t.spent) = (1 << 20, 2_071_205);
    t.record(true, Some((0, 9)));
    assert!(t.target_floor() > 1 << 21 && t.target_floor() <= 1 << 22);
    assert!(close(t.projected(), (2_071_205f64).log2()));
    // A compile that ran as far past its turn is raised to the next
    // doubling.
    let mut c = Trial::new(Kind::Program { fan_in: true });
    (c.target, c.spent) = (1 << 20, 2_071_205);
    c.record(false, Some((88, 96)));
    assert_eq!(c.target_floor(), 2_071_206);
}

#[test]
fn a_query_phase_is_projected_from_where_it_began() {
    // The compile, recorded at targets of 2^20 and 2^21 units, finishes
    // within the attempt at 2^22, whose query phase is a quarter done.
    let compile_then_query = |query_work: u64| {
        let mut t = Trial::new(Kind::Program { fan_in: false });
        for (target, compiled, progress) in [
            (1 << 20, false, (1, 4)),
            (1 << 21, false, (3, 4)),
            (1 << 22, true, (1, 4)),
        ] {
            t.target = target;
            t.spent = target;
            t.record(compiled, Some(progress));
        }
        t.evaluation.query_work = query_work;
        t
    };
    // Begun at 2^21 units, the phase did a quarter of its steps in a
    // doubling of the work: three doublings more.
    let t = compile_then_query(1 << 21);
    assert_eq!(t.progress, vec![(1 << 22, 0.25)]);
    assert_eq!(t.began(), 1 << 21);
    assert!(close(t.projected(), 25.0), "{:?}", t.projected());
    // Begun at 2^22 - 2^18 units, late in the attempt, it did as much in
    // a sixteenth of the work: projected within the next turn.
    let mut t = compile_then_query(1 << 18);
    let want = 22.0 + 3.0 * (16.0f64 / 15.0).log2();
    assert!(close(t.projected(), want), "{:?}", t.projected());
    t.target = 1 << 23;
    assert_eq!(t.ahead(SOONER), 0.0);
    // A phase that has spent nothing is not projected.
    let t = compile_then_query(0);
    assert_eq!(t.projected(), None);
    // Once the phase has a record at half its target, the pace is that of
    // its last doubling, as in a compile.
    let mut t = compile_then_query(1 << 18);
    t.target = 1 << 23;
    t.spent = 1 << 23;
    t.record(true, Some((1, 2)));
    assert!(close(t.projected(), 25.0), "{:?}", t.projected());
    // Where the compile finished in the trial's first attempt, the phase
    // is projected from where it began just the same.
    let mut t = Trial::new(Kind::Program { fan_in: false });
    t.target = 1 << 20;
    t.spent = 1 << 20;
    t.record(true, Some((1, 4)));
    t.evaluation.query_work = 1 << 19;
    assert!(close(t.projected(), 23.0), "{:?}", t.projected());
}

#[test]
fn a_tie_counts_a_query_phase_that_lost_a_step_by_its_work() {
    let mut families = Trial::new(Kind::Families { search: false });
    families.querying = true;
    families.target = 1 << 26;
    families.spent = 120 << 20;
    families.record(false, Some((718, 722)));
    // Its share counts the answers too.
    families.share = 0.989;
    families.evaluation.query_work = 118 << 20;
    assert!(!families.near_finished());
    assert!(families.tie_share() > 0.98);
    families.lost = 57 << 20;
    assert!(close(
        Some(families.tie_share()),
        118.0 / (118.0 + 4.0 * 57.0)
    ));
    let mut program = Trial::new(Kind::Program { fan_in: true });
    program.target = 1 << 29;
    program.spent = 1 << 28;
    program.record(false, Some((80, 100)));
    assert_eq!(program.tie_share(), program.share);
    assert!(program.tie_share() > families.tie_share());
}
