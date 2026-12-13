
use super::*;

/// DIMACS-style literals, 1-based and signed, as the solver's.
fn lits(c: &[i32]) -> Vec<Lit> {
    c.iter()
        .map(|&x| 2 * (x.unsigned_abs() - 1) + u32::from(x < 0))
        .collect()
}

/// Whether the clauses have a model, by enumeration.
fn satisfiable(n: usize, clauses: &[Vec<i32>], assumptions: &[i32]) -> bool {
    (0..1u64 << n).any(|w| {
        let holds = |x: i32| (w >> (x.unsigned_abs() - 1) & 1 == 1) == (x > 0);
        assumptions.iter().all(|&x| holds(x)) && clauses.iter().all(|c| c.iter().any(|&x| holds(x)))
    })
}

/// A pseudo-random generator for the tests (xorshift).
fn next(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

#[test]
fn the_luby_sequence() {
    let terms: Vec<f64> = (0..15).map(luby).collect();
    assert_eq!(
        terms,
        [
            1.0, 1.0, 2.0, 1.0, 1.0, 2.0, 4.0, 1.0, 1.0, 2.0, 1.0, 1.0, 2.0, 4.0, 8.0
        ]
    );
}

#[test]
fn the_pigeons_do_not_fit() {
    // Four pigeons in three holes: p(i, h) is variable 3 i + h + 1.
    let p = |i: i32, h: i32| 3 * i + h + 1;
    let mut s = Solver::new(12);
    for i in 0..4 {
        assert!(s.add_clause(&lits(&[p(i, 0), p(i, 1), p(i, 2)])));
    }
    for h in 0..3 {
        for i in 0..4 {
            for j in i + 1..4 {
                s.add_clause(&lits(&[-p(i, h), -p(j, h)]));
            }
        }
    }
    assert_eq!(s.solve(&[], u64::MAX), Outcome::Unsat);
}

#[test]
fn answers_agree_with_enumeration_under_assumptions() {
    // Random 3-CNFs over 12 variables around the threshold, each solved
    // under random assumptions; a model found is checked, an answer of
    // none against enumeration.
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    for round in 0..300 {
        let n = 12;
        let m = 40 + (next(&mut state) % 20) as usize;
        let clauses: Vec<Vec<i32>> = (0..m)
            .map(|_| {
                (0..3)
                    .map(|_| {
                        let v = (next(&mut state) % n as u64) as i32 + 1;
                        if next(&mut state) & 1 == 1 { v } else { -v }
                    })
                    .collect()
            })
            .collect();
        let mut s = Solver::new(n);
        let mut ok = true;
        for c in &clauses {
            ok &= s.add_clause(&lits(c));
        }
        for _ in 0..4 {
            let k = (next(&mut state) % 3) as usize;
            let assumptions: Vec<i32> = (0..k)
                .map(|_| {
                    let v = (next(&mut state) % n as u64) as i32 + 1;
                    if next(&mut state) & 1 == 1 { v } else { -v }
                })
                .collect();
            let want = satisfiable(n, &clauses, &assumptions);
            let got = s.solve(&lits(&assumptions), u64::MAX);
            assert_eq!(
                got == Outcome::Sat,
                want,
                "round {round}: {clauses:?} under {assumptions:?}"
            );
            assert!(ok || got == Outcome::Unsat, "round {round}");
            if got == Outcome::Sat {
                for c in &clauses {
                    assert!(
                        lits(c).iter().any(|&l| s.holds(l)),
                        "round {round}: the model satisfies {c:?}"
                    );
                }
                assert!(
                    lits(&assumptions).iter().all(|&l| s.holds(l)),
                    "round {round}: the model holds {assumptions:?}"
                );
            }
        }
    }
}

#[test]
fn propagation_refutes_as_unit_propagation_does() {
    // Random CNFs of two and three literals, asked under sets of
    // assumptions that grow, shrink or change at their end, the levels
    // kept: a refutation is unit propagation's, by a fixpoint over the
    // clauses, and only where the assumptions have no model.
    let mut state = 0x6a09_e667_f3bc_c909u64;
    let mut refuted = 0;
    for case in 0..120 {
        let n = 6 + case % 11;
        let m = n * 2 + case % 7;
        let clauses: Vec<Vec<i32>> = (0..m)
            .map(|_| {
                (0..2 + next(&mut state) % 2)
                    .map(|_| {
                        let v = (next(&mut state) % n as u64) as i32 + 1;
                        if next(&mut state) & 1 == 1 { v } else { -v }
                    })
                    .collect()
            })
            .collect();
        let mut s = Solver::new(n);
        s.keep_assumptions = true;
        let mut ok = true;
        for c in &clauses {
            ok &= s.add_clause(&lits(c));
        }
        let fixpoint = |assumptions: &[i32]| -> bool {
            let mut value = vec![0i8; n + 1];
            for &a in assumptions {
                let v = a.unsigned_abs() as usize;
                let want = if a > 0 { 1 } else { -1 };
                if value[v] == -want {
                    return true;
                }
                value[v] = want;
            }
            loop {
                let mut changed = false;
                for c in &clauses {
                    let holds =
                        |x: i32| value[x.unsigned_abs() as usize] == if x > 0 { 1 } else { -1 };
                    if c.iter().any(|&x| holds(x)) {
                        continue;
                    }
                    let mut open: Vec<i32> = c
                        .iter()
                        .copied()
                        .filter(|&x| value[x.unsigned_abs() as usize] == 0)
                        .collect();
                    open.sort_unstable();
                    open.dedup();
                    match open.len() {
                        0 => return true,
                        1 => {
                            value[open[0].unsigned_abs() as usize] =
                                if open[0] > 0 { 1 } else { -1 };
                            changed = true;
                        }
                        _ => {}
                    }
                }
                if !changed {
                    return false;
                }
            }
        };
        let mut assumptions: Vec<i32> = Vec::new();
        for _ in 0..30 {
            match next(&mut state) % 3 {
                0 if assumptions.len() < 6 => {
                    let v = (next(&mut state) % n as u64) as i32 + 1;
                    assumptions.push(if next(&mut state) & 1 == 1 { v } else { -v });
                }
                1 => {
                    assumptions.pop();
                }
                _ => {
                    if let Some(last) = assumptions.last_mut() {
                        *last = -*last;
                    }
                }
            }
            let got = s.propagation_refutes(&lits(&assumptions));
            assert_eq!(
                got,
                !ok || fixpoint(&assumptions),
                "case {case}: {clauses:?} under {assumptions:?}"
            );
            assert!(
                !got || !satisfiable(n, &clauses, &assumptions),
                "case {case}: refuted under {assumptions:?} with a model"
            );
            refuted += usize::from(got);
        }
    }
    assert!(refuted > 300, "refutations met: {refuted}");
}

#[test]
fn calls_that_keep_the_levels_of_their_assumptions_agree_with_enumeration() {
    // Random 3-CNFs near the threshold, so that the solver learns,
    // minimizes and cuts clauses, each asked under 30 sets of
    // assumptions that grow, shrink or change at their end: every
    // answer against enumeration, every model found a model.
    let mut state = 0x2545_f491_4f6c_dd1du64;
    for case in 0..120 {
        let n = 6 + case % 13;
        let m = n * 4 + case % 5 - 2;
        let clauses: Vec<Vec<i32>> = (0..m)
            .map(|_| {
                (0..3)
                    .map(|_| {
                        let v = (next(&mut state) % n as u64) as i32 + 1;
                        if next(&mut state) & 1 == 1 { v } else { -v }
                    })
                    .collect()
            })
            .collect();
        let mut s = Solver::new(n);
        s.keep_assumptions = true;
        for c in &clauses {
            s.add_clause(&lits(c));
        }
        s.max_learnts = 4.0;
        let mut assumptions: Vec<i32> = Vec::new();
        for _ in 0..30 {
            match next(&mut state) % 3 {
                0 if assumptions.len() < 6 => {
                    let v = (next(&mut state) % n as u64) as i32 + 1;
                    assumptions.push(if next(&mut state) & 1 == 1 { v } else { -v });
                }
                1 => {
                    assumptions.pop();
                }
                _ => {
                    if let Some(last) = assumptions.last_mut() {
                        *last = -*last;
                    }
                }
            }
            let want = satisfiable(n, &clauses, &assumptions);
            let got = s.solve(&lits(&assumptions), u64::MAX);
            assert_eq!(
                got == Outcome::Sat,
                want,
                "case {case}: {clauses:?} under {assumptions:?}"
            );
            if got == Outcome::Sat {
                for c in &clauses {
                    assert!(
                        lits(c).iter().any(|&l| s.holds(l)),
                        "case {case}: the model satisfies {c:?}"
                    );
                }
                assert!(
                    lits(&assumptions).iter().all(|&l| s.holds(l)),
                    "case {case}: the model holds {assumptions:?}"
                );
            }
        }
    }
}

#[test]
fn a_call_stops_at_its_conflict_limit() {
    // Five pigeons in four holes takes more than one conflict.
    let p = |i: i32, h: i32| 4 * i + h + 1;
    let mut s = Solver::new(20);
    for i in 0..5 {
        s.add_clause(&lits(&[p(i, 0), p(i, 1), p(i, 2), p(i, 3)]));
    }
    for h in 0..4 {
        for i in 0..5 {
            for j in i + 1..5 {
                s.add_clause(&lits(&[-p(i, h), -p(j, h)]));
            }
        }
    }
    assert_eq!(s.solve(&[], 1), Outcome::Unknown);
    assert_eq!(s.solve(&[], u64::MAX), Outcome::Unsat);
}

/// A call stops propagating once its steps pass the limit, and the
/// next call takes up the literals it left: the assumption `x1` of a
/// chain `x1 -> x2 -> ... -> xn -> -x1` is refuted only by propagating
/// all of it, a thousand steps and more, which a call with a limit of
/// fifty used to take in full before it stopped.
#[test]
fn a_call_stops_propagating_at_its_step_limit() {
    let n = 1000;
    let mut s = Solver::new(n as usize);
    for i in 1..n {
        s.add_clause(&lits(&[-i, i + 1]));
    }
    s.add_clause(&lits(&[-n, -1]));
    s.tick_limit = 50;
    assert_eq!(s.solve(&lits(&[1]), u64::MAX), Outcome::Unknown);
    assert!(s.ticks < 100, "{} steps", s.ticks);
    s.tick_limit = u64::MAX;
    assert_eq!(s.solve(&lits(&[1]), u64::MAX), Outcome::Unsat);
    assert_eq!(s.solve(&[], u64::MAX), Outcome::Sat);
    assert_eq!(s.fixed(lits(&[1])[0]), Some(false));
}
