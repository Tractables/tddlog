
use super::*;
use crate::ground::finish::sat::testing::{add_gates, draws, models, random_clauses};

/// Whether every variable outside `support` is a function of those in
/// it, by enumeration of the models.
fn is_support(n: usize, clauses: &[Vec<Lit>], support: &[bool]) -> bool {
    let models = models(n, clauses);
    let mask: u32 = (0..n).filter(|&i| support[i]).map(|i| 1 << i).sum();
    models
        .iter()
        .all(|&a| models.iter().all(|&b| a & mask != b & mask || a == b))
}

/// Random CNFs of clauses of two and three literals, some with gates
/// (a variable equal to the and, or or xor of two others), and random
/// candidates, whose support is checked by enumeration; a gate's output
/// that is a candidate leaves it where its inputs stay, and a variable
/// that is not a candidate stays.
#[test]
fn the_support_determines_every_other_variable() {
    let mut next = draws(11);
    let mut smaller = 0;
    for case in 0..300 {
        let n = 4 + case % 9;
        let mut clauses = random_clauses(&mut next, n, n / 2 + case % 3, 2);
        add_gates(&mut next, n, 1 + case % 4, &mut clauses);
        for c in &mut clauses {
            c.sort_unstable();
        }
        let candidate: Vec<bool> = (0..n).map(|_| case % 5 == 0 || next(4) > 0).collect();
        let (support, stats) = independent_support(n, &clauses, &candidate);
        assert!(
            is_support(n, &clauses, &support),
            "case {case}: {clauses:?} with support {support:?}"
        );
        assert!(
            (0..n).all(|i| support[i] || candidate[i]),
            "case {case}: only candidates leave"
        );
        assert_eq!(
            stats.defined as usize,
            support.iter().filter(|&&s| !s).count()
        );
        if !models(n, &clauses).is_empty() {
            assert_eq!(
                stats.tried as usize,
                candidate.iter().filter(|&&c| c).count(),
                "case {case}: every candidate tried"
            );
        }
        smaller += usize::from(stats.defined > 0);
    }
    assert!(
        smaller > 150,
        "the gates leave the support: {smaller} of 300"
    );
}

#[test]
fn a_gate_output_leaves_and_its_inputs_stay() {
    // 2 is the AND of 0 and 1, and 3 their XOR: both leave, the inputs
    // stay. With 0 not a candidate, it stays whatever defines it.
    let clauses: Vec<Vec<Lit>> = vec![
        vec![0, 5],
        vec![2, 5],
        vec![1, 3, 4],
        vec![0, 2, 7],
        vec![1, 3, 7],
        vec![1, 2, 6],
        vec![0, 3, 6],
    ];
    let (support, _) = independent_support(4, &clauses, &[true; 4]);
    assert_eq!(support.iter().filter(|&&s| s).count(), 2, "{support:?}");
    assert!(is_support(4, &clauses, &support));
    let (support, _) = independent_support(4, &clauses, &[false, true, true, true]);
    assert!(
        support[0] && is_support(4, &clauses, &support),
        "{support:?}"
    );
    assert_eq!(support.iter().filter(|&&s| s).count(), 2, "{support:?}");
}
