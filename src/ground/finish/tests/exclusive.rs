
use crate::ground::structure::Structure;

fn sets_of(source: &str) -> Vec<Vec<String>> {
    let program = crate::syntax::parse_program(source).expect("parses");
    let gp = crate::ground::ground(&program, &crate::GroundOptions::default()).expect("grounds");
    let mut sets: Vec<Vec<String>> = Structure::of(&gp)
        .sets
        .iter()
        .map(|set| {
            let mut names: Vec<String> = set
                .iter()
                .map(|&a| gp.atoms()[a as usize].to_string())
                .collect();
            names.sort();
            names
        })
        .collect();
    sets.sort();
    sets
}

#[test]
fn the_values_of_a_predicate_stay_together() {
    // d(x) holds only where s(b) does, so it excludes r(a) and r(c).
    // As evidence it comes first, the one relevant value of d, as
    // dewpoints(highevrywher) in hailfinder_ev; r(a) and r(c) joining
    // it would part them from r(b). t is queried so that the evidence,
    // which settles the r's, is not dropped as detached.
    let sets = sets_of(
        "0.5::t.
             0.2::s(a); 0.3::s(b); 0.5::s(c) :- t.
             0.4::s(a); 0.6::s(b) :- \\+t.
             0.3::d(x); 0.7::d(y) :- s(b).
             r(a) :- s(a). r(b) :- s(b). r(c) :- s(c).
             evidence(d(x)). query(t). query(r(a)). query(r(b)). query(r(c)).",
    );
    let names = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert_eq!(
        sets,
        vec![
            names(&["r(a)", "r(b)", "r(c)"]),
            names(&["s(a)", "s(b)", "s(c)"])
        ]
    );
}

#[test]
fn a_predicate_observed_false_that_nothing_reads_joins_no_set() {
    // The clauses of `x(1) or x(2)` and `not x(1) or not x(2)`: the
    // two violated atoms exclude each other, and once both are
    // observed false neither is compared.
    let clauses = "0.5::x(1). 0.5::x(2).
             violated(1) :- \\+x(1), \\+x(2). violated(2) :- x(1), x(2).";
    let queried = sets_of(&format!(
        "{clauses} query(violated(1)). query(violated(2))."
    ));
    assert_eq!(
        queried,
        vec![vec!["violated(1)".to_string(), "violated(2)".to_string()]]
    );
    let observed = sets_of(&format!(
        "{clauses} evidence(violated(1), false). evidence(violated(2), false). query(x(1))."
    ));
    assert!(observed.is_empty(), "{observed:?}");
}

#[test]
fn atoms_alone_in_their_predicate_form_sets() {
    let sets = sets_of(
        "0.5::c. 0.4::d.
             heads :- c, d. tails :- \\+c, d.
             query(heads). query(tails).",
    );
    assert_eq!(sets, vec![vec!["heads".to_string(), "tails".to_string()]]);
}

#[test]
fn an_atom_with_a_negated_rule_joins_a_set_whose_rules_read_that_atom() {
    // v's rule is `\+y(0)` alone, and every rule of u reads y(0): they
    // exclude each other. a and b, the observations of the Dice
    // program's digits, each with a rule `\+y(d)`, do not.
    let sets = sets_of(
        "0.3::y(0); 0.7::y(1). 0.1::o1. 0.1::o2. 0.1::o3.
             u :- y(0), \\+o3. v :- \\+y(0).
             a :- y(0), \\+o1. a :- \\+y(0).
             b :- y(1), \\+o2. b :- \\+y(1).
             query(u). query(v). query(a). query(b).",
    );
    let names = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert!(sets.contains(&names(&["u", "v"])), "{sets:?}");
    assert!(
        !sets
            .iter()
            .any(|s| s.contains(&"a".to_string()) && s.contains(&"b".to_string())),
        "{sets:?}"
    );
}

#[test]
fn a_body_that_does_not_clash_with_a_set_keeps_its_atoms_out() {
    // p and q exclude each other. s fails against {p, q} on its rule
    // `y(1), o2`, and its rule `y(0)`, which r had before it, does not
    // clash with p's: that rules {p, q} out for t, whose rule `y(0)`
    // every set then rules out, and t is left alone. u has no body an
    // earlier atom had, fails against {p, q} and joins r.
    let sets = sets_of(
        "0.2::y(0); 0.3::y(1); 0.5::y(2). 0.5::o1. 0.5::o2.
             p :- y(0), o1.
             q :- y(1), \\+o1. q :- y(0), \\+o1.
             r :- y(2), o2. r :- y(0).
             s :- y(1), o2. s :- y(0).
             t :- y(0). t :- y(2), \\+o2.
             u :- y(1), \\+o2.
             query(p). query(q). query(r). query(s). query(t). query(u).",
    );
    let names = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert!(sets.contains(&names(&["p", "q"])), "{sets:?}");
    assert!(sets.contains(&names(&["r", "u"])), "{sets:?}");
    for x in ["s", "t"] {
        assert!(
            !sets.iter().any(|set| set.contains(&x.to_string())),
            "{x} in {sets:?}"
        );
    }
}

#[test]
fn rules_that_differ_in_facts_read_once_stand_for_each_other() {
    // f1 to f6 are read once each: a rule clashes with another atom's
    // where the rest of its body, a value of k, does. e1 and e2 read
    // the same values and are not exclusive, and e2 is not compared
    // with e1 once e1's set holds those rests, nor a with either; b
    // reads the other value than a and joins it. f7 is read by g and,
    // negated, by h, which keep it and exclude each other.
    let sets = sets_of(
        "0.3::k(0); 0.7::k(1). 0.5::f1. 0.5::f2. 0.5::f3. 0.5::f4. 0.5::f5. 0.5::f6. 0.5::f7.
             e1 :- k(0), f1. e1 :- k(1), f2.
             e2 :- k(0), f3. e2 :- k(1), f4.
             a :- k(0), f5. b :- k(1), f6.
             g :- k(0), f7. h :- k(0), \\+f7.
             query(e1). query(e2). query(a). query(b). query(g). query(h).",
    );
    let names = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert!(sets.contains(&names(&["a", "b"])), "{sets:?}");
    assert!(sets.contains(&names(&["g", "h"])), "{sets:?}");
    assert!(
        !sets
            .iter()
            .any(|set| set.contains(&"e1".to_string()) || set.contains(&"e2".to_string())),
        "{sets:?}"
    );
}

#[test]
fn an_atom_is_compared_with_the_sets_whose_first_rule_clashes_with_its_own() {
    // The steps' atoms read k, all of one key, and each step's own
    // switch: b2 and b3, whose key holds two sets and more, are
    // compared with the set listed under their switch, their step's,
    // and not with the sets before it. d's key holds one set, c's,
    // which is compared without a listing.
    let sets = sets_of(
        "0.5::k. 0.5::s1. 0.5::s2. 0.5::s3. 0.3::y(0); 0.7::y(1).
             a1 :- s1, k. b1 :- \\+s1, k.
             a2 :- s2, k. b2 :- \\+s2, k.
             a3 :- s3, k. b3 :- \\+s3, k.
             c :- y(0), k. d :- y(1), k.
             query(a1). query(b1). query(a2). query(b2). query(a3). query(b3). query(c). query(d).",
    );
    let names = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    for set in [["a1", "b1"], ["a2", "b2"], ["a3", "b3"], ["c", "d"]] {
        assert!(sets.contains(&names(&set)), "{set:?} in {sets:?}");
    }
}

#[test]
fn a_body_holds_the_sets_of_each_key_apart() {
    // A body that rules out sets under two keys in turn, as the centre's
    // bits of bb_wmi_star are read under each leaf's key: each set is
    // asked alone, and the body rules out every set of a key that its
    // sets there number.
    let mut bodies = super::Bodies::with_capacity(0);
    let b = bodies.id(&[crate::ground::GLit::Pos(0)]);
    for (key, set) in [(0, 0), (1, 1), (0, 2), (1, 3), (1, 4)] {
        bodies.rule_out(b, key, set);
    }
    let held: Vec<usize> = (0..6).filter(|&i| bodies.holds(b, i)).collect();
    assert_eq!(held, [0, 1, 2, 3, 4]);
    assert!(bodies.rules_out_some(b, 0) && bodies.rules_out_some(b, 1));
    assert!(!bodies.rules_out_some(b, 2));
    assert!(bodies.rules_out_all(b, 0, 2));
    assert!(bodies.rules_out_all(b, 1, 3));
    assert!(!bodies.rules_out_all(b, 1, 4));
    assert!(!bodies.rules_out_all(b, 2, 0));
}
