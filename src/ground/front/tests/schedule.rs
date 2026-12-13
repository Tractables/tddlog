
use super::*;
use crate::syntax::parse_program;

/// The switches, positive or negated, come after every other literal,
/// in source order; a negative literal that is no switch is placed as
/// soon as its variables are bound, and in the order of the source
/// after the atoms written before it.
#[test]
fn switches_come_last() {
    let p = parse_program("h(X,Y) :- s(X), q(X,Y), \\+ t(X), r(Y), \\+ w(X).\n").unwrap();
    let order = |order| {
        schedule_body(
            &p.clauses[0].body,
            &mut FxHashSet::default(),
            |i| matches!(i, 0 | 2),
            order,
        )
    };
    assert_eq!(order(Order::Join), Ok(vec![1, 4, 3, 0, 2]));
    assert_eq!(order(Order::Source), Ok(vec![1, 3, 4, 0, 2]));
}

/// A body without variables orders as one with them does where every
/// literal is ready: the others first, the atoms in source order (from
/// the one a round adds to), the switches last; the source order keeps
/// the literals as written.
#[test]
fn a_ground_body_orders_as_its_literals_are_ready() {
    let p = parse_program("h :- s(a), q(a,b), \\+ t(a), r(b), \\+ w(a), u(c).\n").unwrap();
    let order = |order| {
        schedule_body(
            &p.clauses[0].body,
            &mut FxHashSet::default(),
            |i| matches!(i, 0 | 2),
            order,
        )
    };
    assert_eq!(order(Order::Join), Ok(vec![4, 1, 3, 5, 0, 2]));
    assert_eq!(order(Order::Source), Ok(vec![1, 3, 4, 5, 0, 2]));
    assert_eq!(order(Order::From(3)), Ok(vec![4, 3, 1, 5, 0, 2]));
    assert_eq!(order(Order::From(4)), Ok(vec![4, 1, 3, 5, 0, 2]));
}

/// An atom that shares no variable with those bound waits for one
/// that does where the grounder joins them: `c(Y)` after `b(X, Y)`;
/// the magic rewrite keeps the order of the source; a round whose new
/// tuples are `b`'s joins from `b`.
#[test]
fn an_atom_unbound_waits_for_one_that_joins() {
    let p = parse_program("h(X) :- a(X), c(Y), b(X, Y), d(Z).\n").unwrap();
    let order = |o| schedule_body(&p.clauses[0].body, &mut FxHashSet::default(), |_| false, o);
    assert_eq!(order(Order::Join), Ok(vec![0, 2, 1, 3]));
    assert_eq!(order(Order::Source), Ok(vec![0, 1, 2, 3]));
    assert_eq!(order(Order::From(2)), Ok(vec![2, 0, 1, 3]));
}

/// `memberchk/2` waits for the element an atom written before it
/// binds, though the list is bound first: a join from `r` would
/// otherwise bind `X` to the list's first item.
#[test]
fn memberchk_waits_for_its_element() {
    let p = parse_program("h(X, L) :- m(X), memberchk(X, L), r(L).\n").unwrap();
    let mut body = p.clauses[0].body.clone();
    let Literal::Pos(a) = &body[1] else {
        unreachable!("an atom")
    };
    body[1] = Literal::Builtin(Builtin::Memberchk, a.args.to_vec(), false);
    let order = schedule_body(&body, &mut FxHashSet::default(), |_| false, Order::From(2));
    assert_eq!(order, Ok(vec![2, 0, 1]));
}

/// The atom that shares the most bound variables comes next: from the
/// new tuples of `l`, `g` (sharing `L1` and `D1`) before the demand `m`
/// and `a`, which share only `G`; then `m` (`G` and `L`), then `a`, a
/// lookup.
#[test]
fn the_atom_sharing_most_comes_next() {
    let p =
        parse_program("l(G, B, L) :- m(G, B, L, D), a(G, D), g(R, L, L1, D1), l(G, A, L1, D1).\n")
            .unwrap();
    let order = schedule_body(
        &p.clauses[0].body,
        &mut FxHashSet::default(),
        |_| false,
        Order::From(3),
    );
    assert_eq!(order, Ok(vec![3, 2, 0, 1]));
}

/// An atom with a variable bound at a key of its relation ranks with
/// the lookups: from the new tuples of `f(P, K)`, the successor fact
/// `next(P, J)`, each of whose arguments is a key, comes before `c(J,
/// K)`, which is written first and shares as many bound variables, and
/// makes it a lookup.
#[test]
fn an_atom_bound_at_a_key_ranks_with_the_lookups() {
    let p = parse_program("c(J, K1) :- c(J, K), next(P, J), f(P, K), s(K, K1).\n").unwrap();
    let order = |next: &'static [usize]| {
        schedule_keyed(
            &p.clauses[0].body,
            &mut FxHashSet::default(),
            |_| false,
            |i| if i == 1 { next } else { &[] },
            Order::From(2),
        )
    };
    assert_eq!(order(&[]), Ok(vec![2, 0, 1, 3]));
    assert_eq!(order(&[0, 1]), Ok(vec![2, 1, 0, 3]));
}
