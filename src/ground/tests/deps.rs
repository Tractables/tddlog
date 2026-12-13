use super::*;

fn program(src: &str) -> GroundProgram {
    let p = crate::syntax::parse_program(src).unwrap();
    crate::ground::ground(&p, &crate::ground::GroundOptions::default()).unwrap()
}

pub(crate) fn is_dependency_order(gp: &GroundProgram, order: &[Vec<AtomId>]) -> bool {
    let by_head = gp.rules_by_head();
    let mut rank = vec![usize::MAX; gp.num_atoms()];
    for (i, unit) in order.iter().enumerate() {
        for &a in unit {
            rank[a as usize] = i;
        }
    }
    order.iter().enumerate().all(|(i, unit)| {
        unit.iter().all(|&h| {
            by_head[h as usize].iter().all(|&ri| {
                gp.rules()[ri]
                    .body
                    .iter()
                    .filter(|l| gp.kinds()[l.atom() as usize] == AtomKind::Derived)
                    .all(|l| rank[l.atom() as usize] <= i)
            })
        })
    })
}

#[test]
fn values_sharing_a_switch_merge_into_one_component() {
    // The values of the annotated disjunction a share its switch facts
    // and become one component; b(2) is irrelevant to the query and
    // grounds away, so b(1) and q stay alone.
    let gp = program(
        "0.2::a(1); 0.3::a(2); 0.5::a(3).
             0.1::b(1); 0.9::b(2) :- a(1). 0.4::b(1); 0.6::b(2) :- a(2). b(2) :- a(3).
             q :- b(1), \\+ a(3). query(q).",
    );
    let by_head = gp.rules_by_head();
    let sccs = derived_sccs(&gp, &by_head);
    assert_eq!(sccs.len(), 5);
    let (rank, units) = unit_ranks(&gp, &by_head, &sccs);
    let mut merged: Vec<Vec<AtomId>> = vec![Vec::new(); units];
    for (scc, &unit) in sccs.iter().zip(&rank) {
        merged[unit].extend_from_slice(scc);
    }
    assert!(is_dependency_order(&gp, &merged));
    let mut sizes: Vec<usize> = merged.iter().map(|u| u.len()).collect();
    sizes.sort_unstable();
    assert_eq!(sizes, vec![1, 1, 3]);
}

/// Two ripple-carry sums of three bits that share the operand `a`,
/// `s = a + b` and `t = a + c`: the fan-in order puts the three
/// operands' bits side by side, bit by bit from the top, the roots
/// deepest or shallowest first, where one walk on from `s` put `c`'s
/// bits after `a`'s and `b`'s.
#[test]
fn the_fan_in_order_interleaves_an_operand_two_sums_read() {
    let mut src = String::from(
        "0.5::a0. 0.5::a1. 0.5::a2. 0.5::b0. 0.5::b1. 0.5::b2.
             0.5::c0. 0.5::c1. 0.5::c2.\n",
    );
    for (s, k, y) in [("s", "k", "b"), ("t", "j", "c")] {
        src += &format!("{s}0 :- a0, \\+{y}0. {s}0 :- \\+a0, {y}0. {k}0 :- a0, {y}0.\n");
        for i in 1..3 {
            let p = i - 1;
            src += &format!(
                "{s}{i} :- a{i}, \\+{y}{i}, \\+{k}{p}. {s}{i} :- \\+a{i}, {y}{i}, \\+{k}{p}.
                     {s}{i} :- \\+a{i}, \\+{y}{i}, {k}{p}. {s}{i} :- a{i}, {y}{i}, {k}{p}.
                     {k}{i} :- a{i}, {y}{i}. {k}{i} :- a{i}, {k}{p}. {k}{i} :- {y}{i}, {k}{p}.\n"
            );
        }
    }
    src += "query(s2). query(t2).";
    let gp = program(&src);
    for deepest in [true, false] {
        let place = fan_in(&gp, deepest);
        let mut facts: Vec<_> = gp.facts().map(|(a, _)| a).collect();
        facts.sort_by_key(|&a| place[a as usize]);
        let names: Vec<String> = facts
            .iter()
            .map(|&a| gp.atoms()[a as usize].to_string())
            .collect();
        assert_eq!(names.len(), 9, "{names:?}");
        for (chunk, bit) in names.chunks(3).zip(["2", "1", "0"]) {
            assert!(
                chunk.iter().all(|n| n.ends_with(bit)),
                "deepest {deepest}: {names:?}"
            );
        }
    }
}

/// The second root's walk enters `w`, which the first placed late,
/// so `d` and then `z` go after it, and then `y`, which the first
/// placed early, and `b`: `x`, which reads `z` and `y`, would go after
/// `b`, before `z`. Every atom comes after the atoms it reads.
#[test]
fn the_fan_in_order_puts_each_atom_after_what_it_reads() {
    let gp = program(
        "0.5::a. 0.5::b. 0.5::c. 0.5::d. 0.5::e.
             y :- a. y :- b. w :- c, y. w :- e. r1 :- y, w. r1 :- \\+y, c.
             z :- d. z :- \\+e. x :- z, y. x :- \\+z, b.
             r2 :- w, x. r2 :- \\+w, e. query(r1). query(r2).",
    );
    for deepest in [true, false] {
        let place = fan_in(&gp, deepest);
        for r in gp.rules() {
            for l in &r.body {
                assert!(
                    place[l.atom() as usize] < place[r.head as usize],
                    "deepest {deepest}: {} before {}",
                    gp.atoms()[r.head as usize],
                    gp.atoms()[l.atom() as usize]
                );
            }
        }
    }
}

#[test]
fn a_merge_that_closes_a_cycle_is_refused() {
    // x and z share the fact f, but z depends on y which depends on
    // x: merging them would leave y no position, so nothing merges.
    let gp = program("0.5::f. 0.5::g. x :- f. y :- x, g. z :- y, f. query(z).");
    let by_head = gp.rules_by_head();
    let sccs = derived_sccs(&gp, &by_head);
    assert_eq!(unit_ranks(&gp, &by_head, &sccs).1, sccs.len());
}
