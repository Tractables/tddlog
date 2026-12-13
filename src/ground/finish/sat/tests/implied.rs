
use super::*;
use crate::ground::finish::sat::testing::{draws, models, random_clauses};

/// Random CNFs with clauses that the others imply (resolvents and
/// clauses that others subsume, and long clauses at random): the
/// clauses that stay have the models of the CNF, by enumeration, and
/// the clauses that leave are among those tried.
#[test]
fn the_clauses_that_stay_have_the_same_models() {
    let mut next = draws(5);
    let mut left = 0;
    for case in 0..300 {
        let n = 5 + case % 8;
        let mut clauses = random_clauses(&mut next, n, n + case % 5, 4);
        // A clause some other subsumes, and a resolvent of two.
        for _ in 0..1 + case % 3 {
            let a = clauses[next(clauses.len() as u64) as usize].clone();
            let mut wider = a.clone();
            for _ in 0..2 {
                let v = next(n as u64) as u32;
                if !wider.iter().any(|&l| l >> 1 == v) {
                    wider.push(2 * v + next(2) as u32);
                }
            }
            wider.sort_unstable();
            clauses.push(wider);
            let (p, q) = (
                next(clauses.len() as u64) as usize,
                next(clauses.len() as u64) as usize,
            );
            if let Some(&l) = clauses[p].iter().find(|&&l| clauses[q].contains(&(l ^ 1))) {
                let mut r: Vec<Lit> = clauses[p]
                    .iter()
                    .chain(&clauses[q])
                    .copied()
                    .filter(|&x| x >> 1 != l >> 1)
                    .collect();
                r.sort_unstable();
                r.dedup();
                if !r.windows(2).any(|w| w[0] ^ 1 == w[1]) {
                    clauses.push(r);
                }
            }
        }
        let (keep, stats) = implied_clauses(n, &clauses);
        let after: Vec<Vec<Lit>> = clauses
            .iter()
            .zip(&keep)
            .filter(|&(_, &k)| k)
            .map(|(c, _)| c.clone())
            .collect();
        assert_eq!(
            models(n, &after),
            models(n, &clauses),
            "case {case}: {clauses:?} to {after:?}"
        );
        assert!(
            clauses
                .iter()
                .zip(&keep)
                .all(|(c, &k)| k || c.len() >= SHORTEST),
            "case {case}: only the clauses tried leave"
        );
        assert_eq!(stats.implied as usize, keep.iter().filter(|&&k| !k).count());
        left += usize::from(stats.implied > 0);
    }
    assert!(left > 100, "implied clauses met: {left} of 300");
}

#[test]
fn a_long_clause_the_others_imply_leaves() {
    // 0 ∨ 1 and 2 ∨ 3 imply 0 ∨ 1 ∨ 2 ∨ 3 ∨ 4; the long clause 0 ∨ 2 ∨ 4
    // ∨ 6 is implied by nothing and stays, as do the short ones.
    let clauses: Vec<Vec<Lit>> = vec![
        vec![0, 2],
        vec![4, 6],
        vec![0, 2, 4, 6, 8],
        vec![0, 4, 8, 12],
    ];
    let (keep, stats) = implied_clauses(7, &clauses);
    assert_eq!(keep, vec![true, true, false, true]);
    assert_eq!(
        (stats.tried, stats.searched, stats.implied, stats.untried),
        (2, 1, 1, 0)
    );
    // 0 ∨ 1 ∨ 2 ∨ 3 subsumes 0 ∨ 1 ∨ 2 ∨ 3 ∨ 4, which is tried first and
    // leaves; the other, whose pairs only the longer one joined, is
    // then tried against what stays, and stays.
    let clauses: Vec<Vec<Lit>> = vec![vec![0, 2, 4, 6], vec![0, 2, 4, 6, 8], vec![1, 3]];
    let (keep, stats) = implied_clauses(5, &clauses);
    assert_eq!(keep, vec![true, false, true]);
    assert_eq!((stats.tried, stats.implied, stats.joined), (2, 1, 0));
    // A clause twice: the first tried leaves, and the other, asked
    // against what stays, stays.
    let clauses: Vec<Vec<Lit>> = vec![vec![0, 2, 4, 6], vec![0, 2, 4, 6], vec![1, 3]];
    let (keep, _) = implied_clauses(4, &clauses);
    assert_eq!(keep, vec![false, true, true]);
    // 0 ∨ 1 ∨ 2 subsumes 0 ∨ 1 ∨ 2 ∨ 3, but the clauses of three
    // literals and fewer, which stay, join every pair of its variables:
    // it stays untried.
    let clauses: Vec<Vec<Lit>> = vec![vec![0, 2, 4], vec![0, 2, 6], vec![4, 6], vec![0, 2, 4, 6]];
    let (keep, stats) = implied_clauses(4, &clauses);
    assert_eq!(keep, vec![true; 4]);
    assert_eq!((stats.tried, stats.joined), (0, 1));
}

#[test]
fn the_windows_cover_every_clause_tried() {
    // More clauses tried than a window holds: each long clause is
    // subsumed by a short one, and each leaves.
    let n = 2 * WINDOW + 40;
    let mut clauses: Vec<Vec<Lit>> = Vec::new();
    for v in 0..n - 4 {
        clauses.push(vec![2 * v as Lit, 2 * (v + 1) as Lit]);
        clauses.push(vec![
            2 * v as Lit,
            2 * (v + 1) as Lit,
            2 * (v + 2) as Lit + 1,
            2 * (v + 3) as Lit,
        ]);
    }
    let (keep, stats) = implied_clauses(n, &clauses);
    assert_eq!(stats.implied as usize, n - 4);
    assert!(keep.iter().zip(&clauses).all(|(&k, c)| k == (c.len() == 2)));
}

/// A CNF whose propagation meets a conflict only once a clause of the
/// first window goes in unguarded: the second window finds no model and
/// every clause stays, and the stats still count the first window's
/// tries, none of them implied, as every clause stays.
#[test]
fn a_cnf_without_models_keeps_its_clauses_and_counts_its_tries() {
    // 0 ∨ 1 ∨ 2 ∨ 3 ∨ 4 against ¬0, …, ¬4, then a window's worth of
    // clauses of five fresh variables and one of four.
    let mut clauses: Vec<Vec<Lit>> = vec![(0..5).map(|v| 2 * v).collect()];
    clauses.extend((0..5).map(|v| vec![2 * v + 1]));
    let mut n = 5;
    for len in std::iter::repeat_n(5, WINDOW - 1).chain([4]) {
        clauses.push((n..n + len).map(|v| 2 * v as Lit).collect());
        n += len;
    }
    let (keep, stats) = implied_clauses(n, &clauses);
    assert_eq!(keep, vec![true; clauses.len()]);
    assert_eq!((stats.tried, stats.implied), (WINDOW as u64, 0));
}
