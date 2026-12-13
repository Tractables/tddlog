
use super::*;
use crate::ground::program::test_program;
use GLit::{Neg, Pos};

#[test]
fn settles_what_the_propagation_alone_decides() {
    // Fact 0 of 0.3, 1 of 0.6; a :- f0. b :- \+f0. c :- a, f1. c :- b.
    // Observing c and a fixes f0 and then f1 through c's one live rule,
    // and every derived atom: P(e) = 0.3 · 0.6.
    let rules: &[(AtomId, &[GLit])] = &[
        (2, &[Pos(0)]),
        (3, &[Neg(0)]),
        (4, &[Pos(2), Pos(1)]),
        (4, &[Pos(3)]),
    ];
    let mut gp = test_program(&[0.3, 0.6], 3, rules, &[(4, true), (2, true)]);
    let (conditioned, weight) = settle(&mut gp).expect("settled");
    assert_eq!((conditioned.facts, conditioned.atoms), (2, 1));
    assert!((weight.to_f64() - 0.18).abs() < 1e-12);
    assert_eq!(
        gp.kinds()[..2],
        [
            AtomKind::Fact(Prob::new(1.0)),
            AtomKind::Fact(Prob::new(1.0))
        ]
    );
    // The fixed facts propagated, every derived atom is certain, and
    // its observation dropped, as one of b (false) would be.
    crate::ground::finish::simplify::propagate_certain(&mut gp);
    drop_settled_evidence(&mut gp);
    assert!(gp.evidence.is_empty());
    assert!(!gp.rules().iter().any(|r| r.head == 3));
    // Observing c alone leaves f0 open, and with it a and b.
    let mut gp = test_program(&[0.3, 0.6], 3, rules, &[(4, true)]);
    let before = gp.clone();
    assert!(settle(&mut gp).is_none());
    assert_eq!(gp.rules(), before.rules());
    // A derived atom that depends on itself: p :- p, observed, is
    // fixed and its rule holds, but its least model is false.
    let mut gp = test_program(&[], 1, &[(0, &[Pos(0)])], &[(0, true)]);
    assert!(settle(&mut gp).is_none());
    // A rule that reads an atom numbered after its head leaves the
    // components to tell: a :- b. b :- f0, with a observed, is
    // acyclic and settled; a :- b. b :- a, both observed, is a cycle.
    let mut gp = test_program(&[0.3], 2, &[(1, &[Pos(2)]), (2, &[Pos(0)])], &[(1, true)]);
    let (conditioned, weight) = settle(&mut gp).expect("settled");
    assert_eq!((conditioned.facts, conditioned.atoms), (1, 1));
    assert!((weight.to_f64() - 0.3).abs() < 1e-12);
    let mut gp = test_program(
        &[],
        2,
        &[(0, &[Pos(1)]), (1, &[Pos(0)])],
        &[(0, true), (1, true)],
    );
    assert!(settle(&mut gp).is_none());
}
