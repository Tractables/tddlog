
use super::*;
use crate::ground::front::normalize::normalize;
use crate::syntax::parse_program;

#[test]
fn countdown_gets_demand_rules() {
    let p = parse_program("0.6::w(T) :- T > 0, P is T - 1, w(P).\nw(0).\nquery(w(3)).\n").unwrap();
    let n = normalize(&p, Default::default()).unwrap();
    let m = rewrite(&n).unwrap().program;
    let text: Vec<String> = m.rules.iter().map(|r| r.to_string()).collect();
    assert!(text.contains(&"'$m_w_b'(3).".to_string()), "{text:?}");
    assert!(
        text.contains(&"'$m_w_b'(P) :- '$m_w_b'(T), T>0, P is T-1.".to_string()),
        "{text:?}"
    );
    assert!(
        text.iter()
            .any(|t| t.starts_with("w(T) :- '$m_w_b'(T), T>0, P is T-1,")),
        "{text:?}"
    );
    assert!(m.control.contains(&("$m_w_b".into(), 1)));
}

/// A predicate asked with its argument free, whose rule reads its own
/// atoms before the bound head argument, is demanded free only: its
/// demand under a bound argument would call `a` for every pair of a
/// bound head and an atom of `r`. Its free demand reads none of the
/// literals before it, which bind nothing it is asked with.
#[test]
fn a_predicate_demanded_free_is_demanded_free_only() {
    let p = parse_program(
        "0.5::r(1).\na(2,1).\na(3,2).\nb(4,3).\n\
             r(Y) :- r(X), a(Y,X).\ns(Z) :- b(Z,X), r(X).\nquery(r(_)).\nquery(s(_)).\n",
    )
    .unwrap();
    let n = normalize(&p, Default::default()).unwrap();
    let m = rewrite(&n).unwrap().program;
    let text: Vec<String> = m.rules.iter().map(|r| r.to_string()).collect();
    assert!(
        !text
            .iter()
            .any(|t| t.contains("$m_r_b") || t.contains("$m_a_bb")),
        "{text:?}"
    );
    assert!(
        text.iter().any(|t| t == "'$m_r_f' :- '$m_s_f'."),
        "{text:?}"
    );
    assert!(
        text.iter()
            .any(|t| t.starts_with("r(Y) :- '$m_r_f', r(X), a(Y,X)")),
        "{text:?}"
    );
}

/// A predicate of ground facts is read as it is, not demanded: its facts
/// are in the rewritten program once, as they are, and only the rules
/// of the derived predicates are copied under their demands.
#[test]
fn facts_are_read_as_they_are() {
    let p = parse_program(
        "e(1,2).\ne(2,3).\ne(4,5).\n0.5::p(X,Y) :- e(X,Y).\n\
             p(X,Z) :- e(X,Y), p(Y,Z).\nquery(p(1,_)).\n",
    )
    .unwrap();
    let n = normalize(&p, Default::default()).unwrap();
    let m = rewrite(&n).unwrap().program;
    let text: Vec<String> = m.rules.iter().map(|r| r.to_string()).collect();
    assert!(!text.iter().any(|t| t.contains("$m_e")), "{text:?}");
    let facts: Vec<(&str, usize)> = m
        .facts
        .iter()
        .map(|(_, f)| (&*f.name, f.probs.len()))
        .collect();
    assert_eq!(facts, [("e", 3)]);
    assert!(
        text.iter()
            .any(|t| t.starts_with("p(X,Z) :- '$m_p_bf'(X), e(X,Y), p(Y,Z)")),
        "{text:?}"
    );
}

/// A predicate whose rules read only facts is given too, and its
/// negation filters the demand: the magic rule of `q` reads it, so `q`
/// is demanded only where `nt` fails.
#[test]
fn a_negation_of_a_given_predicate_filters_the_demand() {
    let p = parse_program(
        "lc(s,a,r(a)).\nlc(s,b,r(c)).\nnt(G,B) :- lc(G,B,R), R = r(B).\n\
             0.5::q(X,N) :- lc(s,X,_), N = 1.\n\
             p(X,N) :- lc(s,X,_), \\+ nt(s,X), q(X,N).\nquery(p(b,_)).\n",
    )
    .unwrap();
    let n = normalize(&p, Default::default()).unwrap();
    let m = rewrite(&n).unwrap().program;
    let text: Vec<String> = m.rules.iter().map(|r| r.to_string()).collect();
    assert!(
        !text
            .iter()
            .any(|t| t.contains("$m_nt") || t.contains("$m_lc")),
        "{text:?}"
    );
    assert!(
        text.iter()
            .any(|t| t.starts_with("'$m_q_bf'(X) :- '$m_p_bf'(X), ") && t.contains("\\+nt(s,X)")),
        "{text:?}"
    );
}

/// The negation filters the grounded demand too: `nt(s, a)` holds in
/// every world, so `q` is not demanded for `a`, and is for `b`, where
/// `nt` fails: the grounding has `q(b,1)` and not `q(a,1)`.
#[test]
fn a_negation_of_a_certain_atom_stops_the_grounded_demand() {
    let p = parse_program(
        "lc(s,a,r(a)).\nlc(s,b,r(c)).\nnt(G,B) :- lc(G,B,R), R = r(B).\n\
             0.5::q(X,N) :- lc(s,X,_), N = 1.\n\
             p(X,N) :- lc(s,X,_), \\+ nt(s,X), q(X,N).\nquery(p(a,_)).\nquery(p(b,_)).\n",
    )
    .unwrap();
    let n = normalize(&p, Default::default()).unwrap();
    let m = rewrite(&n).unwrap().program;
    let gp = crate::ground::engine::ground_normalized(&m, None).unwrap();
    let atoms: Vec<String> = gp.atoms().iter().map(|a| a.to_string()).collect();
    assert!(atoms.contains(&"q(b,1)".to_string()), "{atoms:?}");
    assert!(!atoms.contains(&"q(a,1)".to_string()), "{atoms:?}");
}

/// A demand reads the literals before it that bear on its bound
/// arguments: `c` is demanded where `a` holds, whatever `b` holds, and
/// `b`, with no argument bound, wherever `h` is
/// (tests/regress/magic_bearing.pl, by hand, its facts made rules on
/// `s`, as a predicate of facts is given).
#[test]
fn a_demand_reads_the_literals_that_bear_on_it() {
    let p = parse_program(
        "s.\n0.5::a(1) :- s.\n0.4::d(5) :- s.\nb(7) :- d(9).\n0.6::c(1,3) :- s.\n\
             h(X) :- a(X), b(Y), c(X,Z).\nquery(h(1)).\n",
    )
    .unwrap();
    let n = normalize(&p, Default::default()).unwrap();
    let m = rewrite(&n).unwrap().program;
    let text: Vec<String> = m.rules.iter().map(|r| r.to_string()).collect();
    assert!(
        text.contains(&"'$m_c_bf'(X) :- '$m_h_b'(X), a(X).".to_string()),
        "{text:?}"
    );
    assert!(
        text.contains(&"'$m_b_f' :- '$m_h_b'(X).".to_string()),
        "{text:?}"
    );
}

/// The demand of a walk that grows its list under `\\+ mem(X, Seen)`
/// derives itself, and the rewrite cannot read the negation: the
/// program is resolved top-down, as is a path that grows its list
/// under `\\+ mem(B, L)` where the rewrite puts `mem`'s demand inside
/// the path's recursion. A demand that no recursion derives is bounded
/// without the negation, and the rewrite is ground; so is one that a
/// recursion derives in a program that builds no values, whose rewrite
/// is finite, one whose recursion builds its values from atoms outside
/// it, a time index under `time(T)`, and one that counts along a level,
/// `Q is P + 1` under `peg(P)`.
#[test]
fn a_negation_the_demand_leaves_out_routes_top_down_under_a_recursive_demand() {
    let top_down = |source: &str| {
        let p = parse_program(source).unwrap();
        let (lowered, _) = crate::ground::front::lowering::lower(&p).unwrap();
        let n = normalize(&lowered, Default::default()).unwrap();
        rewrite(&n).unwrap().top_down
    };
    assert!(top_down(
        "mem(X, [X|_]).\nmem(X, [_|T]) :- mem(X, T).\nd(1).\nd(2).\n\
             w(S, S).\nw(S, L) :- d(X), \\+ mem(X, S), w([X|S], L).\nquery(w([], _)).\n"
    ));
    assert!(!top_down(
        "prof(p).\nstud(s).\nta(c, s).\ncourse(c).\n0.5::pos(B) :- prof(B).\n\
             adv(A, B) :- stud(A), prof(B), \\+ pos(B).\naux(A, B) :- ta(A, C), adv(C, B).\n\
             t(A, B) :- course(A), prof(B), \\+ aux(A, B), pos(B).\nquery(t(c, p)).\n"
    ));
    assert!(!top_down(
        "e(1, 2).\ne(2, 3).\ns(3).\nq(1).\n0.5::st(M) :- s(M).\n\
             lv(V) :- e(V, M), \\+ st(M).\npt(X) :- q(X).\n\
             pt(Y) :- pt(X), e(X, Y), lv(Y).\nquery(pt(_)).\n"
    ));
    assert!(top_down(
        "e(a, b).\ne(b, c).\nmem(X, [X|_]).\nmem(X, [_|T]) :- mem(X, T).\nd(B, B, [B]).\n\
             d(B, E, [B|L]) :- e(B, M), d(M, E, L), \\+ mem(B, L).\n\
             d(B, E, [M|L]) :- e(M, B), d(M, E, L), \\+ mem(B, L).\n\
             0.5::s(B, E) :- d(B, E, _).\nquery(s(a, c)).\n"
    ));
    assert!(!top_down(
        "time(T) :- between(1, 3, T).\n0.5::seen(T) :- time(T).\nagrees(0).\n\
             agrees(T) :- time(T), S is T - 1, agrees(S), \\+ seen(T).\nquery(agrees(3)).\n"
    ));
    assert!(!top_down(
        "peg(P) :- between(1, 3, P).\n0.5::hit(P) :- peg(P).\ncount(4, 0).\n\
             count(P, K) :- peg(P), Q is P + 1, count(Q, J), hit(P), K is J + 1.\n\
             count(P, K) :- peg(P), Q is P + 1, count(Q, K), \\+ hit(P).\nquery(count(1, _)).\n"
    ));
}

/// A recursion whose level a comparison bounds before each read, the way
/// the level moves, is ground from its demand, down or up, against a
/// constant or a bound the recursion passes on: the diamond loop read
/// from its end (`s(T)` from `s(T - 1)`) or from its start, each step
/// a route or a negated route and drop. A comparison after the read,
/// one the wrong way, or one against the level itself bounds nothing,
/// and the program stays top-down.
#[test]
fn a_level_a_comparison_bounds_before_its_read_is_ground_from_its_demand() {
    let top_down = |rules: &str, query: &str| {
        let source = format!(
            "0.5::route(T) :- step(T).\n0.0001::drop(T) :- step(T).\n\
                 step(T) :- between(0, 9, T).\n{rules}\nquery({query}).\n"
        );
        let p = parse_program(&source).unwrap();
        let (lowered, _) = crate::ground::front::lowering::lower(&p).unwrap();
        let n = normalize(&lowered, Default::default()).unwrap();
        rewrite(&n).unwrap().top_down
    };
    // Down to a constant, and down to a bound passed on.
    assert!(!top_down(
        "s(0).\ns(T) :- T > 0, J is T - 1, s(J), route(J).\n\
             s(T) :- T > 0, J is T - 1, s(J), \\+ route(J), \\+ drop(J).",
        "s(10)"
    ));
    assert!(!top_down(
        "s(L, L).\ns(T, L) :- J is T - 1, J >= L, s(J, L), route(J).\n\
             s(T, L) :- J is T - 1, J >= L, s(J, L), \\+ route(J), \\+ drop(J).",
        "s(10, 0)"
    ));
    // Up to a constant, and up to a bound passed on.
    assert!(!top_down(
        "s(10).\ns(T) :- 10 > T, J is T + 1, s(J), route(T).\n\
             s(T) :- 10 > T, J is T + 1, s(J), \\+ route(T), \\+ drop(T).",
        "s(0)"
    ));
    assert!(!top_down(
        "s(N, N).\ns(T, N) :- T < N, J is T + 1, s(J, N), route(T).\n\
             s(T, N) :- T < N, J is T + 1, s(J, N), \\+ route(T), \\+ drop(T).",
        "s(0, 10)"
    ));
    // The comparison after the read, the wrong way, or against the
    // level.
    assert!(top_down(
        "s(0).\ns(T) :- J is T - 1, s(J), T > 0, route(J).\n\
             s(T) :- J is T - 1, s(J), T > 0, \\+ route(J), \\+ drop(J).",
        "s(10)"
    ));
    assert!(top_down(
        "s(0).\ns(T) :- T < 20, J is T - 1, s(J), route(J).\n\
             s(T) :- T < 20, J is T - 1, s(J), \\+ route(J), \\+ drop(J).",
        "s(10)"
    ));
    assert!(top_down(
        "s(0).\ns(T) :- J is T - 1, T > J, s(J), route(J).\n\
             s(T) :- J is T - 1, T > J, s(J), \\+ route(J), \\+ drop(J).",
        "s(10)"
    ));
}

/// A demand that binds an argument the body reads only as the value of
/// an `is` grounds that rule under the demand without it, which the
/// demand feeds; a rule that reads the argument keeps it.
#[test]
fn a_binding_read_only_by_is_is_dropped() {
    let p = parse_program(
        "0.5::d(1,0); 0.5::d(1,1).\n0.5::d(2,0); 0.5::d(2,1).\nnext(1,2).\n\
             s(1,S) :- d(1,S).\ns(K,S) :- next(J,K), s(J,S0), d(K,D), S is S0+D.\nquery(s(2,1)).\n",
    )
    .unwrap();
    let n = normalize(&p, Default::default()).unwrap();
    let m = rewrite(&n).unwrap().program;
    let text: Vec<String> = m.rules.iter().map(|r| r.to_string()).collect();
    assert!(
        text.contains(&"'$m_s_bf'(K) :- '$m_s_bb'(K,S).".to_string()),
        "{text:?}"
    );
    assert!(
        text.iter()
            .any(|t| t.starts_with("s(K,S) :- '$m_s_bf'(K),")),
        "{text:?}"
    );
    assert!(
        !text
            .iter()
            .any(|t| t.starts_with("s(K,S) :- '$m_s_bb'(K,S),")),
        "{text:?}"
    );
    assert!(
        text.iter()
            .any(|t| t.starts_with("s(1,S) :- '$m_s_bb'(1,S),")),
        "{text:?}"
    );
}
