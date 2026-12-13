
use crate::GroundOptions;

/// `source` ground with its views in place, as `decision` grounds it,
/// and conditioned where `guards`. The selector and the branch that
/// reads it are left as written: the tests' if-then-elses that read
/// their selector again are variables of two bits, which the grounder
/// otherwise writes over their values (`values`).
fn ground(source: &str, guards: bool) -> crate::GroundProgram {
    let program = crate::syntax::parse_program(source).expect("parses");
    let gp = crate::ground::ground(
        &program,
        &GroundOptions {
            views: false,
            values: false,
            ..GroundOptions::default()
        },
    )
    .expect("grounds");
    if guards {
        crate::ground::guarded(gp)
    } else {
        gp
    }
}

/// An if-then-else whose branches read the selector again: under the
/// selector each branch reads one fact, and the selector decides
/// between them.
#[test]
fn branches_lose_the_selector_they_read() {
    let source = "0.3::s. 0.6::a. 0.2::b.
            m :- s, a. m :- \\+s, b.
            t :- m, s. t :- \\+m, \\+s.
            query(t).";
    let gp = ground(source, true);
    assert!(gp.stats.decisions.is_some(), "{gp}");
    assert!(!gp.to_string().contains('m'), "{gp}");
    let plain = ground(source, false);
    assert_eq!(plain.stats.guarded, 0);
    assert!(plain.stats.decisions.is_none());
}

/// An else-chain: `v` is `x` where `a`, else `y` where `b`, else `z`
/// where `c`, else a sub-circuit of seven flips, so that most of the
/// cubes that hold `a` hold `¬b` and `¬c` too. Every cube that holds
/// `b` or `c` holds `¬a`, and they decide below it: the tree enters
/// `¬a` from the root, `¬b` from `¬a` and `¬c` from `¬b`. By the
/// majority alone `a` sat at `{¬b, ¬c}` and `b` at `{¬a, ¬c}`, which
/// no decision reached, and every fact was on the root's spine.
#[test]
fn a_decision_read_only_under_another_decides_below_it() {
    let gp = ground(
        "0.3::a. 0.6::x. 0.4::b. 0.7::y. 0.5::c. 0.2::z.
            0.5::w1. 0.4::w2. 0.3::w3. 0.6::w4. 0.7::w5. 0.2::w6. 0.8::w7.
            v :- a, x. v :- \\+a, u.
            u :- b, y. u :- \\+b, t.
            t :- c, z. t :- \\+c, s.
            b1 :- w1, w2. b1 :- \\+w1, w3.
            b2 :- w1, w2, w4. b2 :- w1, \\+w2, w5.
            b2 :- \\+w1, w3, w6. b2 :- \\+w1, \\+w3, w7.
            s :- b1, b2. s :- \\+b1, \\+b2, w1.
            query(v).",
        true,
    );
    let decisions = gp.stats.decisions.as_ref().expect("decisions");
    let contexts = &decisions.contexts;
    let name = |k: Option<u32>| {
        k.map(|k| {
            let c = &contexts[k as usize];
            (c.fact.to_string(), c.positive)
        })
    };
    let entered: Vec<_> = contexts
        .iter()
        .map(|c| ((c.fact.to_string(), c.positive), name(c.parent)))
        .collect();
    let not = |f: &str| (f.to_string(), false);
    for (context, parent) in [
        (not("a"), None),
        (not("b"), Some(not("a"))),
        (not("c"), Some(not("b"))),
    ] {
        assert!(
            entered.contains(&(context.clone(), parent.clone())),
            "{context:?} from {parent:?} in {entered:?}"
        );
    }
}

/// A program the pass does not apply to: no rule reads a fact that a
/// derived literal of its body reads too.
#[test]
fn a_program_without_guarded_reads_is_left_as_it_is() {
    let source = "0.3::a. 0.6::b. 0.2::c.
            x :- a, b. y :- x, c. y :- \\+x, \\+c.
            query(y).";
    let before = ground(source, false).to_string();
    let gp = ground(source, true);
    assert_eq!(gp.to_string(), before);
    assert!(gp.stats.decisions.is_none());
}

/// The test `auto` asks before it grounds a program again for
/// `decision`: where a rule reads a sub-circuit under the selector its
/// branches read, the pass makes conditioned atoms, at least a quarter
/// as many as the program has derived ones; where the only guarded
/// read conditions to fact literals, it makes none, and a chain above
/// it adds derived atoms that it does not condition.
#[test]
fn the_test_asks_for_a_quarter_of_the_derived_atoms() {
    let shared = ground(
        "0.5::s. 0.5::a. 0.5::b. 0.5::c.
            u :- s, a. u :- \\+s, b.
            v :- u, c. v :- \\+u, \\+c.
            t :- s, v. t :- \\+s, \\+v.
            w :- t, c.
            query(w).",
        false,
    );
    assert!(shared.num_derived() >= 4, "{shared}");
    assert!(super::applies(&shared), "{shared}");
    let chain = ground(
        "0.3::s. 0.6::a. 0.2::b. 0.5::c.
            m :- s, a. m :- \\+s, b.
            t :- m, s. t :- \\+m, \\+s.
            x1 :- t, c. x2 :- x1, c. x3 :- x2, c. x4 :- x3, c. x5 :- x4, c. x6 :- x5, c.
            query(x6).",
        false,
    );
    assert!(super::applicable(&chain).is_some(), "{chain}");
    assert!(!super::applies(&chain), "{chain}");
}

/// The walk from the query meets a comparator's operand bits pair by
/// pair, high bits first as the rules read them, where program order
/// has one operand's bits, then the other's. (The grounder reads the
/// lowest bits' facts as a choice of its own, which the test leaves
/// aside.)
#[test]
fn the_walk_meets_a_comparators_operands_bit_by_bit() {
    let gp = ground(
        "0.5::a0. 0.5::a1. 0.5::a2. 0.5::a3. 0.5::b0. 0.5::b1. 0.5::b2. 0.5::b3.
            lt0 :- \\+a0, b0.
            lt1 :- \\+a1, b1. lt1 :- a1, b1, lt0. lt1 :- \\+a1, \\+b1, lt0.
            lt2 :- \\+a2, b2. lt2 :- a2, b2, lt1. lt2 :- \\+a2, \\+b2, lt1.
            lt3 :- \\+a3, b3. lt3 :- a3, b3, lt2. lt3 :- \\+a3, \\+b3, lt2.
            query(lt3).",
        false,
    );
    let met = crate::ground::deps::fan_in(&gp, false);
    let mut facts: Vec<_> = gp.facts().map(|(a, _)| a).collect();
    facts.sort_by_key(|&a| met[a as usize]);
    let names: Vec<String> = facts
        .iter()
        .map(|&a| gp.atoms()[a as usize].to_string())
        .collect();
    let at = |name: &str| {
        names
            .iter()
            .position(|n| n == name)
            .unwrap_or_else(|| panic!("{name} in {names:?}"))
    };
    for i in 1..=3 {
        assert_eq!(
            at(&format!("a{i}")).abs_diff(at(&format!("b{i}"))),
            1,
            "{names:?}"
        );
    }
    assert!(at("a3") < at("a2") && at("a2") < at("a1"), "{names:?}");
}
