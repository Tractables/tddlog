
use super::*;
use crate::ground::front::normalize::normalize;
use crate::syntax::parse_program;

fn rewritten(src: &str) -> Option<Vec<String>> {
    let n = normalize(&parse_program(src).unwrap(), Default::default()).unwrap();
    rewrite(&n).map(|(m, _)| m.rules.iter().map(|r| r.to_string()).collect())
}

#[test]
fn closure_from_a_source() {
    let text = rewritten(
            "0.5::e(1,2). 0.5::e(2,3).\npath(X,Y) :- e(X,Y).\npath(X,Y) :- e(X,Z), path(Z,Y).\nquery(path(1,Y)).\n",
        )
        .unwrap();
    assert!(text.contains(&"'$r_path_2'(1,1).".to_string()), "{text:?}");
    assert!(
        text.contains(&"'$r_path_2'($S0,Z) :- '$r_path_2'($S0,X), e(X,Z).".to_string()),
        "{text:?}"
    );
    assert!(
        text.contains(&"path($S0,Y) :- '$r_path_2'($S0,X), e(X,Y).".to_string()),
        "{text:?}"
    );
    assert!(!text.iter().any(|t| t.contains("path(Z,Y)")), "{text:?}");
}

#[test]
fn closure_to_a_target() {
    let text =
        rewritten("0.5::e(1,2).\np(X,Y) :- e(X,Y).\np(X,Y) :- p(X,Z), e(Z,Y).\nquery(p(X,2)).\n")
            .unwrap();
    assert!(text.contains(&"'$r_p_2'(2,2).".to_string()), "{text:?}");
    assert!(
        text.contains(&"'$r_p_2'($S0,Z) :- '$r_p_2'($S0,Y), e(Z,Y).".to_string()),
        "{text:?}"
    );
    assert!(
        text.contains(&"p(X,$S0) :- '$r_p_2'($S0,Y), e(X,Y).".to_string()),
        "{text:?}"
    );
}

/// A step recursion written with its recursive call first, as with its
/// step first, is rewritten to one program: the step's atom binds the
/// call's arguments before the negation reads them, so that ProbLog's
/// reading of the rewritten rules is the program's (`modes`).
/// Written in its order, the negation asked `q(P, T)` with `T` free, and
/// the rewritten program was resolved top-down: an event calculus of
/// 1 000 steps, its rules written so, took 2.8 s to ground against
/// 0.1 s.
#[test]
fn a_step_recursion_is_rewritten_alike_in_either_order() {
    use crate::ground::front::modes::tests_unbound;
    let facts = "0.5::h(p,0). 0.5::h(p,1). 0.5::h(p,2).\n0.3::q(p,1).\nnext(0,1). next(1,2). next(2,3).\ns(P,T1) :- h(P,T), next(T,T1).\nquery(s(p,3)).\n";
    let linear = |step: &str| {
        let src = format!("{facts}{step}\n");
        let n = normalize(&parse_program(&src).unwrap(), Default::default()).unwrap();
        assert!(!tests_unbound(&n).unwrap(), "{step}");
        let (m, names) = rewrite(&n).expect("rewrites");
        assert_eq!(names, ["s/2"]);
        let rules: Vec<String> = m.rules.iter().map(|r| r.to_string()).collect();
        assert!(!tests_unbound(&m).unwrap(), "{step}: {rules:?}");
        rules
    };
    assert_eq!(
        linear("s(P,T1) :- s(P,T), \\+ q(P,T), next(T,T1)."),
        linear("s(P,T1) :- next(T,T1), s(P,T), \\+ q(P,T).")
    );
}

#[test]
fn declines() {
    let closure = "0.5::e(1,2).\npath(X,Y) :- e(X,Y).\npath(X,Y) :- e(X,Z), path(Z,Y).\n";
    // A query with the source unbound.
    assert!(rewritten(&format!("{closure}query(path(X,2)).\n")).is_none());
    // A use elsewhere with the source unbound.
    assert!(rewritten(&format!("{closure}q(X) :- path(X,2).\nquery(q(1)).\n")).is_none());
    // Two recursive calls.
    assert!(
        rewritten("0.5::e(1,2).\np(X,Y) :- e(X,Y).\np(X,Y) :- p(X,Z), p(Z,Y).\nquery(p(1,Y)).\n")
            .is_none()
    );
    // Mutual recursion.
    assert!(rewritten("0.5::e(1,2).\np(X,Y) :- e(X,Y).\np(X,Y) :- e(X,Z), q(Z,Y).\nq(X,Y) :- p(X,Y).\nquery(p(1,Y)).\n").is_none());
    // The passed argument read by a step.
    assert!(
        rewritten(
            "0.5::e(1,2).\np(X,Y) :- e(X,Y).\np(X,Y) :- e(X,Z), e(Z,Y), p(Z,Y).\nquery(p(1,Y)).\n"
        )
        .is_none()
    );
    // A chain of ground rules, ground as written.
    assert!(
        rewritten(
            "0.5::r(1). 0.5::r(2).\ns(0).\ns(1) :- s(0), r(1).\ns(2) :- s(1), r(2).\nquery(s(2)).\n"
        )
        .is_none()
    );
}

#[test]
fn the_rewrite_grounds_within_a_bound() {
    use crate::ground::engine::{GroundError, ground_normalized};
    let n = normalize(
            &parse_program("0.5::e(1,2). 0.5::e(2,3). 0.5::e(3,1).\npath(X,Y) :- e(X,Y).\npath(X,Y) :- e(X,Z), path(Z,Y).\nquery(path(1,Y)).\n")
                .unwrap(),
            Default::default(),
        )
        .unwrap();
    let (linear, _) = rewrite(&n).unwrap();
    let size = ground_normalized(&linear, None).unwrap().size();
    assert!(ground_normalized(&linear, Some(size)).is_ok());
    assert!(matches!(
        ground_normalized(&linear, Some(size - 1)),
        Err(GroundError::OverBound)
    ));
}
