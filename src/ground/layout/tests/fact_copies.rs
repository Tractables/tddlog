
use super::*;

/// A program over atoms named `names`, the first `facts` of them facts
/// of probability `p`, with `rules` (head, body) and `observed` false.
fn program(
    names: &[&str],
    facts: usize,
    rules: &[(usize, &[GLit])],
    observed: &[usize],
) -> GroundProgram {
    let atoms: Vec<Atom> = names.iter().map(|&n| Atom::new(n, Vec::new())).collect();
    let kinds = (0..names.len())
        .map(|i| {
            if i < facts {
                AtomKind::Fact(crate::ground::Prob::new(0.3))
            } else {
                AtomKind::Derived
            }
        })
        .collect();
    let rules = rules
        .iter()
        .map(|&(h, b)| GroundRule::new(h as AtomId, b.to_vec()))
        .collect();
    let evidence = observed
        .iter()
        .map(|&a| (atoms[a].clone(), Some(a as AtomId), false))
        .collect();
    let mut gp = GroundProgram::new(atoms, kinds, rules);
    gp.evidence = evidence;
    gp
}

fn body(gp: &GroundProgram, h: AtomId) -> Vec<GLit> {
    gp.rules()
        .iter()
        .find(|r| r.head == h)
        .unwrap()
        .body
        .clone()
}

/// A copy replaces the target in its readers' rules alone, its ties
/// are observed false, and the weight doubles.
#[test]
fn a_copy_replaces_its_target_in_its_readers() {
    use GLit::{Neg, Pos};
    // a b c; c1 :- a, \+b. c2 :- \+a, c.
    let mut gp = program(
        &["a", "b", "c", "c1", "c2"],
        3,
        &[(3, &[Pos(0), Neg(1)]), (4, &[Neg(0), Pos(2)])],
        &[3, 4],
    );
    let made = add_fact_copies(
        &mut gp,
        &[FactCopy {
            replaces: 0,
            equals: 0,
            readers: vec![4],
        }],
    );
    assert_eq!(made, 1);
    assert!(gp.is_fact(5));
    assert_eq!(gp.atoms()[5].to_string(), "'$sc'(0)");
    assert_eq!(
        body(&gp, 3),
        vec![Pos(0), Neg(1)],
        "a reader not asked keeps the fact"
    );
    assert_eq!(body(&gp, 4), vec![Pos(2), Neg(5)]);
    assert_eq!(
        (body(&gp, 6), body(&gp, 7)),
        (vec![Pos(5), Neg(0)], vec![Pos(0), Neg(5)])
    );
    assert_eq!(gp.atoms()[6].to_string(), "'$ct'(0,0)");
    for tie in [6, 7] {
        assert!(gp.evidence.iter().any(|&(_, t, v)| t == Some(tie) && !v));
    }
    assert_eq!(gp.weight.to_f64(), 2.0);
}

/// A chain: the second copy is of the first, and a reader of a
/// conditioning copy of the fact reads the new copy with the sign that
/// keeps the literal's value.
#[test]
fn copies_chain_and_read_through_conditioning_copies() {
    use GLit::{Neg, Pos};
    // a b c; g :- \+a. c1 :- g, b. c2 :- \+g, c.
    let mut gp = program(
        &["a", "b", "c", "g", "c1", "c2"],
        3,
        &[
            (3, &[Neg(0)]),
            (4, &[Pos(3), Pos(1)]),
            (5, &[Neg(3), Pos(2)]),
        ],
        &[4, 5],
    );
    add_fact_copies(
        &mut gp,
        &[
            FactCopy {
                replaces: 0,
                equals: 0,
                readers: vec![4, 5],
            },
            FactCopy {
                replaces: 6,
                equals: 6,
                readers: vec![5],
            },
        ],
    );
    // c1 read g = \+a, so it reads \+$sc(0); c2 read \+g = a, so
    // $sc(0), and then $sc(1) in its place.
    assert_eq!(body(&gp, 4), vec![Pos(1), Neg(6)]);
    assert_eq!(body(&gp, 5), vec![Pos(2), Pos(7)]);
    assert_eq!(body(&gp, 3), vec![Neg(0)], "the conditioning copy stays");
    // The second copy's ties, after the first's two, are to the first.
    assert_eq!(
        (body(&gp, 10), body(&gp, 11)),
        (vec![Pos(7), Neg(6)], vec![Pos(6), Neg(7)])
    );
    assert_eq!(gp.weight.to_f64(), 4.0);
}
