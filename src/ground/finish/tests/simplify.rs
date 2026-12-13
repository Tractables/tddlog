
use super::*;
use crate::ground::Prob;
use crate::ground::program::test_program;
use crate::syntax::Atom;
use GLit::{Neg, Pos};

/// A program of facts of probabilities `facts`, atoms 0 on, and
/// `derived` derived atoms after them, with `rules`.
fn program(facts: &[f64], derived: usize, rules: &[(AtomId, &[GLit])]) -> GroundProgram {
    test_program(facts, derived, rules, &[])
}

fn rules_of(gp: &GroundProgram) -> Vec<(AtomId, Vec<GLit>)> {
    gp.rules()
        .iter()
        .map(|r| (r.head, r.body.clone()))
        .collect()
}

#[test]
fn certain_atoms_that_decide_no_other_drop_out_of_the_bodies() {
    // 0 is certain, 1 free and 2 impossible: 3 and 4 keep a rule each.
    let mut gp = program(
        &[1.0, 0.5, 0.0],
        2,
        &[
            (3, &[Pos(0), Pos(1)]),
            (3, &[Pos(2)]),
            (4, &[Neg(2), Pos(1)]),
            (4, &[Neg(1)]),
        ],
    );
    propagate_certain(&mut gp);
    assert_eq!(
        rules_of(&gp),
        [
            (3, vec![Pos(1)]),
            (4, vec![Pos(1)]),
            (4, vec![Neg(1)]),
            (0, vec![])
        ]
    );
    assert_eq!(
        gp.kinds()[..3],
        [
            AtomKind::Derived,
            AtomKind::Fact(Prob::new(0.5)),
            AtomKind::Derived
        ]
    );
}

#[test]
fn certain_atoms_decide_the_atoms_that_read_them_in_turn() {
    // 3 :- 0 is certain, and with it 7 :- 3; 5 :- 2 is impossible.
    let rules: &[(AtomId, &[GLit])] = &[
        (3, &[Pos(0)]),
        (4, &[Pos(3), Pos(1)]),
        (5, &[Pos(2)]),
        (6, &[Neg(5), Pos(1)]),
        (7, &[Pos(3)]),
        (7, &[Pos(1)]),
    ];
    let mut gp = program(&[1.0, 0.5, 0.0], 5, rules);
    propagate_certain(&mut gp);
    assert_eq!(
        rules_of(&gp),
        [
            (3, vec![]),
            (4, vec![Pos(1)]),
            (6, vec![Pos(1)]),
            (7, vec![]),
            (0, vec![])
        ]
    );
}

/// Atoms 1 and 2 read fact 0 alone, as `conn(a,b)` and `conn(b,a)`
/// read `edge(a,b)`: 1 becomes the fact and 3 reads it twice. Atom 6
/// reads fact 4 alone, as does 7, but 8 reads 4 negated: 4 stays.
#[test]
fn atoms_that_read_one_fact_alone_are_that_fact() {
    let rules: &[(AtomId, &[GLit])] = &[
        (1, &[Pos(0)]),
        (2, &[Pos(0)]),
        (3, &[Pos(1), Pos(5)]),
        (3, &[Pos(2)]),
        (6, &[Pos(4)]),
        (7, &[Pos(4)]),
        (8, &[Neg(4), Pos(6), Pos(7)]),
    ];
    let mut gp = program(&[0.5, 0.0, 0.0, 0.0, 0.3, 0.2], 3, rules);
    for kind in &mut gp.kinds_mut()[1..4] {
        *kind = AtomKind::Derived;
    }
    gp.queries = vec![
        (Atom::default(), Some(3), true),
        (Atom::default(), Some(8), true),
    ];
    alias_fact_atoms(&mut gp);
    // 0 and 2 go; 1 is the fact of probability 0.5.
    assert_eq!(
        gp.kinds()[..4],
        [
            AtomKind::Fact(Prob::new(0.5)),
            AtomKind::Derived,
            AtomKind::Fact(Prob::new(0.3)),
            AtomKind::Fact(Prob::new(0.2))
        ]
    );
    assert_eq!(
        rules_of(&gp),
        [
            (1, vec![Pos(0), Pos(3)]),
            (1, vec![Pos(0)]),
            (4, vec![Pos(2)]),
            (5, vec![Pos(2)]),
            (6, vec![Neg(2), Pos(4), Pos(5)])
        ]
    );
}

/// A chain `conn :- edge :- sw` aliases in two passes, and an alias a
/// query names keeps a rule that reads the fact. Where only a queried
/// cube reads the two, a third pass makes a fact of the one named.
#[test]
fn aliases_chain_and_named_ones_keep_a_rule() {
    let rules: &[(AtomId, &[GLit])] = &[
        (1, &[Pos(0)]),
        (2, &[Pos(1)]),
        (3, &[Pos(1)]),
        (4, &[Pos(2), Pos(3)]),
    ];
    let mut gp = program(&[0.5], 4, rules);
    gp.queries = vec![(Atom::default(), Some(3), true)];
    let mut asked = gp.clone();
    gp.evidence = vec![(Atom::default(), Some(4), true)];
    alias_fact_atoms(&mut gp);
    // 1 is the fact first, then 2 is, and 3 keeps `3 :- 2`.
    assert_eq!(
        gp.kinds()[..],
        [
            AtomKind::Fact(Prob::new(0.5)),
            AtomKind::Derived,
            AtomKind::Derived
        ]
    );
    assert_eq!(
        rules_of(&gp),
        [(1, vec![Pos(0)]), (2, vec![Pos(0), Pos(0)])]
    );
    assert_eq!((gp.queries[0].1, gp.evidence[0].1), (Some(1), Some(2)));
    asked.queries.push((Atom::default(), Some(4), true));
    alias_fact_atoms(&mut asked);
    assert_eq!(
        asked.kinds()[..],
        [AtomKind::Fact(Prob::new(0.5)), AtomKind::Derived]
    );
    assert_eq!(rules_of(&asked), [(1, vec![Pos(0), Pos(0)])]);
    assert_eq!(
        asked.queries.iter().map(|q| q.1).collect::<Vec<_>>(),
        [Some(0), Some(1)]
    );
}

/// A fact that a query asks and a queried cube reads is aliased all the
/// same: the query asks, and the cube reads, the atom that takes its
/// place. An observed fact keeps its identity.
#[test]
fn a_query_and_a_queried_cube_ask_the_alias_of_a_fact() {
    // 2 :- 0 aliases fact 0, which query and cube 4 :- 0, 1 ask; 3 is
    // observed.
    let rules: &[(AtomId, &[GLit])] = &[
        (2, &[Pos(0)]),
        (3, &[Pos(2), Pos(1)]),
        (4, &[Pos(0), Pos(1)]),
    ];
    let mut gp = program(&[0.5, 0.25], 3, rules);
    gp.queries = vec![
        (Atom::default(), Some(0), true),
        (Atom::default(), Some(4), true),
    ];
    gp.evidence = vec![(Atom::default(), Some(3), true)];
    let mut observed = gp.clone();
    alias_fact_atoms(&mut gp);
    // 0 goes, and 2 is the fact, as 1 and the rest renumbered.
    assert_eq!(
        gp.kinds()[..],
        [
            AtomKind::Fact(Prob::new(0.25)),
            AtomKind::Fact(Prob::new(0.5)),
            AtomKind::Derived,
            AtomKind::Derived
        ]
    );
    assert_eq!(
        rules_of(&gp),
        [(2, vec![Pos(1), Pos(0)]), (3, vec![Pos(1), Pos(0)])]
    );
    assert_eq!(
        gp.queries.iter().map(|q| q.1).collect::<Vec<_>>(),
        [Some(1), Some(3)]
    );
    observed.evidence.push((Atom::default(), Some(0), true));
    let rules = rules_of(&observed);
    alias_fact_atoms(&mut observed);
    assert_eq!(rules_of(&observed), rules);
}

/// A body that reads certain fact 0 twice, as an alias leaves
/// `conn(a,b), conn(b,a)`, still waits on 1: 2 is not certain.
#[test]
fn a_certain_atom_read_twice_satisfies_its_literals_once() {
    let mut gp = program(
        &[1.0, 0.5],
        2,
        &[(2, &[Pos(0), Pos(0), Pos(1)]), (3, &[Pos(0)])],
    );
    propagate_certain(&mut gp);
    assert_eq!(rules_of(&gp), [(2, vec![Pos(1)]), (3, vec![]), (0, vec![])]);
}

#[test]
fn a_program_without_certain_atoms_is_left_as_it_is() {
    let mut gp = program(
        &[0.5, 0.5],
        2,
        &[(2, &[Pos(0), Neg(1)]), (3, &[Pos(2)]), (3, &[Neg(0)])],
    );
    let before = rules_of(&gp);
    propagate_certain(&mut gp);
    assert_eq!(rules_of(&gp), before);
}
