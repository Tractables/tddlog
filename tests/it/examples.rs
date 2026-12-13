//! The programs under `examples/` with the probabilities ProbLog gives for
//! them (or, for negcycle_sound.pl, the probabilities that follow from the
//! well-founded model of each world; ProbLog refuses that program). Every
//! vtree strategy, each under its own formulation, must agree. The
//! playground's larger examples, which ProbLog does not answer within five
//! minutes, are checked under one strategy each against exact answers
//! ([`larger`]).

use crate::common;

use common::{Rows, assert_answers};
use tddlog::Projection;
use tddlog::{Kind, Strategy};

fn check(file: &str, expected: &[(&str, f64)]) {
    let data = std::fs::read(format!("examples/{file}")).unwrap();
    let format = tddlog::Format::of_path(file);
    let input = tddlog::read(&data, format, &Default::default()).unwrap();
    check_text(file, &input.program, expected);
}

fn ground_file(path: &str) -> tddlog::ground::GroundProgram {
    let source = std::fs::read_to_string(path).unwrap();
    common::ground(&source, Rows::Classes, false)
}

/// [`check`] on the program `source`; `file` names it.
fn check_text(file: &str, source: &str, expected: &[(&str, f64)]) {
    for strategy in [
        Strategy::Trial(Kind::Closed),
        Strategy::Auto,
        Strategy::Trial(Kind::Dynamic),
    ] {
        one(file, source, expected, strategy, Projection::Off);
    }
    // Projecting each component's vtree onto its ancestor cone must not move
    // an answer: the cone contains the support of the formula, and a
    // variable a formula does not mention marginalises to one in the
    // weighted model count. `max_share` 1.0 projects every component it can,
    // 0.0 sends every component to the global vtree (the fallback path), and
    // 0.5 is the default mix of the two.
    for (strategy, shares) in [
        (Strategy::Trial(Kind::Closed), &[1.0, 0.5, 0.0][..]),
        (Strategy::Auto, &[1.0][..]),
    ] {
        for &max_share in shares {
            one(
                file,
                source,
                expected,
                strategy,
                Projection::Cones { max_share },
            );
        }
    }
    // Reading derived atoms through indicators must not move an answer
    // either: the links admit one value of the indicators in each world, and
    // their weights are one; where a table's rows partition its inputs, its
    // clauses admit the one value of its copies a link would.
    for strategy in [
        Strategy::Trial(Kind::Families { search: true }),
        Strategy::Trial(Kind::Closed),
    ] {
        indicated(file, source, expected, true, strategy, Rows::Apart);
    }
    // Nor may row classes (the default): in each world at most one of the
    // rows that read a class holds (src/ground/finish/rows.rs).
    for (indicators, strategy) in [
        (false, Strategy::Trial(Kind::Closed)),
        (false, Strategy::Auto),
        (true, Strategy::Trial(Kind::Families { search: true })),
    ] {
        indicated(file, source, expected, indicators, strategy, Rows::Classes);
    }
    // `run` reads the program through every indicator for `families`, as
    // the binary does, written without linear recursion; a program where no
    // component reads another's atoms has none, and the layout refuses it,
    // under `--ground` too.
    for strategy in [
        Strategy::Trial(Kind::Families { search: true }),
        Strategy::Trial(Kind::Families { search: false }),
    ] {
        let options = common::options(strategy, Projection::default());
        let refused = |e: &tddlog::Error| matches!(e, tddlog::Error::Vtree(e) if e.contains("reads no atom through one"));
        match tddlog::rewritten(source, &options) {
            Ok(gp) => {
                assert!(!gp.encoding.is_empty(), "{file} ({strategy:?})");
                one(file, source, expected, strategy, Projection::default());
            }
            Err(e) if refused(&e) => match common::run(source, &options) {
                Err(e) if refused(&e) => {}
                other => panic!(
                    "{file} ({strategy:?}): families without indicators gave {:?}",
                    other.map(|r| r.results)
                ),
            },
            Err(e) => panic!("{file} ({strategy:?}): {e}"),
        }
    }
    // The ground program as `--ground` prints it is a ProbLog program with
    // the same answers, also read through indicators, which it prints as
    // facts of probability 0.5 that the links observe: a constant factor in
    // the evidence and each query alike.
    for indicators in [false, true] {
        let printed = common::ground(source, Rows::Classes, indicators).to_string();
        one(
            &format!("{file} printed ground (indicators {indicators})"),
            &printed,
            expected,
            Strategy::Auto,
            Projection::default(),
        );
    }
}

/// [`one`] on the program rewritten, where `indicators`, to read atoms
/// through indicators, and its rows grounded as `rows`.
fn indicated(
    file: &str,
    source: &str,
    expected: &[(&str, f64)],
    indicators: bool,
    strategy: Strategy,
    rows: Rows,
) {
    let ground = common::ground(source, rows, indicators);
    let what = format!("{file} (indicators {indicators}, {strategy:?}, rows {rows:?})");
    // A program the grounder left with no atom another component reads
    // is rewritten by the layout, without its linear recursion, and
    // `families` may find none there either, which it says (`check`
    // tells the two apart).
    let none =
        ground.encoding.is_empty() && matches!(strategy, Strategy::Trial(Kind::Families { .. }));
    let run = match tddlog::solve_ground(ground, &common::options(strategy, Projection::default()))
    {
        Err(tddlog::Error::Vtree(e)) if none && e.contains("reads no atom through one") => return,
        run => run.unwrap_or_else(|e| panic!("{what}: {e}")),
    };
    assert_answers(
        &what,
        &run.results.expect("evidence is consistent"),
        expected,
        1e-6,
    );
}

/// The answers of `source` under `strategy` and `projection` against
/// `expected`.
fn one(
    file: &str,
    source: &str,
    expected: &[(&str, f64)],
    strategy: Strategy,
    projection: Projection,
) {
    let what = format!("{file} ({strategy:?}, {projection})");
    // A program whose observed query leaves no atom another component
    // reads, `families` refuses, as `indicated` has it.
    let run = match common::run(source, &common::options(strategy, projection)) {
        Err(tddlog::Error::Vtree(e))
            if matches!(strategy, Strategy::Trial(Kind::Families { .. }))
                && e.contains("reads no atom through one") =>
        {
            return;
        }
        run => run.unwrap_or_else(|e| panic!("{what}: {e}")),
    };
    assert_answers(
        &what,
        &run.results.expect("evidence is consistent"),
        expected,
        1e-6,
    );
}

#[test]
fn alarm() {
    check(
        "alarm.pl",
        &[
            ("burglary", 0.357143),
            ("earthquake", 0.714286),
            ("calls(mary)", 0.4),
        ],
    );
}

#[test]
fn smokers() {
    check(
        "smokers.pl",
        &[
            ("smokes(p1)", 0.347880),
            ("smokes(p2)", 0.381480),
            ("asthma(p3)", 0.139152),
        ],
    );
}

/// Linear recursion over cycles, which every strategy compiles written
/// without recursion: ProbLog 2.3.0's answers, one query at a time.
#[test]
fn cycle_graph() {
    check(
        "cycle_graph.pl",
        &[
            ("path(1,2)", 0.632256),
            ("path(1,3)", 0.460356),
            ("path(1,4)", 0.399624),
            ("path(1,5)", 0.754432),
            ("path(1,6)", 0.5716992),
            ("path(1,7)", 0.199812),
        ],
    );
}

#[test]
fn gearwheels() {
    check(
        "gearwheels.pl",
        &[("turns1(0)", 0.0), ("turns1(1)", 0.72), ("turns2(1)", 0.72)],
    );
}

/// Two integers in binary added by a ripple-carry adder, the guide's worked
/// example: the 64 worlds summed by hand (P(e) = 23/50) and ProbLog 2.3.0
/// agree.
#[test]
fn adder() {
    let e = 23.0 / 50.0;
    check(
        "adder.pl",
        &[
            ("sum(1)", 113.0 / 500.0 / e),
            ("sum(2)", 2857.0 / 12500.0 / e),
            ("at_least_8", 2909.0 / 12500.0 / e),
            ("x(0)", 7.0 / 25.0 / e),
        ],
    );
}

/// `//` rounds down and `mod` takes the divisor's sign, as in ProbLog
/// 2.3.0, which gives these answers (q(7,-2,-3,1), euclidean division's
/// answer, it gives 0).
#[test]
fn integer_division_rounds_down() {
    let source = "0.5::p(7, 2). 0.6::p(-7, 2). 0.7::p(7, -2). 0.8::p(-7, -2).
        q(X, Y, D, M) :- p(X, Y), D is X // Y, M is X mod Y.
        query(q(7, 2, 3, 1)). query(q(-7, 2, -4, 1)). query(q(7, -2, -4, -1)).
        query(q(-7, -2, 3, -1)). query(q(7, -2, -3, 1)).";
    let run = common::run(source, &common::options(Strategy::Auto, Projection::Off)).unwrap();
    let expected = [
        ("q(7,2,3,1)", 0.5),
        ("q(-7,2,-4,1)", 0.6),
        ("q(7,-2,-4,-1)", 0.7),
        ("q(-7,-2,3,-1)", 0.8),
        ("q(7,-2,-3,1)", 0.0),
    ];
    assert_answers(
        "integer division",
        run.results.as_deref().unwrap(),
        &expected,
        1e-12,
    );
}

#[test]
fn win_move_on_a_dag() {
    check(
        "win.pl",
        &[("win(1)", 0.5625), ("win(2)", 0.25), ("win(3)", 0.5)],
    );
}

#[test]
fn negative_cycle_that_is_two_valued_everywhere() {
    check("negcycle_sound.pl", &[("a", 0.3), ("b", 0.7)]);
}

#[test]
fn negative_cycle_that_is_not_two_valued_is_rejected() {
    let source = std::fs::read_to_string("examples/unsound.pl").unwrap();
    // `closed` compiles under the dual, `dynamic` under the primal.
    for strategy in [
        Strategy::Trial(Kind::Closed),
        Strategy::Trial(Kind::Dynamic),
    ] {
        match common::run(&source, &common::options(strategy, Projection::Off)) {
            Err(tddlog::Error::Compile(tddlog::tp::CompileError::Unsound(_))) => {}
            other => panic!(
                "{strategy:?}: expected an unsoundness error, got {:?}",
                other.map(|r| r.results)
            ),
        }
    }
}

/// Regressions found by the differential fuzzer (`tests/fuzz_problog.py`),
/// and the programs of `auto`'s.
mod regress {
    use super::*;

    #[test]
    fn aliasing_answers_the_queries_of_a_fact() {
        check(
            "../tests/regress/alias_query.pl",
            &[
                ("edge(2,1)", 0.4),
                ("path(2,1)", 0.4),
                ("\\+edge(2,1)", 0.6),
            ],
        );
    }

    /// Two atoms that read one fact alone are that fact, a query or
    /// evidence on one of them included.
    #[test]
    fn aliasing_reads_an_undirected_edge_as_one_fact() {
        let expected = |p: f64| [("path(1,4)", p), ("path(4,1)", p), ("conn(3,2)", 0.5)];
        check("../tests/regress/alias_undirected.pl", &expected(0.406));
        check("../tests/regress/alias_undirected_ev.pl", &expected(0.49));
    }

    #[test]
    fn aliasing_keeps_evidence_facts() {
        check(
            "../tests/regress/alias_evidence.pl",
            &[("asthma(p1)", 0.0), ("smokes(p2)", 1.0)],
        );
    }

    /// The programs of `src/auto/tests.rs`'s tests of a trial refused memory
    /// and of `closed` after `dynamic`; noisy_or_shared.pl is ProbLog
    /// 2.3.0's, the others are hand-computed in their comments.
    #[test]
    fn auto_regressions_agree_with_problog() {
        check(
            "../tests/regress/noisy_or_shared.pl",
            &[
                ("disease(d0)", 0.0171027036),
                ("disease(d1)", 0.0476664622),
                ("disease(d2)", 0.4864437251),
                ("disease(d3)", 0.0363359180),
                ("disease(d4)", 0.1841834972),
                ("disease(d5)", 0.3911484813),
                ("disease(d6)", 0.8255111439),
                ("disease(d7)", 0.0306481191),
            ],
        );
        check(
            "../tests/regress/growing_head.pl",
            &[("a0", 1.0 - 0.5f64.powi(7))],
        );
        check("../tests/regress/growing_negation.pl", &[("a0", 0.25)]);
    }

    /// Conditioning on what the evidence implies (src/ground/finish/condition.rs):
    /// ProbLog 2.3.0's answers, hand-computed in the programs' comments. A
    /// cyclic program is left as it is, and evidence that propagation finds
    /// inconsistent stays detectable.
    #[test]
    fn conditioning_on_the_evidence() {
        check(
            "../tests/regress/condition_bn.pl",
            &[
                ("x(3)", 1.0),
                ("u(true)", 0.0),
                ("v(true)", 0.1),
                ("s", 0.25),
                ("t", 0.25),
            ],
        );
        check(
            "../tests/regress/condition_equal.pl",
            &[
                ("f(1,true)", 0.036 / 0.26),
                ("f(2,true)", 0.036 / 0.26),
                ("f(3,true)", 0.224 / 0.26),
                ("f(3,false)", 0.036 / 0.26),
                ("q", 0.018 / 0.26),
            ],
        );
        check(
            "../tests/regress/condition_copies.pl",
            &[
                ("x(1)", 0.162 / 0.33),
                ("x(3)", 0.074 / 0.33),
                ("x(4)", 0.212 / 0.33),
            ],
        );
        check(
            "../tests/regress/condition_cyclic.pl",
            &[("a", 0.12 / 0.68), ("sb", 0.0), ("eab", 0.28 / 0.68)],
        );
        check(
            "../tests/regress/condition_settled.pl",
            &[
                ("x(3)", 1.0),
                ("u(false)", 1.0),
                ("y(false)", 0.0),
                ("z(true)", 0.0),
            ],
        );
        // A backbone that the SAT search fixes and propagation does not
        // (src/ground/finish/sat/backbone.rs), and the equality it leaves.
        check(
            "../tests/regress/backbone_clauses.pl",
            &[("a", 0.2 / 0.68), ("c", 1.0), ("d", 0.28 / 0.46)],
        );
        let conditioned = |file: &str| {
            ground_file(&format!("tests/regress/{file}"))
                .stats
                .conditioned
        };
        let bn = conditioned("condition_bn.pl");
        assert!(bn.facts > 0 && bn.atoms > 0, "{bn:?}");
        let equal = conditioned("condition_equal.pl");
        assert_eq!((equal.merged, equal.into), (2, 1), "{equal:?}");
        assert!(!conditioned("condition_cyclic.pl").any());
    }

    /// Facts of probability one half that the clauses define as an AND or
    /// an OR of other facts' literals become derived atoms with the gate's
    /// rules (src/ground/finish/condition.rs, gates): ProbLog 2.3.0's answers, one
    /// query at a time, as counted by hand in the programs' comments. A
    /// gate nothing else reads goes, and the gates and facts only it read
    /// with it; a fact of another probability is left alone, and of two
    /// definitions through each other one is taken.
    #[test]
    fn gates_of_the_clauses() {
        check(
            "../tests/regress/gate_or_unread.pl",
            &[("x(1)", 0.1 / 0.22)],
        );
        check(
            "../tests/regress/gate_and_read.pl",
            &[("g", 0.3125), ("c", 0.78125)],
        );
        check(
            "../tests/regress/gate_nested.pl",
            &[("g", 0.2516 / 0.2836), ("h", 0.204 / 0.2836)],
        );
        check(
            "../tests/regress/gate_nested_unread.pl",
            &[("a", 0.2 / 0.44)],
        );
        check(
            "../tests/regress/gate_not_half.pl",
            &[("g", 0.1376 / 0.1952)],
        );
        check(
            "../tests/regress/gate_cyclic.pl",
            &[("g1", 0.18 / 0.355), ("g2", 0.15 / 0.355)],
        );
        check(
            "../tests/regress/gate_read_by_clause.pl",
            &[("c", 0.15 / 0.262), ("a", 0.03 / 0.262)],
        );
        check(
            "../tests/regress/gate_backbone.pl",
            &[("x(1)", 0.096 / 0.18), ("y", 0.12 / 0.18)],
        );
        // A gate is taken where nothing reads it but the definitions of the
        // other gates taken; one that a query, a rule or another clause
        // reads stays a fact with its clauses. In a CNF over its facts, one
        // that no query reads is then eliminated with the facts defined
        // otherwise (src/ground/finish/sat/defined.rs): gate_read_by_clause's g.
        for (file, gates, facts) in [
            ("gate_or_unread.pl", 1, 2),
            ("gate_and_read.pl", 0, 4),
            ("gate_nested.pl", 0, 6),
            ("gate_nested_unread.pl", 2, 2),
            ("gate_not_half.pl", 0, 4),
            ("gate_cyclic.pl", 0, 4),
            ("gate_read_by_clause.pl", 0, 3),
            ("gate_backbone.pl", 1, 3),
        ] {
            let ground = ground_file(&format!("tests/regress/{file}"));
            let c = ground.stats.conditioned;
            assert_eq!(
                (c.gates, ground.num_facts()),
                (gates, facts),
                "{file}: {c:?}"
            );
        }
        // The SAT search proves g a backbone and leaves it to the gate.
        let searched = ground_file("tests/regress/gate_backbone.pl")
            .stats
            .conditioned
            .backbones
            .expect("searched");
        assert_eq!(
            (searched.search.backbones, searched.fixed),
            (1, 0),
            "{searched:?}"
        );
    }

    /// A Markov network read as a program, its factors observed: the
    /// marginals by enumeration in the programs' comments.
    #[test]
    fn markov_network_marginals() {
        check(
            "../tests/regress/markov.pl",
            &[
                ("x0(v_0)", 17.0 / 65.0),
                ("x0(v_1)", 48.0 / 65.0),
                ("x1(v_0)", 6.0 / 13.0),
                ("x1(v_1)", 7.0 / 13.0),
                ("x2(v_0)", 33.0 / 65.0),
                ("x2(v_1)", 2.0 / 13.0),
                ("x2(v_2)", 22.0 / 65.0),
            ],
        );
        check(
            "../tests/regress/markov_ev.pl",
            &[
                ("x0(v_0)", 2.0 / 11.0),
                ("x0(v_1)", 9.0 / 11.0),
                ("x1(v_0)", 5.0 / 33.0),
                ("x1(v_1)", 28.0 / 33.0),
            ],
        );
    }

    /// Evidence no query shares a fact with (src/ground/finish/detach.rs):
    /// ProbLog 2.3.0's answers. A part the search finds a world for is
    /// dropped, one it finds none for stays and the compile reports it
    /// inconsistent, and a program with no query answers nothing.
    #[test]
    fn dropping_detached_evidence() {
        check("../tests/regress/detach.pl", &[("q", 0.12 / 0.82)]);
        let ground = |file: &str| {
            let source = std::fs::read_to_string(format!("tests/regress/{file}")).unwrap();
            (
                common::ground(&source, Rows::Classes, false).stats.detached,
                source,
            )
        };
        let (detached, _) = ground("detach.pl");
        assert_eq!(detached, 3, "z, d and e are dropped, r is kept");
        let (detached, source) = ground("detach_inconsistent.pl");
        assert_eq!(detached, 0, "no world satisfies the four clauses");
        let run = common::run(
            &source,
            &common::options(Strategy::Trial(Kind::Closed), Projection::Off),
        )
        .unwrap();
        assert!(
            run.results.is_none(),
            "evidence must be reported inconsistent"
        );
        let (detached, source) = ground("detach_no_query.pl");
        assert_eq!(detached, 1);
        let run = common::run(
            &source,
            &common::options(Strategy::Trial(Kind::Closed), Projection::Off),
        )
        .unwrap();
        assert_eq!(run.results.map(|r| r.len()), Some(0));
    }
}

#[test]
fn uwcse() {
    check("uwcse.pl", &[("taught_by(c1,p1)", 0.092658)]);
}

/// Four students: 120 facts, the largest UW-CSE instance the reference
/// answers quickly. ProbLog: 0.094006751. Under `closed` the query formula
/// is 36 k pairs.
#[test]
fn uwcse_four_students() {
    let source = std::fs::read_to_string("examples/uwcse.pl")
        .unwrap()
        .replace("student(s2).", "student(s2).\nstudent(s3).\nstudent(s4).");
    let run = common::run(
        &source,
        &common::options(Strategy::Trial(Kind::Closed), Projection::Off),
    )
    .unwrap();
    let results = run.results.unwrap();
    assert!(
        (results[0].probability - 0.094007).abs() < 1e-6,
        "{}",
        results[0].probability
    );
    let largest = run.stats.final_max_pairs;
    assert!(largest < 100_000, "largest formula {largest} pairs");
}

/// Whether grounding `file` evaluated some right-linear recursion from its
/// bound end.
fn grounded_from_bound_end(file: &str) -> bool {
    !ground_file(&format!("examples/{file}"))
        .stats
        .from_bound_end
        .is_empty()
}

/// The chain atoms of a closure grounded from its source merge into its
/// path atoms; two queried atoms with the same bodies stay apart.
/// ProbLog's answers.
#[test]
fn equal_atoms() {
    // Without the evidence, which fixes the chain atom of path(1,2)
    // (src/ground/finish/condition.rs).
    let source = std::fs::read_to_string("examples/equal_atoms.pl")
        .unwrap()
        .replace("evidence(path(1,3), true).", "");
    let ground = common::ground(&source, Rows::Classes, false);
    assert_eq!(ground.stats.from_bound_end, ["path/2"]);
    let names: Vec<String> = ground.atoms().iter().map(|a| a.to_string()).collect();
    // A chain atom stays only where no path atom has its arguments.
    let chains: Vec<&str> = names
        .iter()
        .filter_map(|a| a.strip_prefix("'$r_path_2'"))
        .collect();
    assert!(
        !chains.is_empty()
            && chains
                .iter()
                .all(|args| !names.contains(&format!("path{args}"))),
        "{names:?}"
    );
    assert!(
        names.iter().any(|a| a == "p1") && names.iter().any(|a| a == "q1"),
        "{names:?}"
    );
    check(
        "equal_atoms.pl",
        &[
            ("path(1,1)", 0.4),
            ("path(1,5)", 0.395),
            ("path(1,4)", 0.79),
            ("p1", 0.6948),
            ("q1", 0.6948),
            ("t", 0.0),
        ],
    );
}

/// A circuit's gates written twice are compiled once: each gate with an
/// earlier gate's rules, over the gates merged before it, is merged into
/// it (src/ground/finish/aig.rs, `reduce`); a queried gate stays,
/// and a rule that the merge makes read a gate both ways is dropped.
/// ProbLog's answers (ProbLog 2.3.0, one query at a time).
#[test]
fn equal_gates() {
    let ground = ground_file("examples/equal_gates.pl");
    let names: Vec<String> = ground.atoms().iter().map(|a| a.to_string()).collect();
    for gone in ["d0", "t0", "k1", "t2"] {
        assert!(
            !names.iter().any(|a| a == gone),
            "{gone} is merged: {names:?}"
        );
    }
    for kept in ["c0", "s0", "h1", "s1", "s2", "t1", "differ"] {
        assert!(names.iter().any(|a| a == kept), "{kept} stays: {names:?}");
    }
    assert_eq!(ground.stats.merged, 4, "{names:?}");
    let differ = names.iter().position(|a| a == "differ").unwrap() as u32;
    assert_eq!(
        ground.rules().iter().filter(|r| r.head == differ).count(),
        2,
        "{ground}"
    );
    check(
        "equal_gates.pl",
        &[
            ("s1", 0.57480653),
            ("t1", 0.57480653),
            ("differ", 0.0),
            ("both", 0.013542562),
            ("either", 0.4544282),
            ("s0", 0.54858126),
        ],
    );
}

/// Gates equal in function but not in their rules are compiled once: the
/// sweep proposes them by simulation and proves them with the SAT solver,
/// and each is merged into the earlier gate, a complement through a
/// negated literal, a constant into its value (src/ground/finish/aig.rs,
/// `reduce`). ProbLog's answers (ProbLog 2.3.0, one query at a time).
#[test]
fn equal_functions() {
    let ground = ground_file("examples/equal_functions.pl");
    let names: Vec<String> = ground.atoms().iter().map(|a| a.to_string()).collect();
    for gone in ["d1", "t1", "t2", "n0", "differ"] {
        assert!(
            !names.iter().any(|a| a == gone),
            "{gone} is merged: {names:?}"
        );
    }
    for kept in ["c1", "s1", "s2", "t0", "alarm"] {
        assert!(names.iter().any(|a| a == kept), "{kept} stays: {names:?}");
    }
    // Four proofs: once t1 is s1, `differ` reads s1 both ways and its
    // node is the constant false by structure alone.
    assert_eq!(ground.stats.swept.proved, 4, "{ground}");
    check(
        "equal_functions.pl",
        &[
            ("s1", 0.48861715),
            ("alarm", 0.0),
            ("low", 0.1092754),
            ("both", 0.048003122),
            ("t0", 0.37934175),
        ],
    );
}

/// A path relation written right-recursively, queried from two sources
/// with evidence on one of them and a negated step; ProbLog's answers.
#[test]
fn linear_path() {
    assert!(grounded_from_bound_end("linear_path.pl"));
    check(
        "linear_path.pl",
        &[
            ("path(1,1)", 0.15659724),
            ("path(1,4)", 0.65212599),
            ("path(1,6)", 0.23674718),
            ("path(1,8)", 0.39012124),
            ("\\+path(1,5)", 0.60638803),
            ("path(2,6)", 0.17713304),
        ],
    );
}

/// A closure written left-recursively and queried towards a bound target,
/// with a probabilistic exit rule; ProbLog's answers.
#[test]
fn linear_target() {
    assert!(grounded_from_bound_end("linear_target.pl"));
    check(
        "linear_target.pl",
        &[
            ("p(1,6)", 0.2412),
            ("p(2,6)", 0.493956),
            ("p(3,6)", 0.250002),
            ("p(4,6)", 0.27945),
            ("p(5,6)", 0.564408),
            ("p(6,6)", 0.11178),
        ],
    );
}

#[test]
fn dice() {
    check(
        "dice.pl",
        &[("on(0,1)", 1.0), ("on(1,1)", 1.0), ("on(2,1)", 0.166667)],
    );
}

/// A program whose size, probability and query are its arguments: a chain
/// reaches node k with the probability that its first k links are up,
/// p^k, computed by hand.
#[test]
fn chain() {
    let data = std::fs::read("examples/chain.pl").unwrap();
    for (n, p, k) in [(10, 0.9f64, 4), (3, 0.5, 3), (12, 0.25, 0)] {
        let options = tddlog::network::ReadOptions {
            arguments: vec![n.to_string(), p.to_string(), k.to_string()],
            ..Default::default()
        };
        let input = tddlog::read(&data, tddlog::Format::Problog, &options).unwrap();
        let file = format!("chain.pl {n} {p} {k}");
        check_text(
            &file,
            &input.program,
            &[(&format!("reach({k})"), p.powi(k))],
        );
    }
}

/// A Bayesian network read as a program (`tddlog --program`; bnlearn's
/// cancer network, leaf marginals); ProbLog's answers.
#[test]
fn bn_cancer() {
    check(
        "bn_cancer.pl",
        &[
            ("xray(positive)", 0.208141),
            ("xray(negative)", 0.791859),
            ("dyspnoea(true)", 0.3040705),
            ("dyspnoea(false)", 0.6959295),
        ],
    );
}

/// The car network with four of its variables observed (`tddlog --program
/// --evidence`); ProbLog's answers. The families layout reads the evidence
/// and every query through indicators.
#[test]
fn bn_car_evidence() {
    check(
        "bn_car_evidence.pl",
        &[
            ("fuel(full)", 0.087222777),
            ("fuel(low)", 0.62133251),
            ("fuel(empty)", 0.29144472),
            ("plugs(ok)", 0.53397499),
            ("plugs(fouled)", 0.46602501),
            ("starter(ok)", 0.90144966),
            ("starter(faulty)", 0.098550344),
        ],
    );
}

/// c's table, nine rows over a and b, and e's over b and c are split on a
/// parent by the indicator rewrite, each part reading the other parent
/// through copies of its own; ProbLog's answers.
#[test]
fn bn_split() {
    let source = std::fs::read_to_string("examples/bn_split.pl").unwrap();
    let ground = common::ground(&source, Rows::Classes, true);
    let parts = ground
        .encoding
        .indicators
        .iter()
        .filter(|ind| ground.atoms()[ind.var as usize].args.len() == 3)
        .count();
    assert!(parts > 0, "a table is split");
    check(
        "bn_split.pl",
        &[
            ("a(x)", 0.1395817),
            ("a(y)", 0.6352757),
            ("b(z)", 0.34526339),
            ("c(p)", 0.73280394),
            ("c(q)", 0.20266189),
            ("e(t)", 0.39609663),
        ],
    );
}

/// A query's formula next to evidence it does not read; ProbLog's answers.
#[test]
fn query_beside_evidence() {
    check("query_beside_evidence.pl", &[("w", 0.0), ("d", 0.29)]);
}

/// Dice programs as tddlog's Dice reader reads them (`tddlog --program`);
/// ProbLog and Dice agree on both. evidence2 observes inside one branch of a conditional,
/// murderMystery inlines a function returning a tuple.
#[test]
fn dice_translations() {
    check("dice_evidence.pl", &[("result", 0.666667)]);
    check("dice_murder.pl", &[("alicedunnit", 0.015817)]);
}

/// Dice programs with loops, integer arithmetic and recursion
/// (tests/dice/NAME.dice, after the Dice paper's programs in
/// [`data/dice`](https://github.com/Tractables/tddlog/tree/baselines/data/dice) on the baselines branch),
/// read by tddlog's Dice reader (`tddlog::syntax::dice`) as the program
/// the Python script dice2problog.py wrote for each before the reader
/// replaced it (tests/dice/NAME.pl), but for a loop's count, which the
/// reader writes as a fact that the recursion reads; steps.dice takes its
/// count as an argument. Dice's answers, which the baselines branch also
/// checks against an exact evaluation of the Dice program.
mod dice {
    use super::*;
    use tddlog::Options;

    fn read(source: &str, what: &str) -> String {
        tddlog::syntax::dice::read(source).unwrap_or_else(|e| panic!("{what}: {e}"))
    }

    #[test]
    fn each_program_is_read_as_its_problog_file() {
        let mut read = 0;
        for entry in std::fs::read_dir("tests/dice").unwrap() {
            let path = entry.unwrap().path();
            let name = path.to_str().unwrap();
            let Some(stem) = name.strip_suffix(".dice") else {
                continue;
            };
            let program = self::read(&std::fs::read_to_string(&path).unwrap(), name);
            let written = std::fs::read_to_string(format!("{stem}.pl")).unwrap();
            assert_eq!(program, written, "{name}");
            read += 1;
        }
        assert_eq!(read, 11);
    }

    /// A count as the program's argument (tests/dice/steps.dice, the walk
    /// of walk.dice with `$1` for its count): read with the argument k, it
    /// is its one program, steps.pl, with k in the count's place, and its
    /// answers are by hand. From 3, each step goes up with probability 0.4
    /// and down otherwise: after no step x is 3; after one, 4 (0.4) or 2
    /// (0.6); after two, 5 (0.16), 3 (0.48) or 1 (0.36); after three, 6
    /// (0.064), 4 (0.288), 2 (0.432) or 0 (0.216), which the observation
    /// x != 0 rules out, the others over 0.784.
    #[test]
    fn a_count_takes_its_argument() {
        let source = std::fs::read("tests/dice/steps.dice").unwrap();
        let template = std::fs::read_to_string("tests/dice/steps.pl").unwrap();
        let e = 0.784;
        for (k, answers) in [
            ("0", [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0]),
            ("1", [0.0, 0.0, 0.6, 0.0, 0.4, 0.0, 0.0, 0.0]),
            ("2", [0.0, 0.36, 0.0, 0.48, 0.0, 0.16, 0.0, 0.0]),
            (
                "3",
                [0.0, 0.0, 0.432 / e, 0.0, 0.288 / e, 0.0, 0.064 / e, 0.0],
            ),
        ] {
            let options = tddlog::network::ReadOptions {
                arguments: vec![k.to_string()],
                ..Default::default()
            };
            let input = tddlog::read(&source, tddlog::Format::Dice, &options).unwrap();
            assert_eq!(&*input.program, template.replace("$1", k), "{k}");
            let queries: Vec<String> = (0..8).map(|v| format!("x({v})")).collect();
            let expected: Vec<(&str, f64)> =
                queries.iter().map(String::as_str).zip(answers).collect();
            check_text(&format!("steps.dice {k}"), &input.program, &expected);
        }
    }

    /// With arguments, a Dice program's places stand for any of its
    /// integers: here a width, a uniform's bound and two counts, one of an
    /// iterate inside the loop's step. Read with each set of arguments, it
    /// answers as the program with the integers written in and the inner
    /// iterate written as calls in a row, and as by hand: r starts uniform
    /// over 0 to u - 1, and each of k steps adds n with probability 0.5,
    /// so that r is U + n B modulo 2^w, B of the binomial (k, 0.5).
    #[test]
    fn the_arguments_take_the_places_of_its_integers() {
        let placed = "fun g(x: int($1)) { x + int($1, 1) }\n\
                      fun f(x: int($1)) { if flip 0.5 then iterate(g, x, $2) else x }\n\
                      let r = iterate(f, uniform($1, 0, $3), $4) in r";
        for (w, n, u, k, answers) in [
            (3, 2, 2, 3, &[1, 1, 3, 3, 3, 3, 1, 1][..]),
            (
                4,
                3,
                4,
                2,
                &[1, 1, 1, 3, 2, 2, 3, 1, 1, 1, 0, 0, 0, 0, 0, 0][..],
            ),
        ] {
            let calls = (0..n).fold("x".to_string(), |x, _| format!("g({x})"));
            let literal = format!(
                "fun g(x: int({w})) {{ x + int({w}, 1) }}\n\
                 fun f(x: int({w})) {{ if flip 0.5 then {calls} else x }}\n\
                 let r = iterate(f, uniform({w}, 0, {u}), {k}) in r"
            );
            let options = tddlog::network::ReadOptions {
                arguments: [w, n, u, k].iter().map(u64::to_string).collect(),
                ..Default::default()
            };
            let input = tddlog::read(placed.as_bytes(), tddlog::Format::Dice, &options).unwrap();
            let what = format!("{w} {n} {u} {k}");
            for (program, text) in [
                ("places", input.program.to_string()),
                ("literal", read(&literal, &what)),
            ] {
                // r's atoms, as the reader names them: r_1(0), r_1(1), ...
                let query = text
                    .lines()
                    .find_map(|l| l.strip_prefix("query(")?.split('(').next())
                    .unwrap_or_else(|| panic!("{program} {what}: no query"))
                    .to_string();
                let queries: Vec<String> = (0..answers.len())
                    .map(|v| format!("{query}({v})"))
                    .collect();
                let expected: Vec<(&str, f64)> = queries
                    .iter()
                    .map(String::as_str)
                    .zip(answers.iter().map(|&a| f64::from(a) / 16.0))
                    .collect();
                check_text(&format!("{program} {what}"), &text, &expected);
            }
        }
    }

    /// An observation of false makes the evidence impossible, and Dice
    /// gives each value the probability 0: the reader writes evidence on an
    /// atom defined false, once however often it is observed, as
    /// tests/regress/false_observation.pl, on which ProbLog and tddlog find
    /// the evidence inconsistent.
    #[test]
    fn an_impossible_observation() {
        let program = read(
            "let x = flip 0.5 in\nlet _ = observe false in\nlet _ = observe false in\nx",
            "an impossible observation",
        );
        for line in [
            "false_observation :- fail.",
            "evidence(false_observation, true).",
        ] {
            assert_eq!(
                program.lines().filter(|l| *l == line).count(),
                1,
                "{program}"
            );
        }
        let options = Options {
            evidence_probability: true,
            ..Options::default()
        };
        let solution = tddlog::solve(&program, &options, &mut |_| {}).unwrap();
        assert!(solution.answers.is_none(), "{program}");
        assert_eq!(solution.evidence_probability.unwrap().to_f64(), 0.0);
    }

    /// Under `x == 1 || x == 3`, x takes the values 1 and 3 alone (the
    /// reader's unit tests check that the branch's bit 0 is the constant
    /// true); the answers by hand: x is 3 with probability 0.4, and 1
    /// otherwise.
    #[test]
    fn a_disjunctive_guard() {
        let program = read(
            "let x = discrete(0.1, 0.2, 0.3, 0.4) in\n\
             if x == int(2, 1) || x == int(2, 3) then x else int(2, 1)",
            "a disjunctive guard",
        );
        check_text(
            "a disjunctive guard",
            &program,
            &[
                ("result(0)", 0.0),
                ("result(1)", 0.6),
                ("result(2)", 0.0),
                ("result(3)", 0.4),
            ],
        );
    }

    /// A counter in a loop: the values the reader follows for n grow by
    /// one in each evaluation of the step, in more than twice as many
    /// evaluations as n has bits, and are widened to unknown. The answers
    /// by hand: after three steps that each add one with probability 0.5,
    /// n is k with probability C(3, k) / 8. Over 30 bits, without the
    /// widening, the reader would evaluate the step once for each of n's
    /// values and would not end: a read that takes a minute fails.
    #[test]
    fn a_counter() {
        let step = |w: u32| {
            format!(
                "fun step(n: int({w})) {{ if flip 0.5 then n + int({w}, 1) else n }}\n\
                 let n = iterate(step, int({w}, 0), 3) in\n"
            )
        };
        let binomial = [0.125, 0.375, 0.375, 0.125];
        let program = read(&format!("{}n", step(4)), "a counter of 4 bits");
        let names: Vec<String> = (0..16).map(|k| format!("n({k})")).collect();
        let expected: Vec<(&str, f64)> = names
            .iter()
            .enumerate()
            .map(|(k, name)| (name.as_str(), binomial.get(k).copied().unwrap_or(0.0)))
            .collect();
        check_text("a counter of 4 bits", &program, &expected);
        let source = format!("{}n == int(30, 2)", step(30));
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || sender.send(read(&source, "a counter of 30 bits")));
        let program = receiver
            .recv_timeout(std::time::Duration::from_secs(60))
            .expect("the reader ends after a few evaluations of the step");
        let solution = tddlog::solve(&program, &Options::default(), &mut |_| {}).unwrap();
        let answers = solution.answers.expect("consistent evidence");
        let [answer] = &answers[..] else {
            panic!("a counter of 30 bits: {} answers", answers.len());
        };
        check_text(
            "a counter of 30 bits",
            &program,
            &[(&answer.to_string(), 0.375)],
        );
    }

    /// Lists, `binomial` and `nth_bit`: the programs of Dice's own tests
    /// (its test/Test.ml, at commit 1d8a277) and their answers there, each
    /// a Boolean, the one query.
    #[test]
    fn lists_binomial_and_nth_bit() {
        let build = "fun build(n: int(2)): list(bool) {\n\
                     if n == int(2, 0) then ([] : list(bool))\n\
                     else if flip 0.5 then flip 0.2 :: build(n - int(2, 1))\n\
                     else build(n - int(2, 1))\n\
                     }\n\
                     let xs = build(int(2, 3)) in\n";
        let index = "fun index(n: int(2), xs: list(bool)): bool {\n\
                     if n == int(2, 0) then head xs else index(n - int(2, 1), tail xs)\n\
                     }\n\
                     let xs = [true, false, false] in\n";
        let (h, t) = (0.2, 0.8);
        let mut cases = vec![
            (
                "let b = binomial(3, 4, 0.25) in b == int(3, 1)".to_string(),
                0.421875,
            ),
            (
                "let b = binomial(5, 29, 0.5) in b <= int(5, 14)".into(),
                0.5,
            ),
            ("let b = binomial(3, 0, 0.5) in b == int(3, 0)".into(), 1.0),
            ("let b = binomial(3, 1, 0.3) in b == int(3, 1)".into(), 0.3),
            (
                "let f1 = discrete(0.1, 0.4, 0.3, 0.2) in nth_bit(int(2, 1), f1)".into(),
                0.6,
            ),
            (
                "let f1 = discrete(0.1, 0.4, 0.3, 0.2) in nth_bit(int(2, 0), f1)".into(),
                0.5,
            ),
            ("let a = int(2, 1) in nth_bit(int(2,1), a)".into(), 1.0),
            ("let a = int(2, 1) in nth_bit(int(2,0), a)".into(), 0.0),
            (
                "let xs = [true, false, false] in\n\
                 (head xs) && !(head (tail xs)) && !(head (tail (tail xs)))"
                    .into(),
                1.0,
            ),
            (
                "let xs = [true, false, false] in (length xs) == int(4, 3)".into(),
                1.0,
            ),
            (
                "let xs = [] : list(bool) in (length xs) == int(4, 0)".into(),
                1.0,
            ),
            (
                format!(
                    "{index}!index(int(2, 2), xs) && !index(int(2, 1), xs) && index(int(2, 0), xs)"
                ),
                1.0,
            ),
            (
                "let xs = [flip 0.2, flip 0.4] in\n\
                 let ys = if flip 0.5 then (head xs) :: xs else tail xs in\n\
                 head ys"
                    .into(),
                0.2 * 0.5 + 0.4 * 0.5,
            ),
            (format!("{build}(length xs) == int(4, 0)"), 0.125),
        ];
        // Of length 1, 2 and 3, each element true (0.2) or false (0.8).
        for (n, ways) in [(1, 3.0), (2, 3.0), (3, 1.0)] {
            for k in 0..1 << n {
                let mut conj = Vec::new();
                let mut p = 0.125 * ways;
                let mut at = "xs".to_string();
                for i in 0..n {
                    let set = k >> i & 1 == 1;
                    conj.push(format!("{}(head {at})", if set { "" } else { "!" }));
                    p *= if set { h } else { t };
                    at = format!("(tail {at})");
                }
                let text = format!(
                    "{build}if (length xs) == int(4, {n}) then {} else false",
                    conj.join(" && ")
                );
                cases.push((text, p));
            }
        }
        for (program, p) in &cases {
            let text = read(program, program);
            let solution = tddlog::solve(&text, &Options::default(), &mut |_| {})
                .unwrap_or_else(|e| panic!("{program}: {e}"));
            let answers = solution.answers.expect("consistent evidence");
            let [answer] = &answers[..] else {
                panic!("{program}: {} answers", answers.len());
            };
            check_text(program, &text, &[(&answer.to_string(), *p)]);
        }
    }

    /// Every Dice program of the benchmarks (data/dice and data/nodice, on
    /// the baselines branch) is read, its result queried. Skipped without
    /// them.
    #[test]
    fn the_benchmarks_programs_are_read() {
        for dir in ["data/dice", "data/nodice"] {
            let Ok(entries) = std::fs::read_dir(dir) else {
                eprintln!("no {dir} (the baselines branch)");
                continue;
            };
            for entry in entries {
                let path = entry.unwrap().path();
                if path.extension().is_some_and(|e| e == "dice") {
                    let name = path.to_str().unwrap();
                    let program = read(&std::fs::read_to_string(&path).unwrap(), name);
                    assert!(program.contains("query("), "{name}");
                }
            }
        }
    }

    /// The Dice suite's loop programs (data/dice, on the baselines branch)
    /// and their scaled versions, each `iterate` run for the number of
    /// steps tests/dice/loops.json gives: tddlog's answers against those
    /// it gave when Dice's loops were unrolled, to 1e-9, and against the
    /// suite's reference, ProbLog's d-DNNF (eight significant digits, so to
    /// 5e-8 of the answer) or else Alea.jl's (to 1e-9), none on the
    /// programs neither answers. A scaled version read with its count as
    /// the program's argument, `$1`, is the same program. The Dice paper's
    /// diamond and ladder are their ProbLog ports (data/dice/diamond.pl
    /// and ladder.pl), each read with its count as `$1`. Skipped without
    /// data/dice.
    #[test]
    fn the_loops() {
        let data = std::path::Path::new("data/dice");
        if !data.is_dir() {
            eprintln!("no data/dice (the baselines branch)");
            return;
        }
        let cases = Json::parse(&std::fs::read_to_string("tests/dice/loops.json").unwrap());
        let Json::Object(cases) = cases else {
            panic!("loops.json holds an object");
        };
        for (name, case) in &cases {
            let program = match case.get("program").str().strip_suffix(".pl") {
                // A loop of the Dice paper ported to ProbLog (diamond and
                // ladder), its count the program's argument, `$1`.
                Some(stem) => {
                    let Json::Number(k) = case.get("steps") else {
                        panic!("{name}: a ProbLog port takes its count as $1");
                    };
                    let source = std::fs::read_to_string(data.join(format!("{stem}.pl"))).unwrap();
                    let options = tddlog::network::ReadOptions {
                        arguments: vec![(*k as u64).to_string()],
                        ..Default::default()
                    };
                    tddlog::read(source.as_bytes(), tddlog::Format::Problog, &options)
                        .unwrap_or_else(|e| panic!("{name} with $1: {e}"))
                        .program
                        .into_owned()
                }
                None => {
                    let file = data.join(format!("{}.dice", case.get("program").str()));
                    let mut source = std::fs::read_to_string(&file).unwrap();
                    if let Json::Number(k) = case.get("steps") {
                        // The count as the program's argument, `$1`: the
                        // same program as the count written in.
                        let k = (*k as u64).to_string();
                        let options = tddlog::network::ReadOptions {
                            arguments: vec![k.clone()],
                            ..Default::default()
                        };
                        let placed = scaled(&source, "$1");
                        let input = tddlog::read(placed.as_bytes(), tddlog::Format::Dice, &options)
                            .unwrap_or_else(|e| panic!("{name} with $1: {e}"));
                        source = scaled(&source, &k);
                        assert_eq!(*input.program, read(&source, name), "{name} with $1");
                    }
                    read(&source, name)
                }
            };
            let run = common::run(&program, &Options::default())
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            let results = run.results.expect("evidence is consistent");
            // In order, by number: the unrolled translation named the
            // queries by the loop's length.
            assert_eq!(results.len(), case.get("queries").array().len(), "{name}");
            let probabilities: Vec<f64> = results.iter().map(|r| r.probability).collect();
            for (g, u) in probabilities.iter().zip(case.get("unrolled").array()) {
                assert!(
                    (g - u.number()).abs() <= 1e-9,
                    "{name}: {g} against {u:?} unrolled"
                );
            }
            if let Json::Object(_) = case.get("reference") {
                let reference = case.get("reference");
                let system = reference.get("system").str();
                let rel = if system.starts_with("problog") {
                    5e-8
                } else {
                    0.0
                };
                for (g, r) in probabilities.iter().zip(reference.get("answers").array()) {
                    let r = r.number();
                    assert!(
                        (g - r).abs() <= f64::max(1e-9, rel * r.abs()),
                        "{name}: {g} against {system}'s {r}"
                    );
                }
            }
        }
    }

    /// The Dice program `source` with the count of its first `iterate`
    /// call, the one the program's result reads, set to `k`: a number or a
    /// place.
    fn scaled(source: &str, k: &str) -> String {
        let i = source.find("iterate(").expect("an iterate call");
        let mut depth = 0;
        let mut j = i;
        for (at, c) in source[i..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        j = i + at;
                        break;
                    }
                }
                _ => {}
            }
        }
        let call = source[i..j].trim_end();
        let start = call.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        assert!(
            call[..start].trim_end().ends_with(','),
            "the iterate call ends in a count"
        );
        format!("{}{k}{}", &source[..i + start], &source[i + call.len()..])
    }

    /// A JSON value, as far as tests/dice/loops.json needs: no escapes in
    /// strings, no Booleans.
    #[derive(Debug)]
    enum Json {
        Null,
        Number(f64),
        Str(String),
        Array(Vec<Json>),
        Object(Vec<(String, Json)>),
    }

    impl Json {
        fn parse(text: &str) -> Json {
            let mut rest = text;
            let value = Json::value(&mut rest);
            assert!(rest.trim().is_empty(), "JSON: `{rest}` after the value");
            value
        }

        fn value(s: &mut &str) -> Json {
            *s = s.trim_start();
            let open = s.chars().next().expect("JSON: a value");
            match open {
                '{' | '[' => {
                    *s = &s[1..];
                    let mut items = Vec::new();
                    loop {
                        *s = s.trim_start();
                        if let Some(rest) = s.strip_prefix(['}', ']']) {
                            *s = rest;
                            break;
                        }
                        let key = if open == '{' {
                            let Json::Str(key) = Json::value(s) else {
                                panic!("JSON: a key");
                            };
                            *s = s.trim_start().strip_prefix(':').expect("JSON: `:`");
                            key
                        } else {
                            String::new()
                        };
                        items.push((key, Json::value(s)));
                        *s = s.trim_start();
                        *s = s.strip_prefix(',').unwrap_or(s);
                    }
                    if open == '{' {
                        Json::Object(items)
                    } else {
                        Json::Array(items.into_iter().map(|(_, v)| v).collect())
                    }
                }
                '"' => {
                    let end = s[1..].find('"').expect("JSON: a closing quote");
                    let out = s[1..=end].to_string();
                    *s = &s[end + 2..];
                    Json::Str(out)
                }
                _ if s.starts_with("null") => {
                    *s = &s[4..];
                    Json::Null
                }
                _ => {
                    let end = s.find([',', ']', '}']).unwrap_or(s.len());
                    let n = s[..end].trim().parse().expect("JSON: a number");
                    *s = &s[end..];
                    Json::Number(n)
                }
            }
        }

        fn get(&self, key: &str) -> &Json {
            let Json::Object(fields) = self else {
                panic!("JSON: {self:?} is not an object");
            };
            fields
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v)
                .unwrap_or_else(|| panic!("JSON: no {key}"))
        }

        fn str(&self) -> &str {
            match self {
                Json::Str(s) => s,
                _ => panic!("JSON: {self:?} is not a string"),
            }
        }

        fn number(&self) -> f64 {
            match self {
                Json::Number(x) => *x,
                _ => panic!("JSON: {self:?} is not a number"),
            }
        }

        fn array(&self) -> &[Json] {
            match self {
                Json::Array(xs) => xs,
                _ => panic!("JSON: {self:?} is not an array"),
            }
        }
    }

    /// Integer arithmetic modulo four, shifts, uniform, comparisons.
    #[test]
    fn arith() {
        check(
            "../tests/dice/arith.pl",
            &[
                ("w(0)", 0.321428571429),
                ("w(1)", 0.353571428571),
                ("w(2)", 0.325),
                ("w(3)", 0.0),
            ],
        );
    }

    /// Comparisons between two integer variables, xor and iff.
    #[test]
    fn compare() {
        check(
            "../tests/dice/compare.pl",
            &[
                ("result_1", 0.112676056338),
                ("result_2_1(0)", 0.131455399061),
                ("result_2_1(1)", 0.112676056338),
                ("result_2_1(2)", 0.107981220657),
                ("result_2_1(3)", 0.056338028169),
                ("result_2_1(4)", 0.112676056338),
                ("result_2_1(5)", 0.140845070422),
                ("result_2_1(6)", 0.18779342723),
                ("result_2_1(7)", 0.150234741784),
                ("result_2_2(0)", 0.0),
                ("result_2_2(1)", 0.281690140845),
                ("result_2_2(2)", 0.154929577465),
                ("result_2_2(3)", 0.281690140845),
                ("result_2_2(4)", 0.093896713615),
                ("result_2_2(5)", 0.18779342723),
            ],
        );
    }

    /// A random walk in a loop (`iterate`), observed at the end.
    #[test]
    fn walk() {
        check(
            "../tests/dice/walk.pl",
            &[
                ("x(0)", 0.0),
                ("x(1)", 0.245556733026),
                ("x(2)", 0.0),
                ("x(3)", 0.362357126637),
                ("x(4)", 0.0),
                ("x(5)", 0.190068881992),
                ("x(6)", 0.0),
                ("x(7)", 0.202017258345),
            ],
        );
    }

    /// Recursion past Dice's limit of ten nested calls.
    #[test]
    fn geometric() {
        check(
            "../tests/dice/geometric.pl",
            &[
                ("result(0)", 0.500244259893),
                ("result(1)", 0.250122129946),
                ("result(2)", 0.125061064973),
                ("result(3)", 0.0625305324866),
                ("result(4)", 0.0312652662433),
                ("result(5)", 0.0156326331216),
                ("result(6)", 0.00781631656082),
                ("result(7)", 0.00390815828041),
                ("result(8)", 0.00195407914021),
                ("result(9)", 0.000977039570103),
                ("result(10)", 0.000488519785051),
            ],
        );
    }

    /// A loop over a tuple state with an observation in the step.
    #[test]
    fn counter() {
        check(
            "../tests/dice/counter.pl",
            &[
                ("n2(0)", 0.118949715135),
                ("n2(1)", 0.305870696061),
                ("n2(2)", 0.327718602923),
                ("n2(3)", 0.187267773099),
                ("n2(4)", 0.0601932127818),
                ("n2(5)", 0.0),
                ("n2(6)", 0.0),
                ("n2(7)", 0.0),
                ("result_2_2", 0.247460985881),
            ],
        );
    }

    /// Recursion that ends on a constant (Dice's resources/).
    #[test]
    fn recursion() {
        check("../tests/dice/recursion.pl", &[("result_else_1", 0.125)]);
    }

    /// The Caesar cipher of Dice's README as a recursive loop.
    #[test]
    fn caesar_recur() {
        check(
            "../tests/dice/caesar-recur.pl",
            &[
                ("key(0)", 0.0036496350365),
                ("key(1)", 0.0583941605839),
                ("key(2)", 0.934306569343),
                ("key(3)", 0.0036496350365),
            ],
        );
    }

    /// The diamond network of the Dice paper, 100 steps, a loop over the
    /// step index.
    #[test]
    fn diamond() {
        check("../tests/dice/diamond.pl", &[("result_2", 0.995012354812)]);
    }

    /// The ladder network of the Dice paper, 100 steps.
    #[test]
    fn ladder() {
        check(
            "../tests/dice/ladder.pl",
            &[
                ("result_1_1", 0.475370841777),
                ("result_2_1", 0.475370841777),
            ],
        );
    }

    /// A network written as nested `discrete`s, its rows of thirds
    /// summing to 0.999999 (tests/dice/nested.dice); the answers by hand,
    /// which ProbLog and the baselines branch's exact evaluation of the
    /// Dice program give too.
    #[test]
    fn nested() {
        check(
            "../tests/dice/nested.pl",
            &[
                ("c(0)", 73.0 / 300.0),
                ("c(1)", 134.0 / 300.0),
                ("c(2)", 93.0 / 300.0),
            ],
        );
    }
}

/// LPADs as cplint reads them (tests/lpad/NAME.cplint.pl), read by
/// tddlog's LPAD reader (`tddlog::syntax::lpad`) as the program the
/// Python script lpad2problog.py wrote for each before the reader
/// replaced it (tests/lpad/NAME.pl), with cplint's PITA answers, which
/// ProbLog gives on that program too.
mod lpad {
    use super::*;

    #[test]
    fn each_lpad_is_read_as_the_program_lpad2problog_wrote() {
        let mut read = 0;
        for entry in std::fs::read_dir("tests/lpad").unwrap() {
            let path = entry.unwrap().path();
            let name = path.to_str().unwrap();
            let Some(stem) = name.strip_suffix(".cplint.pl") else {
                continue;
            };
            let source = std::fs::read_to_string(&path).unwrap();
            let lpad = tddlog::syntax::lpad::read(&source)
                .expect("an LPAD")
                .unwrap();
            // Those the script read.
            let Ok(written) = std::fs::read_to_string(format!("{stem}.pl")) else {
                continue;
            };
            assert_eq!(lpad.program + "\n", written, "{name}");
            read += 1;
        }
        assert_eq!(read, 2);
    }

    /// Annotated disjunctions, a head that takes what the others leave and
    /// a conjunction of evidence; a query under other evidence left out.
    #[test]
    fn coin() {
        check(
            "../tests/lpad/coin.cplint.pl",
            &[("heads(coin)", 0.6), ("tails(coin)", 0.4)],
        );
    }

    /// Database clauses outside the LPAD, called through db/1 and in a
    /// findall's goal.
    #[test]
    fn database() {
        check(
            "../tests/lpad/database.cplint.pl",
            &[
                ("trait(carl)", 0.196),
                ("sampled(carl)", 0.5),
                ("big_family", 0.9),
            ],
        );
    }

    /// PRISM's switches under PITA's default, each called once, with the
    /// answers computed by hand in the program's comments, which PITA
    /// gives too.
    #[test]
    fn msw() {
        check(
            "../tests/lpad/msw.cplint.pl",
            &[
                ("res(coin,heads)", 0.51),
                ("res(coin,tails)", 0.49),
                ("sneezing(bob)", 0.94),
            ],
        );
    }

    /// PRISM's switches under PITA's memoization: one choice for each
    /// instance of a switch, with the answers computed by hand in the
    /// program's comments, which PITA gives too.
    #[test]
    fn msw_memo() {
        check(
            "../tests/lpad/msw_memo.cplint.pl",
            &[
                ("two_heads", 0.6),
                ("mixed", 0.0),
                ("same(2)", 0.09),
                ("again(2)", 0.3),
            ],
        );
    }

    /// PITA's depth bound, with the answers computed by hand in the
    /// program's comment, which PITA gives too.
    #[test]
    fn depth_bound() {
        check(
            "../tests/lpad/depth_bound.cplint.pl",
            &[("small(s(0))", 0.35), ("small(s(s(0)))", 0.0), ("c", 0.5)],
        );
    }
}

/// The circuits that Alea.jl's tddlog backend (`write_problog`, on the
/// branch tddlog of Tractables/Alea.jl) writes for the Alea.jl programs
/// beside them, with the answers computed by hand in those programs'
/// comments, which Alea gives too.
mod alea {
    use super::*;

    /// examples/alea_dice.pl: two dice, the first at least 4; the sum 7
    /// and the first showing more.
    #[test]
    fn dice() {
        check("alea_dice.pl", &[("q1", 1.0 / 6.0), ("q2", 2.0 / 3.0)]);
    }

    /// A Boolean, and the distribution of a three-bit number over the
    /// worlds of its bits, under an observation.
    #[test]
    fn tiny_pr() {
        let other = 0.105 / 0.72;
        check(
            "../tests/alea/tiny_pr.pl",
            &[
                ("q1", 0.12 / 0.72),
                ("q2(0)", 0.0),
                ("q2(1)", other),
                ("q2(2)", 0.405 / 0.72),
                ("q2(3)", other),
                ("q2(4)", other),
                ("q2(5)", 0.0),
                ("q2(6)", 0.0),
                ("q2(7)", 0.0),
            ],
        );
    }

    /// The bits of a signed four-bit number uniform on -3, -2, -1, 1, 2:
    /// each is true in three of the five values.
    #[test]
    fn tiny_expectation() {
        check(
            "../tests/alea/tiny_expectation.pl",
            &[
                ("e1(1)", 0.6),
                ("e1(2)", 0.6),
                ("e1(3)", 0.6),
                ("e1(4)", 0.6),
            ],
        );
    }
}

/// The scaling programs of Roulette's evaluation, small, in
/// tests/roulette/, as the baselines branch's [`scripts/gen_roulette.py`](https://github.com/Tractables/tddlog/blob/baselines/scripts/gen_roulette.py)
/// writes them; that script's reference answers (a dynamic program over
/// each model's states), which its tests there check against an exact
/// enumeration of the Dice programs it writes and against Roulette's
/// answers.
mod roulette {
    use super::*;

    /// The Caesar cipher with one observed letter: the key's posterior.
    #[test]
    fn caesar() {
        check(
            "../tests/roulette/caesar-1.pl",
            &[
                ("key(0)", 0.0241312850374),
                ("key(1)", 0.0100015812331),
                ("key(2)", 0.0282004761475),
                ("key(3)", 0.0925918470297),
                ("key(4)", 0.0646902828605),
                ("key(5)", 0.0612140894499),
                ("key(6)", 0.000973702463819),
                ("key(7)", 0.0197246986845),
                ("key(8)", 0.076754718815),
                ("key(9)", 0.069004852329),
                ("key(10)", 0.0246015935577),
                ("key(11)", 0.0411544086511),
                ("key(12)", 0.0789324517457),
                ("key(13)", 0.0156452834762),
                ("key(14)", 0.0712234816528),
                ("key(15)", 0.0623080679644),
                ("key(16)", 0.0206039711355),
                ("key(17)", 0.0227817040662),
                ("key(18)", 0.0447635153391),
                ("key(19)", 0.0434855030558),
                ("key(20)", 0.0284458545058),
                ("key(21)", 0.0152567677421),
                ("key(22)", 0.0835026236708),
                ("key(23)", 2.41312850374e-06),
                ("key(24)", 2.41312850374e-06),
                ("key(25)", 2.41312925664e-06),
            ],
        );
    }

    /// The same with two letters, under `auto` and `closed`. The dynamic
    /// strategy is left out: on this program it grows past 20 GB.
    #[test]
    fn caesar_two_letters() {
        let file = "tests/roulette/caesar-2.pl";
        let source = std::fs::read_to_string(file).unwrap();
        let expected = [
            ("key(0)", 0.0424471725797),
            ("key(1)", 0.000280890177767),
            ("key(2)", 0.015985973189),
            ("key(3)", 0.204215841909),
            ("key(4)", 0.128272226805),
            ("key(5)", 0.0432783515262),
            ("key(6)", 0.00115152237828),
            ("key(7)", 0.0447380435651),
            ("key(8)", 0.0345129490155),
            ("key(9)", 0.141226454641),
            ("key(10)", 0.0440477760457),
            ("key(11)", 0.0243689084225),
            ("key(12)", 0.0516776915026),
            ("key(13)", 0.0201249223785),
            ("key(14)", 0.0890010946345),
            ("key(15)", 0.0509343185288),
            ("key(16)", 0.00903461472261),
            ("key(17)", 0.0546633480843),
            ("key(18)", 7.87394727604e-06),
            ("key(19)", 7.6491436327e-06),
            ("key(20)", 5.00365435789e-06),
            ("key(21)", 2.68368075862e-06),
            ("key(22)", 1.46881953129e-05),
            ("key(23)", 4.24471725797e-10),
            ("key(24)", 4.24471725797e-10),
            ("key(25)", 4.24471858232e-10),
        ];
        for strategy in [Strategy::Auto, Strategy::Trial(Kind::Closed)] {
            one(file, &source, &expected, strategy, Projection::default());
        }
    }

    /// Three diamonds in a row.
    #[test]
    fn diamond() {
        check("../tests/roulette/diamond-3.pl", &[("s(3)", 0.9998500075)]);
    }

    /// The perturbed-memory interpreter on five units of fuel.
    #[test]
    fn hardware() {
        check(
            "../tests/roulette/hardware-5.pl",
            &[
                ("res(0)", 0.000100019998999),
                ("res(1)", 9.98900709734e-05),
                ("res(2)", 9.99000509846e-05),
                ("res(3)", 0.999700069975),
                ("res(4)", 1.19904035492e-07),
            ],
        );
    }

    /// The same interpreter with cells of five bits, n = 2 and three
    /// units of fuel, written once over the iterations and the bits with
    /// the width a fact, as Roulette's program takes it: the totals a run
    /// can end with, and res(6) for a run out of fuel.
    #[test]
    fn hardware_bitwidth() {
        check(
            "../tests/roulette/hardware-bitwidth-5.pl",
            &[
                ("res(0)", 0.000100010000999),
                ("res(1)", 9.99799990005e-09),
                ("res(2)", 9.99899970006e-05),
                ("res(3)", 1.99900019998e-08),
                ("res(5)", 9.99400149980e-05),
                ("res(6)", 0.999700029999),
            ],
        );
    }

    /// The hidden Markov model, 3 steps: filtering joint.
    #[test]
    fn hmm_filtering_joint() {
        check(
            "../tests/roulette/hmm-filtering-joint-3.pl",
            &[("q", 0.124552678953)],
        );
    }

    /// The hidden Markov model, 3 steps: filtering marginal.
    #[test]
    fn hmm_filtering_marginal() {
        check(
            "../tests/roulette/hmm-filtering-marginal-3.pl",
            &[("q", 0.626965576917)],
        );
    }

    /// The hidden Markov model, 3 steps: marginal likelihood.
    #[test]
    fn hmm_marginal_likelihood() {
        check(
            "../tests/roulette/hmm-marginal-likelihood-3.pl",
            &[("q", 0.0942590625)],
        );
    }

    /// The hidden Markov model, 4 steps: smoothing joint.
    #[test]
    fn hmm_smoothing_joint() {
        check(
            "../tests/roulette/hmm-smoothing-joint-4.pl",
            &[("q", 0.194085985912)],
        );
    }

    /// The hidden Markov model, 4 steps: smoothing marginal.
    #[test]
    fn hmm_smoothing_marginal() {
        check(
            "../tests/roulette/hmm-smoothing-marginal-4.pl",
            &[("q", 0.451015571209)],
        );
    }

    /// A ladder of three rungs, the two last wires' joint as two marginals.
    #[test]
    fn ladder() {
        check(
            "../tests/roulette/ladder-3.pl",
            &[("o1(3)", 0.499000624875), ("o2(3)", 0.499000624875)],
        );
    }

    /// The Markov chain of the paper's Figure 2, three steps.
    #[test]
    fn motivating() {
        check("../tests/roulette/motivating-3.pl", &[("x(3)", 0.2729)]);
    }

    /// A 4-bit message through two noisy diamonds: its distribution and loss.
    #[test]
    fn network() {
        check(
            "../tests/roulette/network-2.pl",
            &[
                ("m(2,0)", 0.0),
                ("m(2,1)", 0.0),
                ("m(2,2)", 0.0),
                ("m(2,3)", 3.125e-06),
                ("m(2,4)", 0.0),
                ("m(2,5)", 3.125e-06),
                ("m(2,6)", 3.125e-06),
                ("m(2,7)", 0.002475),
                ("m(2,8)", 0.0),
                ("m(2,9)", 3.125e-06),
                ("m(2,10)", 3.125e-06),
                ("m(2,11)", 0.002475),
                ("m(2,12)", 3.125e-06),
                ("m(2,13)", 0.002475),
                ("m(2,14)", 0.002475),
                ("m(2,15)", 0.98010625),
                ("m(2,16)", 0.009975),
            ],
        );
    }
}

/// The circuits Roulette builds for the programs beside them, with the
/// answers or weights computed by hand in those programs' comments, which
/// Roulette gives too: in tests/roulette/lib/, programs of Roulette's
/// package, written by Roulette's tddlog engine (`roulette/engine/tddlog`,
/// on the branch tddlog of Tractables/roulette); in tests/roulette/,
/// programs of Roulette's PLDI 2025 artifact, written by the exporter the
/// engine replaced. qK(I) is the I-th value of the K-th query, in Racket's
/// `datum-order`.
mod roulette_circuits {
    use super::*;

    /// Observed `a or b`: a Boolean, a list, an integer and an equality.
    #[test]
    fn tiny_pr() {
        let pe = 0.72;
        check(
            "../tests/roulette/tiny_pr.pl",
            &[
                ("q1(0)", 0.03 / pe),
                ("q1(1)", 0.69 / pe),
                ("q2(0)", 0.42 / pe),
                ("q2(1)", 0.0),
                ("q2(2)", 0.18 / pe),
                ("q2(3)", 0.12 / pe),
                ("q3(0)", 0.3 / pe),
                ("q3(1)", 0.42 / pe),
                ("q3(2)", 0.0),
                ("q4(0)", 0.45 / pe),
                ("q4(1)", 0.27 / pe),
            ],
        );
    }

    /// An observation on one path of an `if`, and a constant query.
    #[test]
    fn tiny_path() {
        check(
            "../tests/roulette/tiny_path.pl",
            &[("q1(0)", 0.8), ("q1(1)", 0.2), ("q2(0)", 1.0)],
        );
    }

    /// A circuit of Roulette's package (tests/roulette/lib/), whose engine
    /// gives each value a weight: P(e) times its query's answer.
    fn weigh(file: &str, pe: f64, weights: &[(&str, f64)]) {
        let answers: Vec<(&str, f64)> = weights.iter().map(|&(q, w)| (q, w / pe)).collect();
        check(file, &answers);
        let data = std::fs::read(format!("examples/{file}")).unwrap();
        let input =
            tddlog::read(&data, tddlog::Format::of_path(file), &Default::default()).unwrap();
        let options = tddlog::Options {
            evidence_probability: true,
            ..tddlog::Options::default()
        };
        let solution = tddlog::solve(&input.program, &options, &mut |_| {})
            .unwrap_or_else(|e| panic!("{file}: {e}"));
        let (p, _) = input
            .evidence_probability(&solution)
            .expect("P(e) asked for");
        assert!((p - pe).abs() < 1e-12, "{file}: P(e) = {p} against {pe}");
    }

    /// No conjunct common to the guards asked: no evidence.
    #[test]
    fn lib_tiny() {
        weigh(
            "../tests/roulette/lib/tiny.pl",
            1.0,
            &[
                ("q1(0)", 0.31),
                ("q1(1)", 0.69),
                ("q2(0)", 0.42),
                ("q2(1)", 0.28),
                ("q2(2)", 0.18),
                ("q2(3)", 0.12),
                ("q3(1)", 0.18),
                ("q3(2)", 0.0),
            ],
        );
    }

    /// The observation common to the guards asked, as evidence, and random
    /// choices of probability 1 and 0.
    #[test]
    fn lib_diagnosis() {
        weigh(
            "../tests/roulette/lib/diagnosis.pl",
            0.26,
            &[
                ("q1(1)", 0.26),
                ("q2(1)", 0.08),
                ("q3(1)", 0.18),
                ("q4(1)", 0.0),
            ],
        );
    }

    /// The package's example language: each `query` calls `infer` for the
    /// value, with a failed observation's value (q1(3)), and for the
    /// The example language's `query`: the observation as evidence, which
    /// the guards of the values x (q1(0)) and y (q1(1)) do not show as a
    /// conjunct, so that a failed observation's value (q1(3)) and the
    /// observation's #f (q2(0)) answer 0.
    #[test]
    fn lib_disrupt() {
        weigh(
            "../tests/roulette/lib/disrupt.pl",
            0.72,
            &[
                ("q1(0)", 0.3),
                ("q1(1)", 0.42),
                ("q1(2)", 0.0),
                ("q1(3)", 0.0),
                ("q2(0)", 0.0),
                ("q2(1)", 0.72),
            ],
        );
    }
}

/// The literature families (generators and notes on the baselines branch),
/// each on a small program in tests/lit/; ProbLog's answers (ProbLog 2.3.0, `-k
/// ddnnf`, one query at a time), which [`scripts/lit_exact.py`](https://github.com/Tractables/tddlog/blob/baselines/scripts/lit_exact.py) also gives
/// (its tests/test_lit.py, on the same branch).
mod lit {
    use super::*;

    /// The sum of two digit classifications, after DeepProbLog and Scallop.
    #[test]
    fn mnist_sum() {
        check(
            "../tests/lit/mnist_sum.pl",
            &[
                ("sum(0)", 0.00140544),
                ("sum(1)", 0.00374336),
                ("sum(2)", 0.022827),
                ("sum(3)", 0.03859655),
                ("sum(4)", 0.00591345),
                ("sum(5)", 0.02648234),
                ("sum(6)", 0.04219473),
                ("sum(7)", 0.02116928),
                ("sum(8)", 0.05089386),
                ("sum(9)", 0.08413355),
                ("sum(10)", 0.04095259),
                ("sum(11)", 0.50704523),
                ("sum(12)", 0.02676586),
                ("sum(13)", 0.02359843),
                ("sum(14)", 0.02757976),
                ("sum(15)", 0.03501714),
                ("sum(16)", 0.00668589),
                ("sum(17)", 0.00121972),
                ("sum(18)", 0.03377582),
            ],
        );
    }

    /// cplint's blood type rules on a random pedigree of three generations
    /// of three, some blood types observed. Not under `check`: the
    /// right-linear orders of td and dynamic exceed the byte budget on its
    /// tables.
    #[test]
    fn pedigree() {
        let source = std::fs::read_to_string("tests/lit/pedigree.pl").unwrap();
        let expected = &[
            ("bloodtype(i2_0,a)", 0.31673708),
            ("bloodtype(i2_0,b)", 0.2366961),
            ("bloodtype(i2_0,ab)", 0.17176306),
            ("bloodtype(i2_0,null)", 0.19319018),
            ("bloodtype(i2_1,a)", 0.31798337),
            ("bloodtype(i2_1,b)", 0.23088535),
            ("bloodtype(i2_1,ab)", 0.18444069),
            ("bloodtype(i2_1,null)", 0.17794811),
            ("bloodtype(i2_2,a)", 0.31673708),
            ("bloodtype(i2_2,b)", 0.2366961),
            ("bloodtype(i2_2,ab)", 0.17176306),
            ("bloodtype(i2_2,null)", 0.19319018),
        ];
        for strategy in [Strategy::Trial(Kind::Closed), Strategy::Auto] {
            one("pedigree.pl", &source, expected, strategy, Projection::Off);
            one(
                "pedigree.pl",
                &source,
                expected,
                strategy,
                Projection::Cones { max_share: 1.0 },
            );
        }
        indicated(
            "pedigree.pl",
            &source,
            expected,
            true,
            Strategy::Trial(Kind::Families { search: true }),
            Rows::Classes,
        );
    }

    /// The dynamic sickness domain of the Tp-compilation paper over four
    /// steps, friendships cyclic within a step.
    #[test]
    fn sickness() {
        check(
            "../tests/lit/sickness.pl",
            &[
                ("sick(p0,3)", 0.8272),
                ("sick(p1,3)", 0.89632),
                ("sick(p2,3)", 0.712),
                ("sick(p3,3)", 0.52),
            ],
        );
    }

    /// A two-layer noisy-or diagnosis network, every finding observed.
    #[test]
    fn noisyor() {
        check(
            "../tests/lit/noisyor.pl",
            &[
                ("disease(d0)", 0.00028898761),
                ("disease(d1)", 0.23203622),
                ("disease(d2)", 0.21170946),
                ("disease(d3)", 0.00032129522),
                ("disease(d4)", 0.22811529),
                ("disease(d5)", 0.11132415),
            ],
        );
    }

    /// Mastermind: the code given the black and white pegs of a guess.
    #[test]
    fn mastermind() {
        check(
            "../tests/lit/mastermind.pl",
            &[
                ("code(1,c0)", 0.0),
                ("code(1,c1)", 0.35714286),
                ("code(1,c2)", 0.35714286),
                ("code(1,c3)", 0.28571429),
                ("code(2,c0)", 0.42857143),
                ("code(2,c1)", 0.28571429),
                ("code(2,c2)", 0.28571429),
                ("code(2,c3)", 0.0),
                ("code(3,c0)", 0.42857143),
                ("code(3,c1)", 0.28571429),
                ("code(3,c2)", 0.28571429),
                ("code(3,c3)", 0.0),
            ],
        );
    }

    /// The unsafe queries h0 and h1 and a safe one over a tuple-independent
    /// database.
    #[test]
    fn pdb() {
        check(
            "../tests/lit/pdb.pl",
            &[("h0", 0.2511066), ("h1", 0.64132759), ("safe", 0.50430046)],
        );
    }

    /// Boolean TPC-H queries over a tuple-independent database at SF
    /// 0.0004, as [`gen_tpch.py`](https://github.com/Tractables/tddlog/blob/baselines/scripts/gen_tpch.py) writes them: joins, selections and
    /// comparisons. q2 and q7 are the unsafe chain queries, on data small
    /// enough that their lineage still decomposes.
    #[test]
    fn tpch() {
        check(
            "../tests/lit/tpch.pl",
            &[
                ("q2", 0.017751203),
                ("q3", 0.02461413),
                ("q4", 0.46913878),
                ("q6", 0.61112731),
                ("q7", 0.0155477),
                ("q10", 0.048477216),
                ("q11", 0.080382831),
                ("q12", 0.17013583),
                ("q14", 0.33707206),
                ("q15", 0.58742125),
                ("q17", 0.38035305),
            ],
        );
    }

    /// examples/tpch_q2.pl: q2 alone over the five relations it reads of
    /// tpch.pl, whose answer it keeps, a formula of eight tuples that the
    /// example's header computes by hand.
    #[test]
    fn tpch_q2() {
        check("tpch_q2.pl", &[("q2", 0.017751203)]);
    }

    /// The same queries written through views ([`gen_tpch.py --views`](https://github.com/Tractables/tddlog/blob/baselines/scripts/gen_tpch.py)): a
    /// selection, a join or a subquery as an intermediate predicate. The
    /// answers are the flat program's, and the grounder inlines the views
    /// (src/ground/finish/inline.rs).
    #[test]
    fn tpch_views() {
        check(
            "../tests/lit/tpch_views.pl",
            &[
                ("q2", 0.017751203),
                ("q3", 0.02461413),
                ("q4", 0.46913878),
                ("q6", 0.61112731),
                ("q7", 0.0155477),
                ("q10", 0.048477216),
                ("q11", 0.080382831),
                ("q12", 0.17013583),
                ("q14", 0.33707206),
                ("q15", 0.58742125),
                ("q17", 0.38035305),
            ],
        );
    }

    /// Connection to a disease in a made-up graph in Biomine's format, as
    /// [`gen_biomine.py`](https://github.com/Tractables/tddlog/blob/baselines/scripts/gen_biomine.py) writes it: the union of the three best paths to each
    /// gene, and the whole component. Undirected and cyclic.
    #[test]
    fn biomine() {
        check(
            "../tests/lit/biomine3.pl",
            &[
                ("path(phenotype_mim_104300,gene_entrezgene_351)", 0.8622505),
                ("path(phenotype_mim_104300,gene_entrezgene_323)", 0.9107231),
                ("path(phenotype_mim_104300,gene_entrezgene_590)", 0.489378),
                ("path(phenotype_mim_104300,gene_entrezgene_5126)", 0.4204916),
            ],
        );
        check(
            "../tests/lit/biomine.pl",
            &[
                ("path(phenotype_mim_104300,gene_entrezgene_351)", 0.89274736),
                ("path(phenotype_mim_104300,gene_entrezgene_323)", 0.93024004),
                ("path(phenotype_mim_104300,gene_entrezgene_590)", 0.57842804),
                (
                    "path(phenotype_mim_104300,gene_entrezgene_5126)",
                    0.46925437,
                ),
            ],
        );
    }
}

/// Rows of tables with equal parameters, some excluding each other and some
/// not; ProbLog's answers (ProbLog 2.3.0).
#[test]
fn shared_rows() {
    let expected = [
        ("a(1)", 0.25),
        ("a(2)", 0.375),
        ("a(3)", 0.375),
        ("b(1)", 0.28666667),
        ("b(2)", 0.11333333),
        ("b(3)", 0.6),
        ("d(1)", 0.18333333),
        ("d(3)", 0.33333333),
        ("d(4)", 0.48333333),
        ("y", 0.3),
        ("z", 0.3276),
        ("x", 0.5),
    ];
    check("shared_rows.pl", &expected);
}

/// The rows of a table that hold one distribution read a class atom where
/// they exclude each other and read more than one parent, and only there;
/// ProbLog's answers (ProbLog 2.3.0).
#[test]
fn row_classes() {
    let expected = [
        ("a(1)", 0.15384615),
        ("a(2)", 0.46153846),
        ("a(3)", 0.38461538),
        ("b(t)", 0.60839161),
        ("c(x)", 0.4965035),
        ("c(y)", 0.37762238),
        ("c(z)", 0.12587413),
        ("w", 0.33332452),
        ("d", 0.5),
    ];
    check("row_classes.pl", &expected);
    let ground = ground_file("examples/row_classes.pl");
    let names: Vec<String> = ground.atoms().iter().map(|a| a.to_string()).collect();
    // c's six rows fall into two classes; e's classes are its values, w's
    // rows can hold together and d's read one parent, so none of them is
    // rewritten.
    assert_eq!(
        names.iter().filter(|a| a.starts_with("'$c_")).count(),
        2,
        "{names:?}"
    );
    assert!(
        names
            .iter()
            .filter(|a| a.starts_with("'$c_"))
            .all(|a| a.starts_with("'$c_c_")),
        "{names:?}"
    );
    assert_eq!(
        names.iter().filter(|a| a.starts_with("'$swc_")).count(),
        3,
        "{names:?}"
    );
    assert_eq!(
        names.iter().filter(|a| a.starts_with("'$sww_")).count(),
        4,
        "{names:?}"
    );
    assert_eq!(
        names.iter().filter(|a| a.starts_with("'$swd_")).count(),
        5,
        "{names:?}"
    );
}

/// Views over facts alone, read once or of one rule, are replaced by their
/// bodies in their readers (src/ground/finish/inline.rs), and so is an atom of one
/// rule read once whatever it reads; queried atoms, atoms read negatively,
/// values of an annotated disjunction, recursive atoms and a view whose
/// bodies would take too many copies stay. ProbLog's answers (ProbLog
/// 2.3.0, one query at a time).
#[test]
fn views() {
    check(
        "views.pl",
        &[
            ("q", 0.56323379),
            ("big(3,b)", 0.476),
            ("quiet(a)", 0.549312),
            ("quiet(b)", 0.45),
            ("quiet(c)", 0.7),
            ("second_only", 0.56),
            ("warm", 0.18),
            ("cold", 0.25),
            ("looped", 0.105),
            ("wide", 0.01562265),
        ],
    );
    let ground = ground_file("examples/views.pl");
    let names: Vec<String> = ground.atoms().iter().map(|a| a.to_string()).collect();
    for gone in [
        "ordered(",
        "home_supplier(",
        "local_order(",
        "shipped(",
        "big(1,a)",
        "big(2,a)",
        "buyer(a)",
        "buyer(b)",
    ] {
        assert!(
            !names.iter().any(|a| a.starts_with(gone)),
            "{gone} is inlined: {names:?}"
        );
    }
    for kept in [
        "big(3,b)",
        "busy(a)",
        "busy(b)",
        "colour(red)",
        "colour(blue)",
        "many",
    ] {
        assert!(names.iter().any(|a| a == kept), "{kept} stays: {names:?}");
    }
    // `looped`'s demand grounds `reach` from its bound end
    // (src/ground/front/linear.rs), the smaller grounding since the chain's base
    // case, true in every world, keeps one rule. One atom of the chain
    // stays, and the views inlined are 14.
    assert!(
        names.iter().any(|a| a == "'$r_reach_1'(1,3)"),
        "reach stays: {names:?}"
    );
    assert_eq!(ground.stats.inlined, 14, "{names:?}");
    // The body of `shipped(1)` that reads `item(1,1)` meets its complement
    // in `second_only`'s rule and is dropped.
    let second = names.iter().position(|a| a == "second_only").unwrap() as u32;
    let rules: Vec<_> = ground.rules().iter().filter(|r| r.head == second).collect();
    assert_eq!(rules.len(), 1, "{}", ground);
}

/// A derived atom whose rule bodies together are valid is certain
/// (src/ground/finish/cover.rs). The answers are ProbLog's.
#[test]
fn cover() {
    check(
        "cover.pl",
        &[
            ("u(1)", 0.2),
            ("t(1)", 0.9),
            ("w(1)", 0.145),
            ("y", 0.87),
            ("z", 1.0),
            ("z2", 0.7),
        ],
    );
    let ground = ground_file("examples/cover.pl");
    let names: Vec<String> = ground.atoms().iter().map(|a| a.to_string()).collect();
    // u's class atom is certain, and then t's: both tables read their
    // switches alone. w's class atom stays, and y and z2 are not certain.
    assert!(names.iter().any(|a| a.starts_with("'$c_w_")), "{names:?}");
    assert!(
        names
            .iter()
            .filter(|a| a.starts_with("'$c_"))
            .all(|a| a.starts_with("'$c_w_")),
        "{names:?}"
    );
    for r in ground.rules() {
        let head = &names[r.head as usize];
        if head.starts_with("u(") || head.starts_with("t(") {
            assert!(
                r.body.iter().all(|l| ground.is_fact(l.atom())),
                "{head} reads its switches alone"
            );
        }
        if head == "y" || head == "z2" {
            assert!(!r.body.is_empty(), "{head} is not certain");
        }
    }
}

/// examples/README.md, the index a reader finds the examples by, links
/// every file in `examples/`.
#[test]
fn the_index_lists_every_example() {
    let index = std::fs::read_to_string("examples/README.md").unwrap();
    for entry in std::fs::read_dir("examples").unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        assert!(
            name == "README.md" || index.contains(&format!("[{name}]({name})")),
            "examples/README.md does not list {name}"
        );
    }
}

/// The playground's larger examples (bindings/wasm/examples.js), as the
/// bindings solve them, against exact answers computed independently of
/// tddlog and ProbLog: a dynamic program over the grid's connectivity, the
/// dice sum's distribution in fractions, forward and backward over the
/// family's generations, a search for the codes the scores allow, the
/// stones heap by heap, and the robot's forward algorithm. Each takes about
/// a second or two under `auto`. Mastermind is checked under `closed`, which
/// answers it in under a second, as `auto` does where memory is limited;
/// `closed` runs out of memory or time on several of the others.
mod larger {
    use crate::common::assert_answers;
    use tddlog::{Kind, Options, Strategy};

    fn check(file: &str, expected: &[(&str, f64)], log10_pe: f64) {
        check_under(Strategy::Auto, file, expected, log10_pe);
    }

    fn check_under(strategy: Strategy, file: &str, expected: &[(&str, f64)], log10_pe: f64) {
        let data = std::fs::read(format!("examples/{file}")).unwrap();
        let input =
            tddlog::read(&data, tddlog::Format::of_path(file), &Default::default()).unwrap();
        let options = Options {
            strategy,
            evidence_probability: true,
            ..Options::default()
        };
        let solution = tddlog::solve(&input.program, &options, &mut |_| {})
            .unwrap_or_else(|e| panic!("{file}: {e}"));
        assert_answers(
            file,
            solution.answers.as_deref().expect("consistent evidence"),
            expected,
            1e-9,
        );
        let (_, log10) = input
            .evidence_probability(&solution)
            .expect("P(e) asked for");
        assert!(
            (log10 - log10_pe).abs() < 1e-9,
            "{file}: log10 P(e) = {log10} against {log10_pe}"
        );
    }

    #[test]
    fn grid_reliability() {
        check(
            "larger/grid_reliability.pl",
            &[
                ("reaches(8,8)", 0.085163906983),
                ("reaches(8,1)", 0.108944533606),
            ],
            0.0,
        );
    }

    #[test]
    fn dice_sum() {
        check(
            "larger/dice_sum.pl",
            &[
                ("prime", 0.163737706468),
                ("sevens", 0.142857142857),
                ("high", 0.00182302430809),
            ],
            0.0,
        );
    }

    #[test]
    fn dog_pedigree() {
        check(
            "larger/dog_pedigree.pl",
            &[
                ("shows(d(1,1),a)", 0.518137535803),
                ("shows(d(1,1),ab)", 0.0292381634438),
                ("shows(d(1,1),b)", 0.0573358853336),
                ("shows(d(1,1),o)", 0.39528841542),
                ("has(d(1,1),b)", 0.0865740487775),
                ("has(d(1,2),b)", 0.0877441576365),
                ("has(d(1,3),b)", 0.0883633033983),
                ("has(d(1,4),b)", 0.0883633033983),
                ("has(d(1,5),b)", 0.0877441576365),
                ("has(d(1,6),b)", 0.0865740487775),
                ("has(d(1,7),b)", 0.084397114572),
            ],
            -2.050210825765579,
        );
    }

    /// `families:0` answers dog_pedigree before `closed` or `td` takes a turn:
    /// both grow past 9 GB in turns that do not finish. Its first turn ends
    /// inside a join of its evidence walk, which the turn's end cuts short.
    #[test]
    fn dog_pedigree_is_answered_by_its_families_trial_alone() {
        let file = "larger/dog_pedigree.pl";
        let data = std::fs::read(format!("examples/{file}")).unwrap();
        let input =
            tddlog::read(&data, tddlog::Format::of_path(file), &Default::default()).unwrap();
        let options = Options {
            evidence_probability: true,
            ..Options::default()
        };
        let mut notes = Vec::new();
        tddlog::solve(&input.program, &options, &mut |p| {
            if let tddlog::Progress::Answered(run) = p {
                notes.extend(run.vtree_notes.iter().cloned());
            }
        })
        .unwrap();
        let others: Vec<_> = notes
            .iter()
            .filter(|n| n.starts_with("trial: ") && !n.starts_with("trial: families:0 "))
            .collect();
        assert!(others.is_empty(), "{others:#?}");
    }

    #[test]
    fn mastermind() {
        // 2192 codes are consistent with the scores; a colour's probability
        // at the first peg is its share of them.
        let share = |codes: f64| codes / 2192.0;
        check_under(
            Strategy::Trial(Kind::Closed),
            "larger/mastermind.pl",
            &[
                ("code(1,1)", 0.0),
                ("code(1,2)", 0.0),
                ("code(1,3)", 0.0),
                ("code(1,4)", 0.0),
                ("code(1,5)", 0.0),
                ("code(1,6)", 0.0),
                ("code(1,7)", 0.0),
                ("code(1,8)", share(586.0)),
                ("code(1,9)", share(502.0)),
                ("code(1,10)", share(828.0)),
                ("code(1,11)", share(276.0)),
                ("code(1,12)", 0.0),
            ],
            -9.609334402759167,
        );
    }

    #[test]
    fn stones() {
        check(
            "larger/stones.pl",
            &[
                ("win(1)", 0.6),
                ("win(2)", 0.696),
                ("win(4)", 0.508271616),
                ("win(5)", 0.546749927424),
                ("win(10)", 0.593404502099),
                ("win(50)", 0.601997552254),
                ("win(4000)", 0.601997578692),
            ],
            0.0,
        );
    }

    #[test]
    fn robot() {
        check(
            "larger/robot.pl",
            &[
                ("at(400,1)", 0.000753783329927),
                ("at(400,2)", 0.0250366111806),
                ("at(400,3)", 0.0203417719893),
                ("at(400,4)", 0.00296430798699),
                ("at(400,5)", 0.135799230715),
                ("at(400,6)", 0.015962539863),
                ("at(400,7)", 0.112224825303),
                ("at(400,8)", 0.0126669608722),
                ("at(400,9)", 0.665833407746),
                ("at(400,10)", 0.00098898502858),
                ("at(400,11)", 0.00225543177311),
                ("at(400,12)", 0.00517214421171),
            ],
            -103.13838857010707,
        );
    }
}
