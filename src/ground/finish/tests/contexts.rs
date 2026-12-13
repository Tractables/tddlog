
use crate::GroundOptions;

fn ground(source: &str, contexts: bool) -> crate::GroundProgram {
    let program = crate::syntax::parse_program(source).expect("parses");
    crate::ground::ground(
        &program,
        &GroundOptions {
            contexts,
            ..GroundOptions::default()
        },
    )
    .expect("grounds")
}

/// A choice of four values read once per value of a key: one fact per
/// value of the key, of the probability of the value it read.
#[test]
fn a_choice_under_a_key_is_a_fact_per_value() {
    let source = "0.25::k(0); 0.25::k(1); 0.25::k(2); 0.25::k(3).
            0.1::d(0); 0.2::d(1); 0.3::d(2); 0.4::d(3).
            e :- k(0), d(2). e :- k(1), d(1). e :- k(2), d(0). e :- k(3), d(3).
            evidence(e). query(k(0)). query(k(3)).";
    let gp = ground(source, true);
    assert_eq!(gp.stats.contexts, 4, "{gp}");
    assert!(gp.atoms().iter().all(|a| a.name.as_ref() != "d"), "{gp}");
    assert_eq!(ground(source, false).stats.contexts, 0);
}

/// The rows of a network's table read its parent under the rows' own
/// switches, which do not clash: the parent stays.
#[test]
fn a_parent_read_by_rows_stays() {
    let source = "0.3::a(0); 0.7::a(1).
            0.2::c(0); 0.3::c(1); 0.5::c(2) :- a(0).
            0.6::c(0); 0.3::c(1); 0.1::c(2) :- a(1).
            evidence(c(1)). query(a(0)).";
    assert_eq!(ground(source, true).stats.contexts, 0);
}

/// Two heads reading one choice under one context would read it twice:
/// the choice stays.
#[test]
fn a_choice_two_rules_read_under_one_context_stays() {
    let source = "0.5::k(0); 0.5::k(1).
            0.1::d(0); 0.2::d(1); 0.3::d(2); 0.4::d(3).
            e(0) :- k(0), d(1). e(1) :- k(0), d(2). e(0) :- k(1), d(3).
            query(e(0)). query(e(1)).";
    assert_eq!(ground(source, true).stats.contexts, 0);
}
