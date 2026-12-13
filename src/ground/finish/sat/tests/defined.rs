
use super::*;
use crate::ground::finish::sat::testing::{add_gates, draws, models, random_clauses};

/// Random CNFs with gates: the models of what is left are those of the
/// CNF with the variables eliminated forgotten, and the clauses kept
/// are clauses given.
#[test]
fn elimination_forgets_the_variables_it_eliminates() {
    let mut next = draws(5);
    let mut eliminated_any = 0;
    for case in 0..300 {
        let n = 4 + case % 9;
        let mut clauses = random_clauses(&mut next, n, n / 3 + case % 3, 2);
        add_gates(&mut next, n, 1 + case % 4, &mut clauses);
        for c in &mut clauses {
            c.sort_unstable();
        }
        clauses.sort();
        clauses.dedup();
        let candidate: Vec<bool> = (0..n).map(|_| next(3) > 0).collect();
        let before = models(n, &clauses);
        match eliminate(n, &clauses, &candidate) {
            None => assert!(
                before.is_empty(),
                "case {case}: an empty resolvent of {clauses:?}"
            ),
            Some(out) => {
                let eliminated = &out.eliminated;
                assert!((0..n).all(|y| !eliminated[y] || candidate[y]));
                let after: Vec<Vec<Lit>> = clauses
                    .iter()
                    .zip(&out.kept)
                    .filter(|&(_, &k)| k)
                    .map(|(c, _)| c.clone())
                    .chain(out.resolvents.iter().cloned())
                    .collect();
                assert!(
                    after
                        .iter()
                        .flatten()
                        .all(|&l| !eliminated[(l >> 1) as usize]),
                    "case {case}: an eliminated variable is read"
                );
                let mask: u32 = (0..n).filter(|&y| !eliminated[y]).map(|y| 1 << y).sum();
                let mut forgotten: Vec<u32> = before.iter().map(|&w| w & mask).collect();
                forgotten.sort_unstable();
                forgotten.dedup();
                let mut kept: Vec<u32> = models(n, &after)
                    .into_iter()
                    .filter(|&w| w & !mask == 0)
                    .collect();
                kept.sort_unstable();
                assert_eq!(
                    forgotten, kept,
                    "case {case}: {clauses:?} eliminated {eliminated:?} to {after:?}"
                );
                eliminated_any += usize::from(eliminated.iter().any(|&e| e));
            }
        }
    }
    assert!(
        eliminated_any > 150,
        "eliminations met: {eliminated_any} of 300"
    );
}

/// The treewidth of the primal graph of `clauses` over `n` variables,
/// by Bodlaender et al.'s dynamic program over the sets of variables
/// eliminated first.
fn treewidth(n: usize, clauses: &[Vec<Lit>]) -> u32 {
    let mut adjacent = vec![0u32; n];
    for c in clauses {
        for &l in c {
            for &m in c {
                if l >> 1 != m >> 1 {
                    adjacent[(l >> 1) as usize] |= 1 << (m >> 1);
                }
            }
        }
    }
    // The variables outside `s` and `v` that `v` reaches through `s`.
    let q = |s: u32, v: usize| {
        let (mut seen, mut stack, mut out) = (1u32 << v, vec![v], 0u32);
        while let Some(u) = stack.pop() {
            for w in 0..n {
                if adjacent[u] >> w & 1 == 1 && seen >> w & 1 == 0 {
                    seen |= 1 << w;
                    if s >> w & 1 == 1 {
                        stack.push(w);
                    } else {
                        out |= 1 << w;
                    }
                }
            }
        }
        out.count_ones()
    };
    let mut tw = vec![0u32; 1 << n];
    for s in 1u32..1 << n {
        tw[s as usize] = (0..n)
            .filter(|&v| s >> v & 1 == 1)
            .map(|v| tw[(s & !(1 << v)) as usize].max(q(s & !(1 << v), v)))
            .min()
            .unwrap();
    }
    tw[(1 << n) - 1]
}

/// Random CNFs with gates and random candidates: the primal graph
/// of what is left is no wider than the CNF's; a gate read by one
/// clause more goes, and one read by two that share no variable with
/// its inputs stays.
#[test]
fn the_eliminations_leave_a_graph_no_wider() {
    let mut next = draws(17);
    let mut eliminated_any = 0;
    for case in 0..200 {
        let n = 5 + case % 7;
        let mut clauses = random_clauses(&mut next, n, n / 2 + case % 4, 2);
        for _ in 0..1 + case % 3 {
            let (y, a, b) = (
                2 * next(n as u64) as u32,
                2 * next(n as u64) as u32,
                2 * next(n as u64) as u32,
            );
            if y != a && y != b && a != b {
                clauses.extend([vec![y ^ 1, a], vec![y ^ 1, b], vec![y, a ^ 1, b ^ 1]]);
            }
        }
        for c in &mut clauses {
            c.sort_unstable();
        }
        clauses.sort();
        clauses.dedup();
        let candidate: Vec<bool> = (0..n).map(|_| next(3) == 0).collect();
        let Some(out) = eliminate(n, &clauses, &candidate) else {
            continue;
        };
        let after: Vec<Vec<Lit>> = clauses
            .iter()
            .zip(&out.kept)
            .filter(|&(_, &k)| k)
            .map(|(c, _)| c.clone())
            .chain(out.resolvents.iter().cloned())
            .collect();
        assert!(
            treewidth(n, &after) <= treewidth(n, &clauses),
            "case {case}: {clauses:?} to {after:?}"
        );
        eliminated_any += usize::from(out.eliminated.iter().any(|&e| e));
    }
    assert!(
        eliminated_any > 100,
        "eliminations met: {eliminated_any} of 200"
    );
    // 4 is the AND of 0 and 1, read by `5 or not 4`, and by `6 or not 4`
    // besides.
    let gate = vec![vec![1, 3, 8], vec![0, 9], vec![2, 9]];
    let one = [gate.clone(), vec![vec![9, 10]]].concat();
    let candidate = [false, false, false, false, true, false, false];
    assert!(eliminate(7, &one, &candidate).unwrap().eliminated[4]);
    let two = [gate, vec![vec![9, 10], vec![9, 12]]].concat();
    assert!(!eliminate(7, &two, &candidate).unwrap().eliminated[4]);
}

/// Random weighted CNFs with gates, the support found and the facts of
/// one half outside it eliminated: the weighted count of what is left,
/// halved once per fact eliminated, is the count of the CNF, by
/// enumeration.
#[test]
fn the_support_and_the_elimination_keep_the_weighted_count() {
    let mut next = draws(23);
    let count = |n: usize, clauses: &[Vec<Lit>], p: &[f64], gone: &[bool]| -> f64 {
        models(n, clauses)
            .iter()
            .filter(|&&w| (0..n).all(|v| !gone[v] || w >> v & 1 == 0))
            .map(|&w| {
                (0..n)
                    .filter(|&v| !gone[v])
                    .map(|v| if w >> v & 1 == 1 { p[v] } else { 1.0 - p[v] })
                    .product::<f64>()
            })
            .sum()
    };
    let mut eliminated_any = 0;
    for case in 0..300 {
        let n = 4 + case % 9;
        let p: Vec<f64> = (0..n)
            .map(|_| [0.5, 0.5, 0.3, 0.8][next(4) as usize])
            .collect();
        let mut clauses = random_clauses(&mut next, n, n / 3 + case % 3, 2);
        add_gates(&mut next, n, 1 + case % 4, &mut clauses);
        for c in &mut clauses {
            c.sort_unstable();
        }
        let candidate: Vec<bool> = p.iter().map(|&q| q == 0.5).collect();
        let (support, _) = independent_support(n, &clauses, &candidate);
        let outside: Vec<bool> = (0..n).map(|v| candidate[v] && !support[v]).collect();
        let want = count(n, &clauses, &p, &[false; 16][..n]);
        match eliminate(n, &clauses, &outside) {
            None => assert_eq!(want, 0.0, "case {case}"),
            Some(out) => {
                let after: Vec<Vec<Lit>> = clauses
                    .iter()
                    .zip(&out.kept)
                    .filter(|&(_, &k)| k)
                    .map(|(c, _)| c.clone())
                    .chain(out.resolvents.iter().cloned())
                    .collect();
                let k = out.eliminated.iter().filter(|&&e| e).count();
                let got = count(n, &after, &p, &out.eliminated) / f64::from(1u32 << k);
                assert!(
                    (got - want).abs() < 1e-12,
                    "case {case}: {got} against {want}: {clauses:?} to {after:?}"
                );
                eliminated_any += usize::from(k > 0);
            }
        }
    }
    assert!(
        eliminated_any > 100,
        "eliminations met: {eliminated_any} of 300"
    );
}
