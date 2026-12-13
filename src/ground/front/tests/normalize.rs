
use super::*;
use crate::syntax::parse_program;

fn fixed(w: &Weights) -> Prob {
    match w {
        Weights::Fixed(q) => *q,
        other => panic!("{other:?}"),
    }
}

/// A clause of flexible probabilities: its switches take the heads'
/// probabilities after its variables, the variable `P` itself, a
/// number as it is and an expression through `is`.
#[test]
fn flexible_probabilities_are_the_switches_last_arguments() {
    let p = parse_program("P::a(X); 0.2::b(X); 1/W::c(X) :- w(X, P, W).\n").unwrap();
    let n = normalize(&p, Default::default()).unwrap();
    let text: Vec<String> = n.rules.iter().map(|r| r.to_string()).collect();
    assert_eq!(
        text[0],
        "a(X) :- w(X,P,W), $P2 is 1/W, '$swa_0_0'(X,P,W,P,0.2,$P2)."
    );
    let w = &n.switches[&(Name::from(format!("{SWITCH_PREFIX}c_0_2")), 6)];
    assert!(matches!(
        w,
        Weights::Flexible {
            index: 2,
            heads: 3,
            ..
        }
    ));
}

#[test]
fn ad_becomes_switches() {
    let p = parse_program("0.2::a(X); 0.3::b(X,Y) :- c(X,Y).\nd.\n").unwrap();
    let n = normalize(&p, Default::default()).unwrap();
    assert_eq!(n.rules.len(), 2);
    let (at, d) = &n.facts[0];
    assert_eq!((*at, &*d.name, d.probs.len()), (2, "d", 1));
    assert_eq!(n.switches.len(), 2);
    let q1 = fixed(&n.switches[&(Name::from(format!("{SWITCH_PREFIX}a_0_0")), 2)]);
    let q2 = fixed(&n.switches[&(Name::from(format!("{SWITCH_PREFIX}b_0_1")), 2)]);
    assert!((q1.p - 0.2).abs() < 1e-12 && (q1.not - 0.8).abs() < 1e-12);
    assert!((q2.p - 0.3 / 0.8).abs() < 1e-12 && (q2.not - 0.5 / 0.8).abs() < 1e-12);
    assert_eq!(n.rules[0].to_string(), "a(X) :- c(X,Y), '$swa_0_0'(X,Y).");
    assert_eq!(
        n.rules[1].to_string(),
        "b(X,Y) :- c(X,Y), '$swb_0_1'(X,Y), \\+'$swa_0_0'(X,Y)."
    );
}

#[test]
fn rounded_distribution_is_full() {
    let p = parse_program("0.3::a; 0.699999999::b.\n0.3::c; 0.6999::d.\n").unwrap();
    let n = normalize(&p, Default::default()).unwrap();
    let a = fixed(&n.switches[&(Name::from(format!("{SWITCH_PREFIX}a_0_0")), 0)]);
    let b = fixed(&n.switches[&(Name::from(format!("{SWITCH_PREFIX}b_0_1")), 0)]);
    let d = fixed(&n.switches[&(Name::from(format!("{SWITCH_PREFIX}d_1_1")), 0)]);
    assert!((a.p - 0.3 / 0.999999999).abs() < 1e-15);
    assert_eq!(b, Prob::TRUE);
    assert!((d.p - 0.6999 / 0.7).abs() < 1e-12);
}

/// A single head's probability is its number: within the tolerance of
/// a sum under one, it keeps its mass of no head, as a rule's head and
/// as a fact.
#[test]
fn a_single_head_keeps_its_number() {
    let p = parse_program("0.999999995::a :- c.\n0.999999995::b.\nc.\n").unwrap();
    let n = normalize(&p, Default::default()).unwrap();
    let a = fixed(&n.switches[&(Name::from(format!("{SWITCH_PREFIX}a_0_0")), 0)]);
    assert_eq!(a.p, 0.999999995);
    assert!((a.not - 5e-9).abs() < 1e-15);
    let (_, b) = n.facts.iter().find(|(_, f)| &*f.name == "b").unwrap();
    let b = b.probs[0].unwrap();
    assert_eq!(b.p, 0.999999995);
    assert!((b.not - 5e-9).abs() < 1e-15);
    assert!(whole(1.0, 1) && !whole(1.0 - 1e-10, 1));
    assert!(whole(1.0 - 1e-10, 2) && !whole(1.0 + 2e-8, 2));
}

#[test]
fn nonground_fact_is_switch_predicate() {
    let p = parse_program("0.5::b(X).\ns(X) :- p(X), b(X).\n").unwrap();
    let n = normalize(&p, Default::default()).unwrap();
    assert_eq!(n.rules.len(), 1);
    assert_eq!(n.switches[&("b".into(), 1)], Weights::Fixed(Prob::HALF));
}

#[test]
fn negative_heads() {
    let p = parse_program("0.5::a :- b.\n\\+a :- c.\n").unwrap();
    let n = normalize(&p, Default::default()).unwrap();
    let text: Vec<String> = n.rules.iter().map(|r| r.to_string()).collect();
    assert_eq!(text[0], "'a$pos' :- b, '$swa$pos_0_0'.");
    assert_eq!(text[1], "'a$neg' :- c.");
    assert_eq!(text[2], "a :- 'a$pos', \\+'a$neg'.");
}

/// A predicate given by ground facts alone is kept as its facts, their
/// weights those of their switches, at its place among the rules; one
/// with a rule, a negated head, a non-ground fact or a findall reading
/// it keeps its clauses.
#[test]
fn ground_facts_are_kept_as_facts() {
    let p = parse_program(
        "0.3::e(1,2). e(2,3). 0.999999999999::e(3,1).\n0.4::r(1). r(X) :- e(X,_).\n\
             0.5::n(1). \\+n(2).\n0.5::v(1). 0.5::v(X).\n0.2::c(a). 0.6::c(b).\n",
    )
    .unwrap();
    let counted = [(Name::from("c"), 1)].into_iter().collect();
    let n = normalize(&p, counted).unwrap();
    let kept: Vec<(usize, &str, usize, usize)> = n
        .facts
        .iter()
        .map(|(at, f)| (*at, &*f.name, f.arity, f.probs.len()))
        .collect();
    assert_eq!(kept, [(0, "e", 2, 3)]);
    let facts: Vec<(String, Option<Prob>)> = n.facts[0]
        .1
        .tuples()
        .map(|(args, prob)| (format!("{args:?}"), prob))
        .collect();
    assert_eq!(facts[0].1, Some(Prob::new(0.3)));
    assert_eq!(facts[1].1, None);
    assert_eq!(facts[2].1, Some(Prob::new(0.999999999999)));
    assert_eq!(facts[1].0, "[Int(2), Int(3)]");
}
