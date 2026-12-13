
use super::*;
use crate::ground::program::test_program;
use crate::syntax::Atom;
use GLit::{Neg, Pos};

/// A program of facts of probabilities `facts`, atoms 0 on, and after
/// them an atom per clause of `clauses`, of one rule with that body,
/// observed false.
fn program(facts: &[f64], clauses: &[&[GLit]]) -> GroundProgram {
    let atom = |i: usize| (facts.len() + i) as AtomId;
    let rules: Vec<(AtomId, &[GLit])> = clauses
        .iter()
        .enumerate()
        .map(|(i, &body)| (atom(i), body))
        .collect();
    let evidence: Vec<(AtomId, bool)> = (0..clauses.len()).map(|i| (atom(i), false)).collect();
    test_program(facts, clauses.len(), &rules, &evidence)
}

/// The propagation of `gp`'s evidence, the clauses it leaves and the
/// facts it finds equal.
fn propagated(gp: &GroundProgram) -> (Propagation<'_>, Clauses, Vec<(AtomId, AtomId, bool)>) {
    let mut p = Propagation::with_sets(gp, &[], Vec::new());
    for &(_, a, v) in &gp.evidence {
        assert!(p.assign(a.expect("an atom"), v).is_ok());
    }
    assert!(p.run().is_ok(), "the clauses can hold");
    let clauses = p.clauses();
    let Ok(equal) = p.equal_facts(&clauses, &[]) else {
        panic!("no fact equals its negation")
    };
    (p, clauses, equal)
}

/// The gates of [`program`]`(facts, clauses)`.
fn gates_of(facts: &[f64], clauses: &[&[GLit]]) -> Vec<Gate> {
    let gp = program(facts, clauses);
    let (p, clauses, equal) = propagated(&gp);
    p.gates(&clauses, &equal)
}

/// The facts of the gates of [`program`]`(facts, clauses)` that nothing
/// else reads, with the facts of `asked` queried.
fn unread_of(facts: &[f64], clauses: &[&[GLit]], asked: &[AtomId]) -> Vec<AtomId> {
    let gp = program(facts, clauses);
    let (p, clauses, equal) = propagated(&gp);
    let queries: Vec<_> = asked
        .iter()
        .map(|&a| (Atom::default(), Some(a), true))
        .collect();
    p.unread(p.gates(&clauses, &equal), &queries)
        .iter()
        .map(|gate| gate.fact)
        .collect()
}

#[test]
fn the_first_live_rule_is_found_whatever_order_rules_die_and_revive_in() {
    // An atom of a rule on each of `n` facts: a fact made false kills
    // its rule, the facts in an order of their own, and the trail taken
    // back to a mark revives the rules killed after it.
    let n = 23;
    let facts = vec![0.5; n];
    let h = n as AtomId;
    let bodies: Vec<[GLit; 1]> = (0..n).map(|i| [Pos(i as AtomId)]).collect();
    let rules: Vec<(AtomId, &[GLit])> = bodies.iter().map(|b| (h, &b[..])).collect();
    let gp = test_program(&facts, 1, &rules, &[]);
    let mut p = Propagation::with_sets(&gp, &[], Vec::new());
    // The first live rule found without the place the search starts at.
    let scan = |p: &Propagation| {
        p.by_head[h as usize]
            .iter()
            .position(|&ri| p.killer[ri] == u32::MAX)
            .expect("a live rule")
    };
    let kill = |p: &mut Propagation, f: usize| {
        if p.val[f] == Truth::Unknown && p.live[h as usize] > 1 {
            assert!(p.assign(f as AtomId, false).is_ok());
            assert!(p.run().is_ok());
        }
        assert_eq!(p.first_live(h), scan(p));
    };
    let mut marks = Vec::new();
    for k in 0..n {
        if k % 4 == 0 {
            marks.push(p.trail.len());
        }
        kill(&mut p, (7 * k + 3) % n);
    }
    while let Some(mark) = marks.pop() {
        p.undo(mark);
        assert_eq!(p.first_live(h), scan(&p));
        for k in 0..marks.len() + 2 {
            kill(&mut p, (5 * k + 1) % n);
        }
    }
    p.undo(0);
    assert_eq!(p.first_live(h), 0);
}

fn gate(fact: AtomId, or: bool, inputs: &[GLit], clauses: &[u32]) -> Gate {
    Gate {
        fact,
        or,
        inputs: inputs.to_vec(),
        clauses: clauses.to_vec(),
    }
}

#[test]
fn a_clause_and_its_binary_clauses_define_an_or_or_an_and() {
    // 2 is the OR of 0 and 1: `0 -> 2`, `1 -> 2`, `2 -> 0 or 1`.
    let or: &[&[GLit]] = &[
        &[Pos(0), Neg(2)],
        &[Pos(1), Neg(2)],
        &[Pos(2), Neg(0), Neg(1)],
    ];
    assert_eq!(
        gates_of(&[0.2, 0.3, 0.5], or),
        [gate(2, true, &[Pos(0), Pos(1)], &[0, 1, 2])]
    );
    // 2 is the AND of 0 and not 1, the long clause first.
    let and: &[&[GLit]] = &[
        &[Neg(2), Pos(0), Neg(1)],
        &[Pos(2), Neg(0)],
        &[Pos(2), Pos(1)],
    ];
    assert_eq!(
        gates_of(&[0.2, 0.3, 0.5], and),
        [gate(2, false, &[Pos(0), Neg(1)], &[1, 2, 0])]
    );
    // Of another probability, it is left alone.
    assert_eq!(gates_of(&[0.2, 0.3, 0.4], or), []);
    // Without one of the binary clauses, 2 is not the OR.
    assert_eq!(gates_of(&[0.2, 0.3, 0.5], &or[1..]), []);
    // The exactly-one constraint of 0, 1 and 2, all of one half: 0 is
    // the AND of not 1 and not 2, and the clause between 1 and 2 stays.
    let one: &[&[GLit]] = &[
        &[Neg(0), Neg(1), Neg(2)],
        &[Pos(0), Pos(1)],
        &[Pos(0), Pos(2)],
        &[Pos(1), Pos(2)],
    ];
    assert_eq!(
        gates_of(&[0.5, 0.5, 0.5], one),
        [gate(0, false, &[Neg(1), Neg(2)], &[1, 2, 0])]
    );
}

#[test]
fn a_gate_is_read_on_the_literals_the_propagation_leaves_open() {
    // 3 is the OR of 0, 1 and 2, and a unit clause makes 2 false: the
    // clauses on 2 are dead or shorter, and 3 is the OR of 0 and 1.
    let clauses: &[&[GLit]] = &[
        &[Pos(0), Neg(3)],
        &[Pos(1), Neg(3)],
        &[Pos(2), Neg(3)],
        &[Pos(3), Neg(0), Neg(1), Neg(2)],
        &[Pos(2)],
    ];
    assert_eq!(
        gates_of(&[0.2, 0.3, 0.4, 0.5], clauses),
        [gate(3, true, &[Pos(0), Pos(1)], &[0, 1, 3])]
    );
}

#[test]
fn of_definitions_through_each_other_one_is_taken() {
    // 2 is the OR of 3 and 0, 3 the AND of 2 and 1, and clause 0 is in
    // both definitions. The search takes 2's and refuses 3's, which
    // reads 2.
    let clauses: &[&[GLit]] = &[
        &[Neg(2), Pos(3)],
        &[Neg(2), Pos(0)],
        &[Pos(2), Neg(3), Neg(0)],
        &[Pos(3), Neg(1)],
        &[Neg(3), Pos(2), Pos(1)],
    ];
    assert_eq!(
        gates_of(&[0.3, 0.6, 0.5, 0.5], clauses),
        [gate(2, true, &[Pos(3), Pos(0)], &[0, 1, 2])]
    );
    // Nested without a cycle, both are taken: 3 is the AND of 2 and 1,
    // and 2 the OR of 0 and 1.
    let nested: &[&[GLit]] = &[
        &[Pos(3), Neg(2)],
        &[Pos(3), Neg(1)],
        &[Neg(3), Pos(2), Pos(1)],
        &[Pos(0), Neg(2)],
        &[Pos(1), Neg(2)],
        &[Pos(2), Neg(0), Neg(1)],
    ];
    assert_eq!(
        gates_of(&[0.3, 0.6, 0.5, 0.5], nested),
        [
            gate(3, false, &[Pos(2), Pos(1)], &[0, 1, 2]),
            gate(2, true, &[Pos(0), Pos(1)], &[3, 4, 5])
        ]
    );
}

#[test]
fn a_gate_is_taken_where_nothing_else_reads_it() {
    // 2 is the OR of 0 and 1, and nothing else reads it.
    let or: &[&[GLit]] = &[
        &[Pos(0), Neg(2)],
        &[Pos(1), Neg(2)],
        &[Pos(2), Neg(0), Neg(1)],
    ];
    assert_eq!(unread_of(&[0.2, 0.3, 0.5, 0.4], or, &[]), [2]);
    // A clause that reads 2, `2 -> 3`, or a query of 2 leaves it a fact.
    let read: &[&[GLit]] = &[or[0], or[1], or[2], &[Pos(2), Neg(3)]];
    assert_eq!(unread_of(&[0.2, 0.3, 0.5, 0.4], read, &[]), []);
    assert_eq!(unread_of(&[0.2, 0.3, 0.5, 0.4], or, &[2]), []);
    // 3 is the AND of 2 and 1, and 2 the OR of 0 and 1: 2 is read only
    // by 3's definition, and both are taken where nothing reads 3; a
    // clause that reads 3 keeps its definition, which reads 2.
    let nested: &[&[GLit]] = &[
        &[Pos(3), Neg(2)],
        &[Pos(3), Neg(1)],
        &[Neg(3), Pos(2), Pos(1)],
        &[Pos(0), Neg(2)],
        &[Pos(1), Neg(2)],
        &[Pos(2), Neg(0), Neg(1)],
    ];
    assert_eq!(unread_of(&[0.3, 0.6, 0.5, 0.5, 0.4], nested, &[]), [3, 2]);
    let read: Vec<&[GLit]> = nested
        .iter()
        .copied()
        .chain([&[Pos(3), Neg(4)][..]])
        .collect();
    assert_eq!(unread_of(&[0.3, 0.6, 0.5, 0.5, 0.4], &read, &[]), []);
    // Of the two definitions through each other, 2's is taken and 3's
    // refused, and 3's clauses, which stay, read 2.
    let cyclic: &[&[GLit]] = &[
        &[Neg(2), Pos(3)],
        &[Neg(2), Pos(0)],
        &[Pos(2), Neg(3), Neg(0)],
        &[Pos(3), Neg(1)],
        &[Neg(3), Pos(2), Pos(1)],
    ];
    assert_eq!(unread_of(&[0.3, 0.6, 0.5, 0.5], cyclic, &[]), []);
}

#[test]
fn a_true_atom_makes_the_literals_its_live_rules_share_hold() {
    // `4 :- 0, 1. 4 :- 0, \+2. 4 :- 3.` with 4 true and 3 false: of
    // the two rules left, one holds, and both read 0.
    let rules: [(AtomId, &[GLit]); 3] = [
        (4, &[Pos(0), Pos(1)]),
        (4, &[Pos(0), Neg(2)]),
        (4, &[Pos(3)]),
    ];
    let gp = test_program(&[0.3, 0.4, 0.5, 0.2], 1, &rules, &[(4, true), (3, false)]);
    let (p, _, _) = propagated(&gp);
    assert_eq!(p.value(0), Some(true));
    assert_eq!((p.value(1), p.value(2)), (None, None));
    // With 1 false as well, the one rule left holds: 2 is false.
    let gp = test_program(
        &[0.3, 0.4, 0.5, 0.2],
        1,
        &rules,
        &[(4, true), (3, false), (1, false)],
    );
    let (p, _, _) = propagated(&gp);
    assert_eq!((p.value(0), p.value(2)), (Some(true), Some(false)));
    // With 3 open, nothing is shared by all three.
    let gp = test_program(&[0.3, 0.4, 0.5, 0.2], 1, &rules, &[(4, true)]);
    let (p, _, _) = propagated(&gp);
    assert_eq!(
        (p.value(0), p.value(1), p.value(2), p.value(3)),
        (None, None, None, None)
    );
}
