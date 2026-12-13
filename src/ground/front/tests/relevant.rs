
use super::*;
use crate::ground::front::lowering::lower;
use crate::ground::front::normalize::normalize;
use crate::syntax::parse_program;

/// The predicates the query reads through a negation, a findall and an
/// annotated disjunction's first head keep their rules and facts; a
/// predicate nothing asked reads, the facts only it reads and the
/// disjunction's second head are dropped.
#[test]
fn what_no_query_reads_is_dropped() {
    let p = parse_program(
        "0.3::a(1). 0.4::a(2).\n\
             0.5::b(1).\n\
             c(X) :- a(X), \\+ d(X).\n\
             d(X) :- b(X).\n\
             n(N) :- findall(X, a(X), L), length(L, N).\n\
             0.2::h(X); 0.3::k(X) :- a(X).\n\
             unread(X) :- b(X), e(X).\n\
             e(1).\n\
             q :- c(1), n(2), h(2).\n\
             query(q).\n",
    )
    .unwrap();
    let (lowered, counted) = lower(&p).unwrap();
    let mut norm = normalize(&lowered, counted).unwrap();
    let before = norm.rules.len();
    let dropped = keep_relevant(&mut norm);
    let mut named: FxHashSet<String> = norm
        .rules
        .iter()
        .map(|r| r.heads[0].atom.name.to_string())
        .collect();
    named.extend(norm.facts.iter().map(|(_, f)| f.name.to_string()));
    for kept in ["q", "c", "d", "n", "h", "a", "b"] {
        assert!(named.contains(kept), "{kept} not in {named:?}");
    }
    for gone in ["unread", "k", "e"] {
        assert!(!named.contains(gone), "{gone} in {named:?}");
    }
    assert_eq!(dropped, before - norm.rules.len());
    assert!(dropped >= 2);
    assert_eq!(keep_relevant(&mut norm), 0);
}
