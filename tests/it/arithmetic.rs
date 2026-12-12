//! Arithmetic (`is/2` and the arithmetic comparisons) as ProbLog 2.3.0
//! computes it, with Python's numbers: `rem` and `sign` as its function
//! table defines them, an integer compared with a float exactly, and an
//! error where ProbLog stops with one (a division by zero, a function it
//! does not know) or where tddlog's 64-bit integers end and ProbLog's
//! unbounded ones go on. Answers from `problog -k sdd`.
use crate::common;

use tddlog::Options;

/// The answers of `source`, each atom as printed with its probability, or
/// the error it is refused with.
fn answers(source: &str) -> Result<Vec<(String, f64)>, String> {
    let run = common::run(source, &Options::default()).map_err(|e| e.to_string())?;
    Ok(run
        .results
        .expect("consistent evidence")
        .iter()
        .map(|r| (r.to_string(), r.probability))
        .collect())
}

/// Asserts that `source`'s one query `q` has probability `p`, ProbLog's.
fn assert_query(source: &str, p: f64) {
    let got = answers(source).unwrap_or_else(|e| panic!("{source}: refused: {e}"));
    assert_eq!(got.len(), 1, "{source}: {got:?}");
    assert!(
        (got[0].1 - p).abs() < 1e-12,
        "{source}: {} = {} where ProbLog gives {p}",
        got[0].0,
        got[0].1
    );
}

/// Asserts that `source` is refused with an arithmetic error that says
/// `why`.
fn assert_refused(source: &str, why: &str) {
    match answers(source) {
        Ok(got) => panic!("{source}: answered {got:?}"),
        Err(e) => assert!(
            e.contains("arithmetic error: ") && e.contains(why),
            "{source}: {e}"
        ),
    }
}

// ProbLog evaluates `rem` as Python's `%`, which takes the divisor's sign:
// `-7 rem 2` is 1 and `-7.5 rem 2` is 0.5 (ISO's would be -1 and -1.5).
#[test]
fn rem_of_a_negative_integer_takes_the_divisors_sign() {
    assert_query("q :- X is -7 rem 2, X =:= 1.\nquery(q).", 1.0);
}

#[test]
fn rem_of_a_negative_float_takes_the_divisors_sign() {
    assert_query("q :- X is -7.5 rem 2, X > 0.\nquery(q).", 1.0);
}

// ProbLog's integers are unbounded, so `2**64` is a number it compares; an
// integer past 64 bits is refused here, never a failed literal or a
// wrapped value.
#[test]
fn an_integer_power_past_64_bits_is_refused() {
    assert_refused(
        "q :- X is 2**64, X > 0.\nquery(q).",
        "2 ** 64: an integer past 64 bits",
    );
}

#[test]
fn an_integer_sum_past_64_bits_is_refused() {
    assert_refused(
        "q :- X is 9223372036854775807 + 1, X > 0.\nquery(q).",
        "an integer past 64 bits",
    );
}

// A left shift that moves a bit out or into the sign overflows too, below
// a shift of 64; one that does not is exact.
#[test]
fn a_left_shift_past_64_bits_is_refused() {
    assert_refused(
        "q :- X is 3 << 62, X > 0.\nquery(q).",
        "3 << 62: an integer past 64 bits",
    );
    assert_query(
        "q :- X is -1 << 63, X =:= -9223372036854775807 - 1.\nquery(q).",
        1.0,
    );
    assert_query(
        "q :- X is 1 << 62, X =:= 4611686018427387904.\nquery(q).",
        1.0,
    );
}

// ProbLog stops on a division by zero ("Division by zero."), whichever
// division it is.
#[test]
fn a_division_by_zero_is_refused() {
    for e in ["1/0", "1//0", "1 mod 0", "1 rem 0", "1.0/0", "0 ** -1"] {
        assert_refused(
            &format!("q :- X is {e}, X > 0.\nquery(q)."),
            "division by zero",
        );
    }
}

// A literal that guards the division, or a rule no query reaches, keeps
// the division by zero from being made, as in ProbLog.
#[test]
fn a_division_that_proof_never_reaches_is_not_refused() {
    assert_query(
        "p(0). p(2).\nq :- p(Y), Y =\\= 0, X is 4/Y, X =:= 2.\nquery(q).",
        1.0,
    );
    assert_query("0.5::q.\np(0).\nr(X) :- p(Y), X is 1/Y.\nquery(q).", 0.5);
}

// ProbLog reads a body left to right: a guard on another variable written
// before the division keeps it from being made, though the grounder joins
// the division first. Where the guard holds, the division by zero is
// refused, also where the grounder finds the tuples of `d` by the value of
// `4/X` that the test compares with.
#[test]
fn a_division_behind_a_guard_on_another_variable_is_refused_only_past_it() {
    let source =
        "b(0). b(2). c(0). 0.5::e.\nq :- b(X), c(W), W > 0, Z is 4/X, Z > 1, e.\nquery(q).";
    assert_query(source, 0.0);
    assert_refused(
        &source.replace("c(0).", "c(0). c(1)."),
        "4 / 0: division by zero",
    );
    assert_refused(
        "d(0). d(2). r(2). 0.5::e.\nq :- r(V), d(X), V is 4/X, e.\nquery(q).",
        "4 / 0: division by zero",
    );
}

// ProbLog calls a rule only with the bindings its queries and evidence ask
// for: `p(1)` does not call `p(0)`, whose body divides by zero, and a guard
// that fails before a call keeps the call from being made. The grounder
// evaluates every binding the facts give, by levels, as a program without
// variables, or on a predicate the demand does not reach; there it must
// not refuse the program for what no query asks. A query with `X` free
// calls `p(0)`, and ProbLog stops there.
#[test]
fn a_division_by_zero_no_query_calls_is_not_refused() {
    let p = "q(0). q(1). 0.5::e.\np(X) :- q(X), Y is 1/X, e.\n";
    assert_query(&format!("{p}query(p(1))."), 0.5);
    assert_query(&format!("{p}r(X) :- p(X).\nquery(r(1))."), 0.5);
    assert_query(&format!("{p}s(1).\nr :- s(X), p(X).\nquery(r)."), 0.5);
    assert_query(&format!("{p}evidence(p(1)).\nquery(e)."), 1.0);
    assert_query(
        "0.5::e.\np(0) :- 1/0 > 0, e.\np(1) :- e.\nquery(p(1)).",
        0.5,
    );
    assert_query(
        "s(0,0). s(0,1). 0.5::e.\n\
         s(T,X) :- s(T0,X), T0 < 3, T is T0+1, Y is 1/X, e.\nquery(s(3,1)).",
        0.5,
    );
    assert_query(
        "b(0). b(1). c(0). 0.5::e.\np(X) :- b(X), Y is 1/X, e.\n\
         r :- c(W), W > 0, b(X), p(X).\nquery(r).",
        0.0,
    );
    assert_refused(&format!("{p}query(p(X))."), "1 / 0: division by zero");
    assert_refused(
        &format!("{p}r(X) :- p(X).\nquery(r(X))."),
        "1 / 0: division by zero",
    );
}

// A term bound at run time to a function tddlog does not compute (`round/1`,
// which ProbLog does) is refused, as it is where written in place; ProbLog
// stops on one it does not know either.
#[test]
fn an_unknown_function_bound_at_run_time_is_refused() {
    assert_refused(
        "q :- E = round(2.5), X is E, X > 0.\nquery(q).",
        "round/1 is not an arithmetic function",
    );
    assert_refused(
        "q :- E = foo, X is E + 1, X > 0.\nquery(q).",
        "foo/0 is not an arithmetic function",
    );
}

// ProbLog's `sign` is `1 if x > 0 else -1 if x < 0 else 0`, an integer for
// a float too, so `sign(2.5)` unifies with 1.
#[test]
fn sign_of_a_float_is_an_integer() {
    assert_query("q :- X is sign(2.5), X = 1.\nquery(q).", 1.0);
    assert_query("q :- X is sign(-0.5), X = -1.\nquery(q).", 1.0);
}

// Python compares an integer with a float exactly: past 2^53 a cast to a
// double would make two different numbers equal.
#[test]
fn an_integer_is_compared_with_a_float_exactly() {
    assert_query(
        "q :- X is 9223372036854775807 * 1.0, Y is 9223372036854775806, X =:= Y.\nquery(q).",
        0.0,
    );
    assert_query(
        "q :- X is 9007199254740993, Y is 9007199254740992.0, X > Y.\nquery(q).",
        1.0,
    );
    // Python's `min` returns the first of equal values, and these differ.
    assert_query(
        "q :- X is min(9007199254740993, 9007199254740992.0), X < 9007199254740993.\nquery(q).",
        1.0,
    );
}
