//! Programs that no demand makes safe, resolved top-down
//! (`src/ground/engine/topdown.rs`): queries of terms with variables in
//! them, clauses that answer with a variable, annotated disjunctions whose
//! heads have variables only their callers bind. The answers are worked out
//! by hand as ProbLog gives them; a grammar and a hidden Markov model are
//! under `tests/regress/` (`topdown_*.pl`), with their expected outcomes.
use crate::common;

use tddlog::Options;

/// The answers of `source`, each atom as printed with its probability.
fn answers(source: &str) -> Vec<(String, f64)> {
    let run = common::run(source, &Options::default()).unwrap();
    run.results
        .expect("consistent evidence")
        .iter()
        .map(|r| (r.to_string(), r.probability))
        .collect()
}

/// Asserts that `source` answers exactly the atoms of `expected`, in any
/// order, with their probabilities.
fn assert_answers(source: &str, expected: &[(&str, f64)]) {
    let mut got = answers(source);
    got.sort_by(|a, b| a.0.cmp(&b.0));
    let mut want: Vec<(&str, f64)> = expected.to_vec();
    want.sort_by(|a, b| a.0.cmp(b.0));
    assert_eq!(
        got.iter().map(|(a, _)| a.as_str()).collect::<Vec<_>>(),
        want.iter().map(|(a, _)| *a).collect::<Vec<_>>(),
        "{source}\n{got:?}"
    );
    for ((a, p), (_, q)) in got.iter().zip(&want) {
        assert!((p - q).abs() < 1e-9, "{a}: {p} against {q}");
    }
}

/// The error `source` is refused with.
fn refusal(source: &str) -> String {
    match common::run(source, &Options::default()) {
        Err(e) => e.to_string(),
        Ok(_) => panic!("not refused: {source}"),
    }
}

#[test]
fn a_grammar_parses_words_of_a_given_length() {
    // x -> 0.6 :: c | 0.4 :: x x, its stack of symbols still to expand
    // carried with the word read so far. A word of n letters has as many
    // parse trees as the (n-1)th Catalan number, each of probability
    // 0.6^n 0.4^(n-1).
    assert_answers(
        "derive([], [x]).
         0.6::derive([c|W], S) ; 0.4::derive(W, [x,x|S]) :- derive(W, [x|S]).
         sentence(W) :- rev(W, [], R), derive(R, []).
         rev([], L, L).
         rev([H|T], A, L) :- rev(T, [H|A], L).
         query(sentence([_])).
         query(sentence([_,_])).
         query(sentence([_,_,_])).",
        &[
            ("sentence([c])", 0.6),
            ("sentence([c, c])", 0.6 * 0.6 * 0.4),
            ("sentence([c, c, c])", 2.0 * 0.216 * 0.16),
        ],
    );
}

#[test]
fn a_reversed_list_is_answered_with_its_variables() {
    // seen([X1, X2, X3]) rolls X3 after X2 after X1 = 1, the coin of each
    // roll chosen once per previous side: coin(_, 1) is one choice, so
    // that seen([1, 1, 2]) needs both of its sides and cannot hold.
    assert_answers(
        "1/2::coin(1,D); 1/2::coin(2,D) :- side(D).
         side(1). side(2).
         roll([1]).
         roll([H,F|L]) :- roll([F|L]), coin(H,F).
         seen(L) :- rev(L, [], R), roll(R).
         rev([], L, L).
         rev([H|T], A, L) :- rev(T, [H|A], L).
         query(seen([_,_,_])).",
        &[
            ("seen([1, 1, 1])", 0.5),
            ("seen([1, 1, 2])", 0.0),
            ("seen([1, 2, 1])", 0.25),
            ("seen([1, 2, 2])", 0.25),
        ],
    );
}

#[test]
fn a_choice_is_made_once_for_each_value_its_caller_gives() {
    // bit(T, _) is chosen at each T the walk reaches.
    assert_answers(
        "0.5::bit(T,0); 0.5::bit(T,1).
         step([X|_], T, X) :- bit(T, X).
         step([H|Tail], T, V) :- bit(T, X), X \\= H, TT is T+1, step(Tail, TT, V).
         coin(L, V) :- step(L, 1, V).
         query(coin([1,0], _)).",
        &[("coin([1, 0],1)", 0.5), ("coin([1, 0],0)", 0.25)],
    );
}

#[test]
fn a_query_rule_asks_for_lists_of_each_length() {
    assert_answers(
        "0.5::start(sun); 0.5::start(rain).
         0.6::trans(T,sun,sun); 0.4::trans(T,sun,rain).
         0.2::trans(T,rain,sun); 0.8::trans(T,rain,rain).
         seq([S|L]) :- start(S), more(S, L, 0).
         more(_, [], _).
         more(S, [S2|L], T) :- trans(T, S, S2), T1 is T + 1, more(S2, L, T1).
         query(seq(L)) :- between(1, 2, N), length(L, N).",
        &[
            ("seq([sun])", 0.5),
            ("seq([rain])", 0.5),
            ("seq([sun, sun])", 0.3),
            ("seq([sun, rain])", 0.2),
            ("seq([rain, sun])", 0.1),
            ("seq([rain, rain])", 0.4),
        ],
    );
}

#[test]
fn a_cycle_of_calls_is_completed() {
    // p(a, _) calls itself through b and c. Every path out of a starts
    // with e(a, b), and a is reached again through b or through c.
    assert_answers(
        "0.5::e(a,b). 0.5::e(b,c). 0.5::e(c,a). 0.5::e(b,a).
         p(X,Y) :- e(X,Y).
         p(X,Y) :- e(X,Z), p(Z,Y).
         pair(X, Y, [X, Y]).
         w(L) :- pair(X, Y, L), p(X, Y).
         query(w([a,_])).",
        &[
            ("w([a, a])", 0.5 * (1.0 - 0.5 * (1.0 - 0.25))),
            ("w([a, b])", 0.5),
            ("w([a, c])", 0.25),
        ],
    );
}

#[test]
fn an_answer_with_variables_is_an_atom_of_its_own() {
    // q(_) holds where f does, whatever a caller binds its argument to.
    assert_answers(
        "0.5::f. 0.4::g.
         q(X) :- f.
         q(b) :- g.
         pair(X, Y, [X, Y]).
         w(L) :- pair(a, Y, L), q(Y), Y = b.
         query(w(_)).",
        &[("w([a, b])", 1.0 - 0.5 * 0.6)],
    );
    // ProbLog prints a query's answer with variables by names of its own.
    let e = refusal(
        "0.5::f.
         q(X) :- f.
         query(q(_)).",
    );
    assert!(
        e.contains("a query answered by a term with variables"),
        "{e}"
    );
}

#[test]
fn identities_of_terms_with_variables_are_read_where_no_call_changes_them() {
    // A == B of one variable, and a list of two items \= [], hold however
    // a call binds the variables.
    assert_answers(
        "0.5::f.
         twin(X, [X, X]).
         w(V) :- twin(Y, L), L = [A, B], A == B, L \\= [], f, Y = V.
         query(w(c)).",
        &[("w(c)", 0.5)],
    );
    // A == unknown of a free A fails for the call fill(A) and holds for the
    // call fill(unknown), whose answers share the atom fill(unknown): ProbLog
    // answers q by the first call's proofs, 0.1, which one atom cannot say.
    let e = refusal(
        "0.1::p1.
         p(A) :- p1, A = unknown.
         fill(A) :- A == unknown.
         fill(A) :- p(A), fill(A).
         q :- fill(A).
         query(q).",
    );
    assert!(e.contains("of terms with variables"), "{e}");
}

#[test]
fn univ_builds_and_takes_apart_terms_with_variables() {
    // The lists of terms with variables the queries ask for have the
    // program resolved top-down. sh(T) builds node(L, R) before kid/2 binds
    // L and R where T is free, and takes T apart where the query's
    // node(_, _) binds it; leaf(U) is the term of a list of one item.
    let program = "0.5::pick(a); 0.5::pick(b).
         kid(X, X).
         mk(X, T) :- T =.. [node, L, R], kid(X, L), kid(X, R).
         sh(T) :- pick(X), mk(X, T).
         leaf(U) :- pick(X), U =.. [X].
         two(T, U, [T, U]).
         v(L) :- two(T, U, L), sh(T), sh(U).
         w(L) :- two(T, U, L), sh(T), leaf(U).";
    assert_answers(
        &format!("{program} query(v([_, _])). query(w([node(_, _), _]))."),
        &[
            ("v([node(a,a), node(a,a)])", 0.5),
            ("v([node(a,a), node(b,b)])", 0.0),
            ("v([node(b,b), node(a,a)])", 0.0),
            ("v([node(b,b), node(b,b)])", 0.5),
            ("w([node(a,a), a])", 0.5),
            ("w([node(a,a), b])", 0.0),
            ("w([node(b,b), a])", 0.0),
            ("w([node(b,b), b])", 0.5),
        ],
    );
    // A list of no fixed length, or whose first item is no atom, gives no
    // term: ProbLog's call mode error.
    for body in ["T =.. [f|_]", "T =.. [1, a]"] {
        let e = refusal(&format!(
            "0.5::f. w(T) :- f, {body}. one(X, [X]). u(L) :- one(T, L), w(T). query(u([_]))."
        ));
        assert!(e.contains("ProbLog's call mode error"), "{body}: {e}");
    }
}

#[test]
fn a_comparison_of_terms_with_variables_is_made_as_problog_makes_it() {
    // count(s, N) \= count(s, 0) fails while N is free, as in ProbLog:
    // member/2 written so stops at the first count of s. No other call of
    // member/2 or get/2 answers their atoms. The query of a list with a
    // variable in it, which one/2 answers with a variable, has the program
    // resolved top-down.
    assert_answers(
        "0.5::f.
         member(A, [A|_]).
         member(A, [H|T]) :- A \\= H, member(A, T).
         get(X, N) :- member(count(X, N), [count(s, 0), count(m, 1), count(s, 2)]).
         one(X, [X]).
         w(L) :- one(N, L), f, get(s, N).
         query(w([_])).",
        &[("w([0])", 0.5)],
    );
    // The calls w([_]) and w([0]) both answer w([0]); each calls get(s, N)
    // with N a variable of its own clause, not of its call, so that both
    // prove w([0]) alike and share its atom, which is answered once, as
    // ProbLog answers it.
    assert_answers(
        "0.5::f.
         member(A, [A|_]).
         member(A, [H|T]) :- A \\= H, member(A, T).
         get(X, N) :- member(count(X, N), [count(s, 0), count(m, 1), count(s, 2)]).
         one(X, [X]).
         w(L) :- one(_, L), get(s, N), f, L = [N].
         query(w([_])).
         query(w([0])).",
        &[("w([0])", 0.5)],
    );
}

#[test]
fn a_negation_called_with_variables_holds_where_none_of_its_answers_does() {
    // ProbLog's answers, one query at a time. t(X), w and f(X) negate a goal
    // over X while X is free: no c(X) holds together with a, 0.7 + 0.3 *
    // 0.5 * 0.4, whichever X d(X) binds after it; forall(c(X), a) where X is
    // free holds where a does or no c(X) does, 1 - 0.7 * (1 - 0.5 * 0.4).
    // A call that binds X first, t(1), reads the one answer c(1).
    let program = "0.3::a. 0.5::c(1). 0.6::c(2). d(1). d(2).
         t(X) :- \\+ (c(X), a), d(X).
         w :- \\+ (c(X), a), d(X).
         f(X) :- forall(c(X), a), d(X).";
    let free = 0.7 + 0.3 * 0.5 * 0.4;
    let all = 1.0 - 0.7 * (1.0 - 0.5 * 0.4);
    assert_answers(
        &format!("{program} query(t(_)). query(w). query(f(_))."),
        &[
            ("t(1)", free),
            ("t(2)", free),
            ("w", free),
            ("f(1)", all),
            ("f(2)", all),
        ],
    );
    assert_answers(
        &format!("{program} query(t(1))."),
        &[("t(1)", 1.0 - 0.3 * 0.5)],
    );
    // Asked together, the two calls answer t(1) by proofs of their own,
    // which one atom cannot hold.
    let e = refusal(&format!("{program} query(t(_)). query(t(1))."));
    assert!(e.contains("a negation of a call with variables"), "{e}");
}

#[test]
fn var_and_nonvar_test_a_term_as_it_stands_where_they_are_called() {
    // ProbLog's answers, one query at a time. v(X) called with X free
    // takes its first clause, a; called with X bound, its second, b(X).
    // n(X) tests X after b(X) has bound it, m(Y) a compound term, and u(X)
    // negates a test that holds while X is free.
    let program = "0.3::a. 0.6::b(1). 0.7::b(2).
         v(X) :- var(X), a, X = 1.
         v(X) :- nonvar(X), b(X).
         n(X) :- b(X), var(X).
         m(Y) :- nonvar(f(Y)), b(Y).
         u(X) :- \\+ var(X), b(X).";
    assert_answers(
        &format!("{program} query(v(_)). query(n(_)). query(m(_)). query(u(_))."),
        &[("v(1)", 0.3), ("m(1)", 0.6), ("m(2)", 0.7)],
    );
    assert_answers(
        &format!("{program} query(v(1)). query(v(2))."),
        &[("v(1)", 0.6), ("v(2)", 0.7)],
    );
    // Asked together, the two calls answer v(1) by proofs of their own,
    // which one atom cannot hold.
    let e = refusal(&format!("{program} query(v(_)). query(v(1))."));
    assert!(e.contains("var/1 of a term with variables"), "{e}");
}

/// The diamond loop counted down from `n` to zero, `test` stopping it, and
/// a ring of `n` nodes walked back from its last node to its first: each
/// step routes the signal one way with probability 0.5 and loses it the
/// other way with probability 0.0001, so that `s(n)` holds with
/// probability 0.99995^n, and each edge of the ring holds with probability
/// 0.999, so that `reach(n - 1)` holds with probability 0.999^(n - 1).
fn countdown(n: usize, test: &str) -> String {
    format!(
        "0.5::route(T) :- step(T).
         0.0001::drop(T) :- step(T).
         step(T) :- between(0, {n}, T).
         s(0).
         s(T) :- {test}, J is T - 1, s(J), route(J).
         s(T) :- {test}, J is T - 1, s(J), \\+ route(J), \\+ drop(J).
         node(X) :- between(0, {m}, X).
         0.999::edge(Y, X) :- node(X), X > 0, Y is X - 1.
         0.999::edge({m}, 0).
         reach(0).
         reach(X) :- edge(Y, X), reach(Y).
         query(s({n})).
         query(reach({m})).",
        m = n - 1
    )
}

/// Calls resolved top-down nest as deep as the grounding's bound allows,
/// past the thousand the resolution refused when it recursed on the
/// thread's stack, here the test harness's 2 MB: the loop's 2000 nested
/// calls, and the ring's 2000 calls in one cycle, completed by its first.
/// The loop stopped by `T =\= 0`, which bounds no level, negates a
/// derived predicate along a recursion that counts, and the program is
/// resolved top-down; stopped by `T > 0`, it is ground from its demand.
/// The two writings answer alike.
#[test]
fn a_loop_and_a_cycle_resolved_top_down_nest_past_a_thousand_calls() {
    let n = 2000;
    let expected = [
        (format!("s({n})"), 0.99995f64.powi(n as i32)),
        (format!("reach({})", n - 1), 0.999f64.powi(n as i32 - 1)),
    ];
    for (test, top_down) in [("T =\\= 0", true), ("T > 0", false)] {
        let source = countdown(n, test);
        let gp = common::ground(&source, common::Rows::Classes, false);
        assert_eq!(
            gp.stats.top_down.0 > 0,
            top_down,
            "{test}: {:?}",
            gp.stats.top_down
        );
        let got = answers(&source);
        assert_eq!(got.len(), expected.len(), "{test}: {got:?}");
        for ((a, p), (b, q)) in got.iter().zip(&expected) {
            assert_eq!(a, b, "{test}");
            assert!((p - q).abs() < 1e-9, "{test}: {a} = {p} against {q}");
        }
    }
}

/// A negation that ProbLog calls before a literal written after it binds
/// its variables reads alike where the recursion is ground from its bound
/// end (`src/ground/front/linear.rs`), which schedules the steps of the chain
/// itself. `p(1,3)` holds by `e(1,2)` and `e(2,3)`. In the first program
/// `\+ q(Z)` is called with `Z` free: no `q(_)` holds, 0.6 * 0.9^36. In the
/// second `\+ q(Z,W)` follows the recursive call that binds `Z`: no
/// `q(2,_)` holds, 0.6. The facts that only the program as written reads
/// (the other `q`, the edges into 2) make the rewrite the smaller in the
/// first; in the second the program as written stands. A rule `u :-
/// p(X,3)` asks `p` with its source free, which the rewrite declines, so
/// that each program is also answered as written.
#[test]
fn a_negation_before_its_binding_reads_alike_from_the_bound_end() {
    let mut facts = String::from("0.5::e(1,2). 0.5::e(2,3). 0.4::q(2). 0.4::q(2,a).");
    for k in 5..41 {
        facts += &format!(" 0.1::q({k}). 0.1::q({k},b). 0.5::e({},2).", k + 5);
    }
    facts += " p(X,Y) :- e(X,Y).";
    for (rule, expected, rewritten) in [
        (
            "p(X,Y) :- \\+ q(Z), e(X,Z), p(Z,Y).",
            0.6 * 0.9f64.powi(36) * 0.25,
            &["p/2"][..],
        ),
        ("p(X,Y) :- p(Z,Y), \\+ q(Z,W), e(X,Z).", 0.6 * 0.25, &[]),
    ] {
        let program = format!("{facts} {rule}");
        let declined = answers(&format!("{program} u :- p(X,3). query(u). query(p(1,3))."));
        let (_, written) = declined
            .iter()
            .find(|(a, _)| a == "p(1,3)")
            .unwrap_or_else(|| panic!("{rule}: {declined:?}"));
        assert!(
            (written - expected).abs() < 1e-9,
            "{rule}: as written {written} against {expected}"
        );
        let asked = format!("{program} query(p(1,3)).");
        let gp = common::ground(&asked, common::Rows::Classes, false);
        assert_eq!(gp.stats.from_bound_end, rewritten, "{rule}");
        assert_answers(&asked, &[("p(1,3)", expected)]);
    }
}

// A binding that raises an error where it is called, one no query calls,
// does not stop the program: the grounding is redone top-down, in
// ProbLog's order, and the error stands only where that reaches it.
// ProbLog 2.3.0 (`-k sdd`) answers `p(1)` 0.5 in each program, and stops
// on `p(0)` with a call mode error (a findall's result, `=..`), a type
// error (call/1 of 3), no clauses (`nosuch/0`), an invalid value (2) or
// an unknown function (`a/0`). It answers `t` 0 where its guard fails
// before `p(0)` is called, and stops where it holds (`c(1)`).
#[test]
fn an_error_of_a_binding_no_query_calls_is_not_refused() {
    let findall = "q(0, foo). q(1, [a]). r(a). 0.5::e.\np(X) :- q(X, R), findall(Y, r(Y), R), e.";
    let flexible = "q(0, 2). q(1, 0.5).\nP::p(X) :- q(X, P).";
    let programs = [
        (findall, "which is no list (ProbLog's call mode error)"),
        (
            "q(0, foo). q(1, [f, a]). 0.5::e.\np(X) :- q(X, L), T =.. L, e.",
            "no list (ProbLog's call mode error)",
        ),
        (
            "q(0, []). q(1, [f, a]). 0.5::e.\np(X) :- q(X, L), T =.. L, e.",
            "an empty list (ProbLog's call mode error)",
        ),
        (
            "q(0, [1, a]). q(1, [f, a]). 0.5::e.\np(X) :- q(X, L), T =.. L, e.",
            "its first item is no atom (ProbLog's call mode error)",
        ),
        (
            "q(0, 3). q(1, r). r. 0.5::e.\np(X) :- q(X, G), call(G), e.",
            "which is no goal (ProbLog's type error)",
        ),
        (
            "q(0, nosuch). q(1, r). r. 0.5::e.\np(X) :- q(X, G), call(G), e.",
            "no clauses for nosuch/0",
        ),
        (flexible, "probability 2 out of range"),
        (
            "q(0, a). q(1, 0.5).\nP::p(X) :- q(X, P).",
            "a probability that is not a number",
        ),
    ];
    for (program, why) in programs {
        assert_answers(&format!("{program}\nquery(p(1))."), &[("p(1)", 0.5)]);
        let e = refusal(&format!("{program}\nquery(p(0))."));
        assert!(e.contains(why), "{program}: {e}");
    }
    let t = "b(0). b(1).\nt :- c(W), W > 0, b(X), p(X).\nquery(t).";
    for (program, why) in [(findall, "which is no list"), (flexible, "out of range")] {
        assert_answers(&format!("{program}\nc(0).\n{t}"), &[("t", 0.0)]);
        let e = refusal(&format!("{program}\nc(1).\n{t}"));
        assert!(e.contains(why), "{program}: {e}");
    }
    assert_answers(
        &format!("{findall}\nevidence(p(1)).\nquery(e)."),
        &[("e", 1.0)],
    );
    // ProbLog takes flexible heads whose probabilities sum past one
    // (`p(0)` 0.7), where tddlog refuses; a query of the other binding is
    // answered as ProbLog does.
    assert_answers(
        "q(0, 0.7, 0.6). q(1, 0.3, 0.2).\nP::p(X); Q::b(X) :- q(X, P, Q).\nquery(p(1)).",
        &[("p(1)", 0.3)],
    );
}
