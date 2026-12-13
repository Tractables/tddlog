
use super::*;
use crate::ground::front::normalize::normalize;
use crate::syntax::parse_program;

/// The derivation a fact leaves free is dropped, and with it the
/// argument of the predicate whose clause only that fact read; a switch
/// keeps the argument that names its choices, and a clause that reads
/// the argument keeps it.
#[test]
fn an_argument_no_clause_reads_is_dropped() {
    let p = parse_program(
        "lc(s, a, _D, r(a)).\n\
             lc(s, b, _E, r(b)).\n\
             nt(G, B, D) :- lc(G, B, D, _).\n\
             0.5::first(s, D, a); 0.5::first(s, D, b) :- step(D).\n\
             step(0).\n\
             step(N) :- step(M), M < 2, N is M + 1, \\+ nt(s, a, N).\n\
             query(first(s, 1, a)).\n",
    )
    .unwrap();
    let norm = normalize(&p, Default::default()).unwrap();
    let dropped = drop_unread(&norm).unwrap();
    let text: Vec<String> = dropped.rules.iter().map(|r| r.to_string()).collect();
    assert!(text.contains(&"lc(s,a,r(a)).".to_string()), "{text:?}");
    assert!(
        text.iter().any(|r| r.starts_with("nt(G,B) :- lc(G,B,")),
        "{text:?}"
    );
    assert!(text.iter().any(|r| r.ends_with("\\+nt(s,a).")), "{text:?}");
    assert!(
        text.iter()
            .any(|r| r.starts_with("first(s,D,a) :- step(D)")),
        "{text:?}"
    );
    assert!(text.contains(&"step(0).".to_string()), "{text:?}");
    assert!(drop_unread(&dropped).is_none());
}
