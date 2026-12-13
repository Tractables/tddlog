
use super::*;

/// DIMACS-style clauses, 1-based and signed, as `search` takes them.
fn flat(clauses: &[&[i32]]) -> (Vec<Lit>, Vec<usize>) {
    let mut lits = Vec::new();
    let mut ends = Vec::new();
    for c in clauses {
        lits.extend(
            c.iter()
                .map(|&x| 2 * (x.unsigned_abs() - 1) + u32::from(x < 0)),
        );
        ends.push(lits.len());
    }
    (lits, ends)
}

/// The backbone by enumeration, as solver literals, ascending.
fn enumerated(n: usize, clauses: &[&[i32]]) -> Option<Vec<Lit>> {
    let models: Vec<u64> = (0..1u64 << n)
        .filter(|&w| {
            clauses.iter().all(|c| {
                c.iter()
                    .any(|&x| (w >> (x.unsigned_abs() - 1) & 1 == 1) == (x > 0))
            })
        })
        .collect();
    if models.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for v in 0..n {
        if models.iter().all(|&w| w >> v & 1 == 1) {
            out.push(2 * v as Lit);
        } else if models.iter().all(|&w| w >> v & 1 == 0) {
            out.push(2 * v as Lit + 1);
        }
    }
    Some(out)
}

#[test]
fn a_chain_of_implications_and_a_clause_fix_its_variables() {
    // 1 or 2, 1 implies 3, 2 implies 3, 3 implies 4: 3 and 4 hold in
    // every model, which unit propagation does not find.
    let clauses: &[&[i32]] = &[&[1, 2], &[-1, 3], &[-2, 3], &[-3, 4], &[1, 5, 6]];
    let (lits, ends) = flat(clauses);
    let found = search(6, &lits, &ends).expect("a model");
    assert_eq!(found.units, [4, 6]);
    assert_eq!(found.search.open, 0);
    assert_eq!(Some(found.units), enumerated(6, clauses));
}

#[test]
fn a_variable_equal_to_the_negation_of_another_is_proved_so_from_few_models() {
    // 2 is the negation of 1 and 4 equals 3, each through clauses of
    // three literals; the search takes fewer than 64 models.
    let clauses: &[&[i32]] = &[
        &[1, 2, 5],
        &[1, 2, -5],
        &[-1, -2, 5],
        &[-1, -2, -5],
        &[3, -4, 6],
        &[3, -4, -6],
        &[-3, 4, 6],
        &[-3, 4, -6],
        &[1, 3, 7],
    ];
    let (lits, ends) = flat(clauses);
    let found = search(7, &lits, &ends).expect("a model");
    assert_eq!(found.search.equivalences, 2);
    for (a, b) in [(0, 2), (1, 3), (4, 7), (5, 6)] {
        assert!(
            found.binaries.contains(&(a, b)) || found.binaries.contains(&(b, a)),
            "the clause {a} {b}"
        );
    }
}

#[test]
fn the_backbone_agrees_with_enumeration() {
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for round in 0..400 {
        let n = 10;
        let m = 20 + (next() % 30) as usize;
        let clauses: Vec<Vec<i32>> = (0..m)
            .map(|_| {
                let k = 2 + (next() % 2) as usize;
                (0..k)
                    .map(|_| {
                        let v = (next() % n as u64) as i32 + 1;
                        if next() & 1 == 1 { v } else { -v }
                    })
                    .collect()
            })
            .collect();
        let refs: Vec<&[i32]> = clauses.iter().map(Vec::as_slice).collect();
        let (lits, ends) = flat(&refs);
        let found = search(n, &lits, &ends);
        assert_eq!(
            found.as_ref().map(|f| f.units.clone()),
            enumerated(n, &refs),
            "round {round}: {clauses:?}"
        );
        if let Some(found) = found {
            // Every clause of two the solver holds holds in every model.
            let models: Vec<u64> = (0..1u64 << n)
                .filter(|&w| {
                    refs.iter().all(|c| {
                        c.iter()
                            .any(|&x| (w >> (x.unsigned_abs() - 1) & 1 == 1) == (x > 0))
                    })
                })
                .collect();
            let holds = |w: u64, l: Lit| (w >> (l >> 1) & 1 == 1) == (l & 1 == 0);
            for &(a, b) in &found.binaries {
                assert!(
                    models.iter().all(|&w| holds(w, a) || holds(w, b)),
                    "round {round}: ({a}, {b}) is implied"
                );
            }
        }
    }
}
