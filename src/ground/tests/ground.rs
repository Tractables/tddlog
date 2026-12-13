use super::{GroundOptions, Stage, finish_kept, ground, ground_keeping};

/// A program kept as simplified and finished with its views in place
/// is the program ground with them in place: on a program whose view
/// the first finish inlines, on one whose evidence the propagation
/// settles, and on one ground from its bound end.
#[test]
fn a_kept_grounding_finished_again_is_the_grounding_under_its_options() {
    let sources = [
        "0.3::s. 0.6::a. 0.2::b. 0.4::c.
             v :- a, c.
             m :- s, v. m :- \\+s, b.
             t :- m, s. t :- \\+m, \\+s.
             query(t).",
        "0.3::a. 0.6::b.
             x :- a. y :- x, b. z :- \\+y.
             evidence(a, true). evidence(b, true).
             query(z).",
        include_str!("../../../examples/linear_path.pl"),
    ];
    // The first program's `m` and `s` are a variable of two bits,
    // which the grounder would write over its values, its view `v`
    // with it (`values`).
    let first = GroundOptions {
        values: false,
        ..GroundOptions::default()
    };
    let again = GroundOptions {
        views: false,
        ..first
    };
    for (i, source) in sources.into_iter().enumerate() {
        let program = crate::syntax::parse_program(source).expect("parses");
        let (gp, kept) = ground_keeping(&program, &first, 0).expect("grounds");
        let plain = ground(&program, &first).expect("grounds");
        assert_eq!(gp.to_string(), plain.to_string());
        let kept = kept.expect("kept");
        match i {
            0 => assert!(plain.stats.inlined > 0),
            1 => assert!(matches!(kept.stage, Stage::Settled(_))),
            _ => assert_eq!(plain.stats.from_bound_end, ["path/2"]),
        }
        let finished = finish_kept(kept, &again);
        let expected = ground(&program, &again).expect("grounds");
        assert_eq!(finished.to_string(), expected.to_string(), "{source}");
        assert_eq!(
            format!("{:?} {:?}", finished.weight, finished.stats),
            format!("{:?} {:?}", expected.weight, expected.stats),
            "{source}"
        );
        assert_eq!(finished.options, again);
        assert_eq!(finished.stats.inlined, 0);
        let (_, none) = ground_keeping(&program, &first, usize::MAX).expect("grounds");
        assert!(none.is_none());
    }
}

/// A loop over a time index written as recursion is grounded level by
/// level, which proves atoms constant as their levels complete
/// (tests/regress/levels.pl, against ProbLog), and one whose level
/// rises through a successor relation given by its facts
/// (tests/regress/levels_successor.pl, by hand); a recursion with no
/// rising level is not, nor one whose relation has a clause that does
/// not rise.
#[test]
fn a_rising_level_is_grounded_level_by_level() {
    let opts = GroundOptions::default();
    let source = include_str!("../../../tests/regress/levels.pl");
    let program = crate::syntax::parse_program(source).expect("parses");
    let gp = ground(&program, &opts).expect("grounds");
    assert!(gp.stats.levels > 0 && gp.stats.constants > 0);
    let source = include_str!("../../../tests/regress/levels_successor.pl");
    let program = crate::syntax::parse_program(source).expect("parses");
    assert!(ground(&program, &opts).expect("grounds").stats.levels > 0);
    let flat = format!("{source}\nnext(4,4).");
    let program = crate::syntax::parse_program(&flat).expect("parses");
    assert_eq!(ground(&program, &opts).expect("grounds").stats.levels, 0);
    let source = include_str!("../../../examples/linear_path.pl");
    let program = crate::syntax::parse_program(source).expect("parses");
    assert_eq!(ground(&program, &opts).expect("grounds").stats.levels, 0);
}

/// A loop's steps counted from a fact ground as its steps given as
/// facts do (tests/regress/levels_count.pl against levels.pl): an atom
/// true in every world, the count's fact or a step derived from it,
/// reads as true in the graph that proves a level's atoms constant,
/// and any(T), on(T) or not, is proved true in both.
#[test]
fn a_loops_count_read_as_a_fact_grounds_as_its_steps_given() {
    let opts = GroundOptions::default();
    let ground_of = |source: &str| {
        let program = crate::syntax::parse_program(source).expect("parses");
        ground(&program, &opts).expect("grounds")
    };
    let given = ground_of(include_str!("../../../tests/regress/levels.pl"));
    let counted = ground_of(include_str!("../../../tests/regress/levels_count.pl"));
    assert_eq!(counted.to_string(), given.to_string());
    // any(3) proved true: on(4)'s rules, grounded after level 3, do
    // not read it
    let text = counted.to_string();
    assert!(
        text.lines()
            .all(|l| l.starts_with("any(3)") || !l.contains("any(3)")),
        "{text}"
    );
}

/// A loop of n steps grounds in walks that grow with n, written over its
/// steps or from its end ([`engine`]'s `IsKey`). Over its steps, it is
/// ground level by level; from its end, each new `s(J)` reaches its
/// demand through `J is T - 1`. Trying every step for each link, 3 000
/// steps walked 27 million body literals over the steps, when the
/// bound-end rewrite of the loop was ground as well, and 54 million from
/// the end.
#[test]
fn a_loop_grounds_in_walks_linear_in_its_length() {
    let n: u64 = 3000;
    let steps = include_str!("../../../tests/regress/bound_end_chain.pl")
        .replace("(12)", &format!("({n})"));
    let from_end = format!(
        "s(0).\n\
             s(T) :- T > 0, J is T - 1, s(J), route(J).\n\
             s(T) :- T > 0, J is T - 1, s(J), \\+route(J), \\+drop(J).\n\
             0.5::route(T).\n0.0001::drop(T).\nquery(s({n})).\n"
    );
    for (writing, source) in [("steps", steps), ("from_end", from_end)] {
        let program = crate::syntax::parse_program(&source).expect("parses");
        let gp = ground(&program, &GroundOptions::default()).expect("grounds");
        assert!(
            gp.stats.walked <= 100 * n,
            "{writing}: {} body literals walked",
            gp.stats.walked
        );
    }
}

/// A loop over its steps, ground level by level, is not ground again
/// from its bound end: a query that binds the end walks the body
/// literals that one leaving it free walks, for which the bound-end
/// rewrite declines.
#[test]
fn a_loop_ground_by_levels_is_not_ground_from_its_bound_end() {
    let bound = include_str!("../../../tests/regress/bound_end_chain.pl");
    let free = bound.replace("query(s(12)).", "query(s(T)).");
    assert_ne!(free, bound);
    let [bound, free] = [bound, free.as_str()].map(|source| {
        let program = crate::syntax::parse_program(source).expect("parses");
        ground(&program, &GroundOptions::default()).expect("grounds")
    });
    assert!(bound.stats.levels > 0);
    assert!(bound.stats.from_bound_end.is_empty());
    assert_eq!(bound.stats.walked, free.stats.walked);
}

/// The bound-end rewrite is ground only while it stays within the
/// first grounding, in the literals it resolves as well as in what it
/// keeps. Written down from its query, a loop's chain from the bound
/// end is resolved top-down, which calls `step(J)` once for each `J`,
/// and each call enumerates `between(1, n, T1)`: work quadratic in the
/// steps for a grounding linear in them, 50 s at 10 000 steps. Under
/// twice the first grounding's size, what it keeps fits and its work
/// does not.
#[test]
fn the_bound_end_rewrite_gives_up_once_its_work_passes_the_first_grounding() {
    let n = 400;
    let source = format!(
        "0.5::route(T) :- step(T).\n\
             0.0001::drop(T) :- step(T).\n\
             step(T) :- between(1, {n}, T1), T is T1 - 1.\n\
             s(0).\n\
             s(T) :- T > 0, J is T - 1, s(J), route(J).\n\
             s(T) :- T > 0, J is T - 1, s(J), \\+route(J), \\+drop(J).\n\
             query(s({n})).\n"
    );
    let program = crate::syntax::parse_program(&source).expect("parses");
    let (program, counted) = super::lowering::lower(&program).expect("lowers");
    let norm = super::normalize::normalize(&program, counted).expect("normalizes");
    let opts = GroundOptions::default();
    let written = std::sync::Arc::default();
    let (_, size, _) = super::ground_norm(&norm, &opts, None, 0, &written).expect("grounds");
    let (linear, rewritten) = super::linear::rewrite(&norm).expect("rewrites");
    assert_eq!(rewritten, ["s/1"]);
    assert!(matches!(
        super::ground_norm(&linear, &opts, Some(2 * size), 0, &written),
        Err(super::GroundError::OverBound)
    ));
}

/// Under a demand, the atoms of facts are numbered as the demand reaches
/// them, in the order the rules first read them, and not in the order
/// of the facts; a fact no rule reads comes last where a query names
/// it, and is left out where nothing does.
#[test]
fn facts_under_a_demand_are_numbered_as_read() {
    let facts = |queries: &str| -> Vec<String> {
        let source = format!(
            "0.5::e(3,4). 0.5::e(2,3). 0.5::e(5,6). 0.5::e(1,2).\n\
                 p(X,Y) :- e(X,Y).\np(X,Y) :- e(X,Z), p(Z,Y).\nquery(p(1,4)).\n{queries}"
        );
        let program = crate::syntax::parse_program(&source).expect("parses");
        let norm = super::normalize::normalize(&program, Default::default()).expect("normalizes");
        let magic = super::magic::rewrite(&norm).expect("rewrites").program;
        let gp = super::engine::ground_normalized(&magic, None).expect("grounds");
        gp.atoms()
            .iter()
            .zip(gp.kinds())
            .filter(|(_, k)| matches!(k, super::AtomKind::Fact(_)))
            .map(|(a, _)| a.to_string())
            .collect()
    };
    assert_eq!(
        facts("query(e(5,6)).\n"),
        ["e(1,2)", "e(2,3)", "e(3,4)", "e(5,6)"]
    );
    assert_eq!(facts(""), ["e(1,2)", "e(2,3)", "e(3,4)"]);
}

/// A rule whose body atoms are all true in every world makes its head
/// so, and the head's other derivations are not kept: each atom of a
/// closure of deterministic facts has one rule
/// (tests/regress/certain_closure.pl, by hand).
#[test]
fn a_closure_of_deterministic_facts_keeps_a_rule_per_atom() {
    let source = include_str!("../../../tests/regress/certain_closure.pl");
    let program = crate::syntax::parse_program(source).expect("parses");
    let (lowered, _) = super::lowering::lower(&program).expect("lowers");
    let norm = super::normalize::normalize(&lowered, Default::default()).expect("normalizes");
    let magic = super::magic::rewrite(&norm).expect("rewrites").program;
    let gp = super::engine::ground_normalized(&magic, None).expect("grounds");
    let eq: Vec<super::AtomId> = gp
        .rules()
        .iter()
        .map(|r| r.head)
        .filter(|&h| &*gp.atoms()[h as usize].name == "eq")
        .collect();
    let atoms: rustc_hash::FxHashSet<super::AtomId> = eq.iter().copied().collect();
    assert!(atoms.len() >= 36, "{}", atoms.len());
    assert_eq!(eq.len(), atoms.len());
}
/// `source` ground on each route that takes it: as it stands, by
/// levels where its recursion has them, after the magic rewrite,
/// top-down, and through the whole pipeline.
fn on_each_route(source: &str) -> Vec<(&'static str, Result<(), super::GroundError>)> {
    use super::{engine, lowering, magic, normalize};
    let program = crate::syntax::parse_program(source).expect("parses");
    let (lowered, counted) = lowering::lower(&program).expect("lowers");
    let norm = normalize::normalize(&lowered, counted).expect("normalizes");
    let mut out = vec![("plain", engine::ground_normalized(&norm, None).map(drop))];
    if let Some(levels) = engine::ground_by_levels(&norm, None).transpose() {
        out.push(("levels", levels.map(drop)));
    }
    if let Some(rewritten) = magic::rewrite(&norm) {
        out.push((
            "magic",
            engine::ground_normalized(&rewritten.program, None).map(drop),
        ));
    }
    out.push(("top-down", engine::topdown::ground(&norm, None).map(drop)));
    out.push((
        "pipeline",
        ground(&program, &GroundOptions::default()).map(drop),
    ));
    out
}

/// ProbLog reads a body in the order of the clause, and stops with an
/// arithmetic error only for a binding that every literal before the
/// arithmetic accepts. The grounder may evaluate `Z is 4/X` before the
/// guard `W > 0` written before it, which reads another variable; with
/// no `W > 0` it must not stop on `X = 0`, on any route, and with one
/// it must (ProbLog 2.3.0: `q` 0, else "Division by zero"). The
/// programs: a rule, the guard in a rule whose demand drops it, a loop
/// ground by levels, and a recursion whose rounds join from the
/// recursive atom, written second.
#[test]
fn an_arithmetic_error_is_raised_only_where_the_literals_before_it_hold() {
    let programs = [
        "b(0). b(2). c(0). 0.5::e.
             q :- b(X), c(W), W > 0, Z is 4/X, Z > 1, e.
             query(q).",
        "b(0). b(2). c(0). t(2). 0.5::e.
             r(Z) :- t(Z), e.
             q :- c(W), W > 0, b(X), Z is 4/X, r(Z).
             query(q).",
        "b(0). b(2). c(0). 0.5::e.
             s(0).
             s(T) :- s(T0), T0 < 3, b(X), c(W), W > 0, Z is 4/X, Z > 1, e, T is T0 + 1.
             query(s(3)).",
        "e(1,2). e(2,3). b(0). b(2). c(0). 0.5::f.
             p(X,Y) :- e(X,Y), f.
             p(X,Y) :- e(Z,Y), p(X,Z), b(V), c(W), W > 0, U is 4/V, U > 1.
             query(p(1,3)).",
    ];
    for (k, source) in programs.iter().enumerate() {
        let routes = on_each_route(source);
        if k == 2 {
            assert!(routes.iter().any(|(r, _)| *r == "levels"), "{source}");
        }
        for (route, got) in routes {
            assert!(got.is_ok(), "{route}: {source}: {got:?}");
        }
        let reached = source.replace("c(0).", "c(0). c(1).");
        for (route, got) in on_each_route(&reached) {
            assert!(
                matches!(&got, Err(super::GroundError::Arithmetic(e)) if e.contains("division by zero")),
                "{route}: {reached}: {got:?}"
            );
        }
    }
}

/// ProbLog calls a rule only with the bindings its queries and evidence
/// ask for, where the routes without demand (plain, levels, a program
/// without variables, a predicate the rewrite reads as given) and a
/// demand that drops a failing guard evaluate others: `p(1)` must not
/// stop on `p(0)`'s division by zero, and `p(X)` must (ProbLog 2.3.0).
/// Top-down and the pipeline give ProbLog's outcome on each; the other
/// routes are printed, not asserted.
#[test]
fn an_arithmetic_error_no_query_reaches_does_not_stop_the_grounding() {
    let p = "q(0). q(1). 0.5::e. p(X) :- q(X), Y is 1/X, e. ";
    let programs = [
        (format!("{p} query(p(1))."), true),
        (format!("{p} r(X) :- p(X). query(r(1))."), true),
        (format!("{p} s(1). r :- s(X), p(X). query(r)."), true),
        (format!("{p} evidence(p(1)). query(e)."), true),
        (
            "0.5::e. p(0) :- 1/0 > 0, e. p(1) :- e. query(p(1)).".into(),
            true,
        ),
        (
            "s(0,0). s(0,1). 0.5::e.
                 s(T,X) :- s(T0,X), T0 < 3, T is T0+1, Y is 1/X, e.
                 query(s(3,1))."
                .into(),
            true,
        ),
        (
            "b(0). b(1). c(0). 0.5::e. p(X) :- b(X), Y is 1/X, e.
                 r :- c(W), W > 0, b(X), p(X). query(r)."
                .into(),
            true,
        ),
        (format!("{p} query(p(X))."), false),
        (format!("{p} r(X) :- p(X). query(r(X))."), false),
    ];
    for (source, answered) in &programs {
        for (route, got) in on_each_route(source) {
            eprintln!(
                "{route}: {}: {source}",
                if got.is_ok() { "ok" } else { "error" }
            );
            if route == "top-down" || route == "pipeline" {
                match got {
                    Ok(()) => assert!(answered, "{route}: {source}: answered"),
                    Err(super::GroundError::Arithmetic(e)) => {
                        assert!(!answered, "{route}: {source}: {e}");
                        assert!(e.contains("division by zero"), "{route}: {source}: {e}");
                    }
                    Err(e) => panic!("{route}: {source}: {e:?}"),
                }
            }
        }
    }
}

/// The errors other than arithmetic that a binding raises, each in a
/// program whose queries do not reach the binding and in one whose
/// queries do: ProbLog 2.3.0 answers the first and stops on the
/// second. A findall whose result is bound to no list, `=..` of no
/// list, of an empty list and of a list whose first item is no atom
/// (call mode errors), call/1 of a number (a type error) and of a goal
/// no clause defines (no clauses), a probability out of range and one
/// that is no number; the queries ask for `p(1)` or `p(0)`, or `t`,
/// whose guard `W > 0` fails before `p(0)` is called unless `c(1)` is
/// given. Top-down and the pipeline give ProbLog's outcome; the other
/// routes, and the route chosen before the top-down retry (`routed`),
/// are printed, not asserted. Last, call/1 of a built-in, which ProbLog
/// and tddlog both answer, and heads whose probabilities sum past one,
/// which ProbLog takes (`p(0)` 0.7) and tddlog refuses.
#[test]
fn an_error_of_a_binding_no_query_reaches_does_not_stop_the_grounding() {
    let p = |facts: &str, rule: &str| {
        [
            format!("{facts} 0.5::e. {rule} query(p(1))."),
            format!("{facts} 0.5::e. {rule} query(p(0))."),
        ]
    };
    let guarded = |facts: &str, rule: &str| {
        let t = "b(0). b(1). t :- c(W), W > 0, b(X), p(X). query(t).";
        [
            format!("{facts} c(0). 0.5::e. {rule} {t}"),
            format!("{facts} c(1). 0.5::e. {rule} {t}"),
        ]
    };
    let findall = "p(X) :- q(X, R), findall(Y, r(Y), R), e.";
    let univ = "p(X) :- q(X, L), T =.. L, e.";
    let call = "p(X) :- q(X, G), call(G), e.";
    let flexible = "P::p(X) :- q(X, P).";
    let programs = [
        (
            p("q(0, foo). q(1, [a]). r(a).", findall),
            Some("which is no list"),
        ),
        (
            guarded("q(0, foo). q(1, [a]). r(a).", findall),
            Some("which is no list"),
        ),
        (p("q(0, foo). q(1, [f, a]).", univ), Some("foo: no list")),
        (p("q(0, []). q(1, [f, a]).", univ), Some("an empty list")),
        (
            p("q(0, [1, a]). q(1, [f, a]).", univ),
            Some("first item is no atom"),
        ),
        (p("q(0, 3). q(1, r). r.", call), Some("which is no goal")),
        (p("q(0, nosuch). q(1, r). r.", call), Some("nosuch/0")),
        (p("q(0, 2). q(1, 0.5).", flexible), Some("out of range")),
        (
            guarded("q(0, 2). q(1, 0.5).", flexible),
            Some("out of range"),
        ),
        (p("q(0, a). q(1, 0.5).", flexible), Some("not a number")),
        (p("q(0, true). q(1, r). r.", call), None),
        (
            p(
                "q(0, 0.7, 0.6). q(1, 0.3, 0.2).",
                "P::p(X); Q::b(X) :- q(X, P, Q).",
            ),
            Some("sum to"),
        ),
    ];
    for ([unreached, reached], why) in &programs {
        for (source, refused) in [(unreached, false), (reached, why.is_some())] {
            let norm = {
                let parsed = crate::syntax::parse_program(source).expect("parses");
                let (lowered, counted) = super::lowering::lower(&parsed).expect("lowers");
                super::normalize::normalize(&lowered, counted).expect("normalizes")
            };
            let routed = super::route(&norm, None, &mut false).map(drop);
            for (route, got) in std::iter::once(("routed", routed)).chain(on_each_route(source)) {
                eprintln!("{route}: {:?}: {source}", got.as_ref().err());
                if route == "top-down" || route == "pipeline" {
                    match got {
                        Ok(()) => assert!(!refused, "{route}: {source}: answered"),
                        Err(e) => {
                            assert!(refused, "{route}: {source}: {e}");
                            let why = why.expect("refused");
                            assert!(e.to_string().contains(why), "{route}: {source}: {e}");
                        }
                    }
                }
            }
        }
    }
}
