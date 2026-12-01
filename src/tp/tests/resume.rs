//! A compile stopped part way through a cyclic component resumes at the
//! atom update that stopped it, keeping the rounds done, and answers as
//! the worlds say.

use super::*;
use crate::ground::deps::Deps;
use crate::ground::{GroundOptions, ground};
use crate::query::query_probabilities;
use crate::syntax::parse_program;
use crate::vtree::{self, Kind};

const EDGES: [(u32, u32, f64); 13] = [
    (1, 2, 0.6),
    (2, 3, 0.5),
    (3, 1, 0.4),
    (3, 4, 0.7),
    (4, 2, 0.3),
    (4, 5, 0.8),
    (5, 6, 0.5),
    (6, 4, 0.6),
    (6, 7, 0.4),
    (7, 5, 0.7),
    (2, 6, 0.2),
    (7, 1, 0.5),
    (5, 3, 0.3),
];

/// P(path(1, n)) for n = 2..7, by enumerating the worlds of the edges.
fn exact() -> Vec<f64> {
    let mut p = [0.0; 8];
    for world in 0u32..1 << EDGES.len() {
        let mut weight = 1.0;
        for (i, &(_, _, q)) in EDGES.iter().enumerate() {
            weight *= if world >> i & 1 == 1 { q } else { 1.0 - q };
        }
        let mut reached = [false; 8];
        let mut stack = vec![1u32];
        while let Some(x) = stack.pop() {
            for (i, &(a, b, _)) in EDGES.iter().enumerate() {
                if a == x && world >> i & 1 == 1 && !reached[b as usize] {
                    reached[b as usize] = true;
                    stack.push(b);
                }
            }
        }
        for n in 2..8 {
            if reached[n] {
                p[n] += weight;
            }
        }
    }
    p[2..].to_vec()
}

/// The answers, the compile's atom updates, and how many runs stopped
/// part way through the cyclic component, compiling in turns of `turns`
/// work units in turn, `None` for a turn without an end, until one run
/// finishes, on the min-fill vtree `dynamic` starts from, which stays put
/// here.
fn compile(
    gp: &GroundProgram,
    formulation: Formulation,
    turns: &[Option<u64>],
) -> (Vec<f64>, usize, usize) {
    let deps = Deps::of(gp);
    let (vtree::Layout { vtree, order, .. }, _) =
        vtree::build(gp, &deps, Kind::Dynamic).expect("builds");
    vtree.context().run(|engine| {
        let backend = TddBackend::new(engine, vtree.clone());
        let var_of = fact_variables(gp, &order);
        let mut compilation =
            Compilation::new(gp, &deps, var_of, formulation, &backend, Projection::Off)
                .expect("maps every fact");
        let mut midway = 0;
        for &turn in turns {
            backend.end_turn_at(turn.map_or(u64::MAX, |t| backend.work_units() + t));
            match compilation.run(gp, &backend, false) {
                Ok(()) => break,
                Err(CompileError::Tdd(tididi::OperationError::Stopped)) => {
                    midway += usize::from(
                        compilation
                            .fixpoint
                            .worklist
                            .as_ref()
                            .is_some_and(|w| w.midway),
                    )
                }
                Err(e) => panic!("{e}"),
            }
        }
        let mut compiled = compilation.finish(&backend).expect("finishes");
        let (results, _) = query_probabilities(gp, &backend, &mut compiled).expect("answers");
        (
            results
                .expect("no evidence")
                .iter()
                .map(|r| r.probability)
                .collect(),
            compiled.stats.atom_updates,
            midway,
        )
    })
}

#[test]
fn a_stopped_cyclic_component_resumes_where_it_stopped() {
    let mut source: String = EDGES
        .iter()
        .map(|(a, b, q)| format!("{q}::edge({a},{b}).\n"))
        .collect();
    source += "path(X,Y) :- edge(X,Y).\npath(X,Y) :- edge(X,Z), path(Z,Y).\n";
    source += &(2..8)
        .map(|n| format!("query(path(1,{n})).\n"))
        .collect::<String>();
    let gp = ground(
        &parse_program(&source).expect("parses"),
        &GroundOptions::default(),
    )
    .expect("grounds");
    let expected = exact();
    for formulation in [Formulation::Dual, Formulation::Primal] {
        let (_, once, _) = compile(&gp, formulation, &[None]);
        let turns: Vec<Option<u64>> = (2..16).map(|k| Some(1 << k)).chain([None]).collect();
        let (answers, updates, midway) = compile(&gp, formulation, &turns);
        for (a, e) in answers.iter().zip(&expected) {
            assert!(
                (a - e).abs() < 1e-12,
                "{formulation}: {answers:?} against {expected:?}"
            );
        }
        // A stop costs at most the update it stopped; starting the
        // component over would repeat every update before it.
        assert!(midway >= 2, "{formulation}: {midway} stops part way");
        assert!(
            updates <= once + midway,
            "{formulation}: {updates} updates against {once} and {midway} stops"
        );
    }
}

/// A search is due once the live pairs reach the mark the last one set,
/// and on nothing else: `due` takes no work clock, so a change in what the
/// backend charges cannot move a search, and a run that resumes a stopped
/// compile on a fresh clock searches where an unstopped one would.
#[test]
fn a_search_is_due_on_live_pairs_alone() {
    let due: fn(&Dynamic, usize) -> bool = Dynamic::due;
    let dynamic = Dynamic {
        first_pairs: 1000,
        next_at: 2000,
    };
    assert!(!due(&dynamic, 1999));
    assert!(due(&dynamic, 2000));
    assert!(due(&dynamic, 4000));
}

/// A run whose turn ends inside a loop of clauses holds the loop before
/// its next body, and the next run goes on with it from there rather than
/// conjoin its bodies again (`clauses::Held`): the runs together spend
/// about the work of one, and answer as the worlds say. `q`'s loop is of
/// bodies that read a derived atom each, a disjunction no factoring
/// shares, and each run's turn ends at the first step it keeps.
#[test]
fn a_loop_at_the_end_of_its_turn_goes_on_in_the_next_run() {
    let n = 12;
    let p = |i: usize, k: usize| 0.05 + 0.9 * ((i * 7 + k * 3) % 17) as f64 / 17.0;
    let mut source = String::new();
    for i in 0..n {
        source += &format!(
            "{}::g({i}). {}::h({i}). {}::f({i}).\nr({i}) :- g({i}).\nr({i}) :- h({i}).\n",
            p(i, 0),
            p(i, 1),
            p(i, 2)
        );
    }
    source += "q :- r(I), f(I).\nquery(q).\n";
    let gp = ground(
        &parse_program(&source).expect("parses"),
        &GroundOptions {
            views: false,
            ..GroundOptions::default()
        },
    )
    .expect("grounds");
    let r = |i: usize| 1.0 - (1.0 - p(i, 0)) * (1.0 - p(i, 1));
    let want = 1.0 - (0..n).map(|i| 1.0 - r(i) * p(i, 2)).product::<f64>();
    let deps = Deps::of(&gp);
    let (vtree::Layout { vtree, order, .. }, _) =
        vtree::build(&gp, &deps, Kind::Closed).expect("builds");
    // The answer, the compile's work and its clause memo counts, in runs
    // whose turns end after `turn` work units, or in one run.
    let compile = |turn: Option<u64>| {
        vtree.context().run(|engine| {
            let backend = TddBackend::new(engine, vtree.clone());
            let var_of = fact_variables(&gp, &order);
            let mut compilation = Compilation::new(
                &gp,
                &deps,
                var_of,
                Formulation::Dual,
                &backend,
                Projection::default(),
            )
            .expect("maps every fact");
            loop {
                if let Some(turn) = turn {
                    backend.end_turn_at(backend.work_units() + turn);
                }
                match compilation.run(&gp, &backend, false) {
                    Ok(()) => break,
                    Err(CompileError::Tdd(tididi::OperationError::Stopped)) if turn.is_some() => {}
                    Err(e) => panic!("{e}"),
                }
            }
            let mut compiled = compilation.finish(&backend).expect("finishes");
            backend.end_turn_at(u64::MAX);
            let (results, _) = query_probabilities(&gp, &backend, &mut compiled).expect("answers");
            (
                results.expect("no evidence")[0].probability,
                compiled.stats.work_units,
                compiled.stats.clause_memo,
            )
        })
    };
    let (once, work_once, _) = compile(None);
    let (paused, work_paused, memo) = compile(Some(1));
    for p in [once, paused] {
        assert!((p - want).abs() < 1e-12, "{p} against {want}");
    }
    assert!(memo.paused >= n / 2, "{} loops paused", memo.paused);
    assert_eq!(
        memo.resumed, memo.paused,
        "a paused loop the next run began again"
    );
    assert!(
        work_paused <= work_once + work_once / 10,
        "{work_paused} units in turns against {work_once} in one run"
    );
}

#[test]
fn a_projected_stop_reads_the_rules_of_the_components_finished() {
    // `big`, the first component, holds eight of the program's ten rules,
    // and the queries `s1` and `s2` read it (one of them may be answered
    // through a template rather than compiled). A horizon that stops the
    // run at its first read stops it once `big` is finished: one component,
    // eight rules, and the projection is the work spent times all the
    // rules over eight, not times the components over one.
    let mut source: String = (1..=8).map(|i| format!("0.5::f{i}.\n")).collect();
    source += "0.5::g1.\n0.5::g2.\n";
    source += &(1..=8)
        .map(|i| format!("big :- f{i}.\n"))
        .collect::<String>();
    source += "s1 :- big, g1.\ns2 :- big, g1, g2.\nquery(s1).\nquery(s2).\n";
    let gp = ground(
        &parse_program(&source).expect("parses"),
        &GroundOptions::default(),
    )
    .expect("grounds");
    let deps = Deps::of(&gp);
    let (vtree::Layout { vtree, order, .. }, _) =
        vtree::build(&gp, &deps, Kind::Closed).expect("builds");
    vtree.context().run(|engine| {
        let backend = TddBackend::new(engine, vtree.clone());
        let var_of = fact_variables(&gp, &order);
        let mut compilation = Compilation::new(
            &gp,
            &deps,
            var_of,
            Formulation::Dual,
            &backend,
            Projection::Off,
        )
        .expect("maps every fact");
        let (_, all) = compilation.progress();
        assert!(all >= 9, "{all}");
        compilation.horizon = Some(Horizon {
            origin: 0,
            from: 0,
            limit: f64::NEG_INFINITY,
        });
        let stopped = compilation.run(&gp, &backend, false);
        let Err(CompileError::Projected { work }) = stopped else {
            panic!("{stopped:?}");
        };
        let (finished, components) = compilation.components();
        assert!(
            finished == 1 && components >= 2,
            "{finished} of {components}"
        );
        assert_eq!(compilation.progress(), (8, all));
        let spent = backend.work_units() as f64;
        let projected = (spent * all as f64 / 8.0).log2();
        assert!(
            (work - projected).abs() < 1e-9,
            "{work} against {projected}"
        );
    });
}

/// A run of one costly component among twenty cheap ones, with the work of
/// the costly one.
fn lump(costly: u64) -> (u64, Vec<(u64, Option<usize>)>) {
    let mut parts = vec![(costly, Some(2))];
    parts.extend(std::iter::repeat_n((1, Some(2)), 20));
    (costly + 20, parts)
}

#[test]
fn a_lump_projects_once_the_compile_has_finished_enough_of_its_size() {
    let mut costliest = Vec::new();
    let mut lumped_after = |costly| {
        let run = lump(costly);
        keep_costliest(&mut costliest, &run.1);
        lumped(&run, &costliest)
    };
    // The first three of about the same cost, then the fourth projects;
    // one more than twice as costly as the fourth costliest does not.
    assert!(lumped_after(80));
    assert!(lumped_after(60));
    assert!(lumped_after(70));
    assert!(!lumped_after(90));
    assert!(!lumped_after(100));
    assert!(lumped_after(200));
    // A run spread over many components is not lumped, nor one whose
    // costliest components hold its rules.
    assert!(!lumped(&(40, vec![(1, Some(2)); 40]), &[1; LUMPED]));
    assert!(!lumped(&(100, vec![(90, Some(50)), (10, Some(2))]), &[90]));
}

#[test]
fn the_costliest_half_of_a_run_counts_the_rules_of_its_finished_components() {
    // Half of the 85 units finished takes the 40 and the 35, of 3 of the 13
    // rules; the unfinished 500 counts for neither.
    let parts = [
        (10, Some(4)),
        (40, Some(1)),
        (500, None),
        (35, Some(2)),
        (0, Some(6)),
    ];
    assert_eq!(costliest_half(&parts), (3, 13));
    assert_eq!(costliest_half(&[(5, None)]), (0, 0));
}
