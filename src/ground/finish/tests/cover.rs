
use super::*;
use GLit::{Neg, Pos};

/// Atoms 0 to 2 are facts; 3 to 5 are one exhaustive set.
fn group_of(l: GLit) -> Option<(usize, usize)> {
    match l.atom() {
        a @ 0..=2 => Some((a as usize, 2)),
        _ if l.is_positive() => Some((10, 3)),
        _ => None,
    }
}

fn valid_of(bodies: &[&[GLit]]) -> bool {
    let mut merge = Merge::default();
    for body in bodies {
        merge.push_body(body.iter().copied());
    }
    merge.valid(group_of)
}

#[test]
fn bodies_are_valid_when_merging_reaches_the_empty_body() {
    assert!(valid_of(&[&[Pos(0)], &[Neg(0)]]));
    assert!(valid_of(&[&[Pos(0), Pos(1)], &[Pos(0), Neg(1)], &[Neg(0)]]));
    assert!(!valid_of(&[&[Pos(0), Pos(1)], &[Neg(0)]]));
    assert!(valid_of(&[
        &[Pos(3)],
        &[Pos(4), Pos(1)],
        &[Pos(4), Neg(1)],
        &[Pos(5)]
    ]));
    assert!(!valid_of(&[&[Pos(3)], &[Pos(4)]]));
    // Atom 1 is read most, so the first body's order splits on it
    // first, which fails; splitting on atom 0 derives the empty body.
    assert!(valid_of(&[
        &[Pos(0), Pos(1)],
        &[Pos(0), Neg(1)],
        &[Neg(0)],
        &[Neg(1), Pos(3)],
        &[Neg(1), Pos(4)]
    ]));
}

/// The search decides as merging every two terms that merge until no
/// more do, from the bodies up: on random bodies over three facts, a
/// set of three atoms and the atoms' negations, which are in no group.
#[test]
fn the_search_decides_as_merging_from_the_bodies_up() {
    use std::collections::BTreeSet;
    let groups: [&[GLit]; 4] = [
        &[Pos(0), Neg(0)],
        &[Pos(1), Neg(1)],
        &[Pos(2), Neg(2)],
        &[Pos(3), Pos(4), Pos(5)],
    ];
    let group = |l: GLit| groups.iter().position(|g| g.contains(&l));
    let merged = |bodies: &[Vec<GLit>]| -> bool {
        let mut terms: BTreeSet<Vec<GLit>> = bodies.iter().cloned().collect();
        loop {
            let mut more = Vec::new();
            for t in &terms {
                for (k, &l) in t.iter().enumerate() {
                    let Some(g) = group(l) else { continue };
                    let rest: Vec<GLit> = t
                        .iter()
                        .enumerate()
                        .filter(|&(j, _)| j != k)
                        .map(|(_, &m)| m)
                        .collect();
                    let with = |m: GLit| {
                        let mut term = rest.clone();
                        term.push(m);
                        term.sort_unstable();
                        terms.contains(&term)
                    };
                    if rest.iter().all(|m| !groups[g].contains(m))
                        && groups[g].iter().all(|&m| with(m))
                        && !terms.contains(&rest)
                    {
                        more.push(rest);
                    }
                }
            }
            if more.is_empty() {
                return terms.contains(&Vec::new());
            }
            terms.extend(more);
        }
    };
    let literals = [
        Pos(0),
        Neg(0),
        Pos(1),
        Neg(1),
        Pos(2),
        Neg(2),
        Pos(3),
        Pos(4),
        Pos(5),
        Neg(3),
        Neg(4),
    ];
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut next = |m: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % m
    };
    let (mut valid, mut cases) = (0, 0);
    while cases < 20_000 {
        let bodies: Vec<Vec<GLit>> = (0..2 + next(12))
            .map(|_| {
                let mut body: Vec<GLit> = (0..1 + next(4))
                    .map(|_| literals[next(literals.len() as u64) as usize])
                    .collect();
                body.sort_unstable();
                body.dedup();
                body
            })
            .collect();
        let refs: Vec<&[GLit]> = bodies.iter().map(Vec::as_slice).collect();
        let measure: f64 = bodies
            .iter()
            .map(|b| b.iter().map(|&l| weight(&group_of, l)).product::<f64>())
            .sum();
        if measure < 1.0 {
            continue;
        }
        let expected = merged(&bodies);
        assert_eq!(valid_of(&refs), expected, "{bodies:?}");
        valid += usize::from(expected);
        cases += 1;
    }
    assert!(
        valid > 1_000 && valid < 19_000,
        "{valid} of the cases valid"
    );
}

/// A chain of 1100 switches: a body for each, true after those before
/// it false, and one with all of them false. The deepest bodies weigh
/// less than any normal number, and the search splits the terms they
/// hold whatever their holders weigh.
#[test]
fn a_chain_too_long_to_weigh_is_valid() {
    let n = 1100;
    let mut merge = Merge::default();
    for i in 0..=n {
        merge.push_body((0..i).map(Neg).chain((i < n).then_some(Pos(i))));
    }
    assert!(merge.valid(|l| Some((l.atom() as usize, 2))));
}

#[test]
fn a_repeated_literal_counts_once_in_the_measure() {
    // Counted twice, the first body would weigh 1/4 and the bodies 3/4.
    assert!(valid_of(&[&[Pos(0), Pos(0)], &[Neg(0)]]));
}
