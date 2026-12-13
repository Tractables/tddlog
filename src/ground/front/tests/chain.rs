
use super::*;
use crate::ground::front::normalize::normalize;
use crate::syntax::parse_program;

fn linearized(src: &str) -> Option<Vec<String>> {
    let n = normalize(&parse_program(src).unwrap(), Default::default()).unwrap();
    linearize(&n).map(|m| m.rules.iter().map(|r| r.to_string()).collect())
}

const CLOSURE: &str =
    "0.5::e(1,2). 0.5::e(2,3). 0.5::e(3,1).\np(X,Y) :- e(X,Y).\np(X,Y) :- p(X,Z), p(Z,Y).\n";

#[test]
fn a_chain_rule_from_a_source_goes_right_linear() {
    let text = linearized(&format!("{CLOSURE}query(p(1,Y)).\n")).unwrap();
    assert!(
        text.contains(&"p(X,$W) :- e(X,Y), p(Y,$W).".to_string()),
        "{text:?}"
    );
    assert!(text.contains(&"p(X,Y) :- e(X,Y).".to_string()), "{text:?}");
    assert!(
        !text.iter().any(|t| t.contains("p(X,Z), p(Z,Y)")),
        "{text:?}"
    );
}

#[test]
fn a_chain_rule_to_a_target_goes_left_linear() {
    let text = linearized(&format!("{CLOSURE}query(p(X,2)).\n")).unwrap();
    assert!(
        text.contains(&"p($W,Y) :- p($W,X), e(X,Y).".to_string()),
        "{text:?}"
    );
}

#[test]
fn the_body_order_of_the_chain_does_not_matter() {
    let text =
        linearized("0.5::e(1,2).\np(A,B) :- e(A,B).\np(A,B) :- p(C,B), p(A,C).\nquery(p(1,B)).\n")
            .unwrap();
    assert!(
        text.contains(&"p(A,$W) :- e(A,B), p(B,$W).".to_string()),
        "{text:?}"
    );
}

#[test]
fn every_exit_gives_a_step_and_a_probabilistic_exit_keeps_its_switch() {
    let text = linearized(
            "0.5::e(1,2). 0.5::f(2,3).\np(X,Y) :- e(X,Y).\n0.3::p(X,Y) :- f(Y,X).\np(a,b).\np(X,Y) :- p(X,Z), p(Z,Y).\nquery(p(1,Y)).\n",
        )
        .unwrap();
    assert!(
        text.contains(&"p(X,$W) :- e(X,Y), p(Y,$W).".to_string()),
        "{text:?}"
    );
    assert!(
        text.contains(&"p(a,$W) :- p(b,$W).".to_string()),
        "{text:?}"
    );
    let switched = text
        .iter()
        .find(|t| t.starts_with("p(X,$W) :- f(Y,X)"))
        .expect("the probabilistic exit's step");
    assert!(switched.contains("sw"), "{switched}");
}

#[test]
fn declines() {
    // Another rule reads p besides the chain rule.
    assert!(linearized("0.5::e(1,2).\np(X,Y) :- e(X,Y).\np(X,Y) :- e(X,Z), p(Z,Y).\np(X,Y) :- p(X,Z), p(Z,Y).\nquery(p(1,Y)).\n").is_none());
    // The chain rule with another literal.
    assert!(linearized("0.5::e(1,2). 0.5::g(2).\np(X,Y) :- e(X,Y).\np(X,Y) :- p(X,Z), g(Z), p(Z,Y).\nquery(p(1,Y)).\n").is_none());
    // Not a chain: the join is on the wrong argument.
    assert!(
        linearized("0.5::e(1,2).\np(X,Y) :- e(X,Y).\np(X,Y) :- p(X,Z), p(Y,Z).\nquery(p(1,Y)).\n")
            .is_none()
    );
    // Mutual recursion through an exit.
    assert!(linearized("0.5::e(1,2).\np(X,Y) :- q(X,Y).\nq(X,Y) :- e(X,Y).\nq(X,Y) :- p(Y,X).\np(X,Y) :- p(X,Z), p(Z,Y).\nquery(p(1,Y)).\n").is_none());
    // No exit.
    assert!(linearized("p(X,Y) :- p(X,Z), p(Z,Y).\nquery(p(1,2)).\n").is_none());
}
