
use std::sync::Arc;

use super::*;
use crate::ground::front::table_route::ground_rows;
use crate::syntax::{Term, parse_program};

/// The program `source` rewritten, as text, and how many tables were.
/// The rewritten program is table-shaped, and its grounding is the one
/// the shape made from `source`'s gives ([`TableProgram::rewritten`]).
fn rewritten(source: &str) -> Option<(String, usize)> {
    let program = parse_program(source).unwrap();
    let (p, n) = rewritten_alike(&program)?;
    Some((p.to_string(), n))
}

/// `program` rewritten, and how many tables were, where its shape
/// rewritten grounds as the program rewritten does.
fn rewritten_alike(program: &Program) -> Option<(Program, usize)> {
    let shape = TableProgram::of(program)?;
    let NoisyOrs {
        written,
        count: n,
        evidence,
    } = rewrite(&shape, &shape.evaluation_order()?, program)?;
    // The program written out: each table taken at its first clause,
    // the clauses numbered in order, observing what `rewrite` says.
    let mut clauses = Vec::new();
    let mut done = vec![false; written.len()];
    for clause in &program.clauses {
        let t = shape
            .predicate_of(&clause.heads[0].atom)
            .expect("a clause heads a table");
        match &written[t] {
            None => clauses.push(clause.clone()),
            Some(w) if !std::mem::replace(&mut done[t], true) => {
                clauses.extend(w.iter().map(|(c, _)| c.clone()))
            }
            Some(_) => {}
        }
    }
    for (g, clause) in clauses.iter_mut().enumerate() {
        clause.group = g as u32;
    }
    let p = Program {
        clauses,
        query_rules: Vec::new(),
        queries: program.queries.clone(),
        evidence: evidence.clone().unwrap_or_else(|| program.evidence.clone()),
        interleaved: Vec::new(),
        unknown_fails: program.unknown_fails,
        aggregate: program.aggregate,
        collect: program.collect,
    };
    let rows =
        ground_rows(&p).unwrap_or_else(|| panic!("the rewritten program is table-shaped:\n{p}"));
    let shape = shape.rewritten(program, &written);
    let order = shape.evaluation_order().expect("no cycle");
    let mut gp = shape.ground(program, &order);
    if let Some(evidence) = &evidence {
        observe(&mut gp, evidence);
    }
    assert_eq!(gp.atoms(), rows.atoms(), "atoms of\n{p}");
    assert_eq!(gp.kinds(), rows.kinds(), "kinds of\n{p}");
    assert_eq!(gp.rules(), rows.rules(), "rules of\n{p}");
    assert_eq!(gp.queries, rows.queries, "queries of\n{p}");
    assert_eq!(gp.evidence, rows.evidence, "evidence of\n{p}");
    Some((p, n))
}

#[test]
fn a_chain_of_noisy_ors_is_one_rule_per_cause() {
    // Two causes, a two-parent noisy-or of them (0.6 and 0.5 inhibit,
    // no leak) and a link that adds a third cause (0.5 inhibits) with a
    // leak of 0.1: as the UAI or_chain networks are read.
    let source = "\
0.9::d1(v_0); 0.1::d1(v_1).
0.8::d2(v_0); 0.2::d2(v_1).
0.7::d3(v_0); 0.3::d3(v_1).
x(v_0) :- d1(v_0), d2(v_0).
0.5::x(v_0); 0.5::x(v_1) :- d1(v_0), d2(v_1).
0.6::x(v_0); 0.4::x(v_1) :- d1(v_1), d2(v_0).
0.3::x(v_0); 0.7::x(v_1) :- d1(v_1), d2(v_1).
0.9::f(v_0); 0.1::f(v_1) :- d3(v_0), x(v_0).
f(v_1) :- d3(v_0), x(v_1).
0.45::f(v_0); 0.55::f(v_1) :- d3(v_1), x(v_0).
f(v_1) :- d3(v_1), x(v_1).
evidence(f(v_1)).
";
    let (text, n) = rewritten(source).expect("rewritten");
    assert_eq!(n, 5);
    let want = "\
0.1::d1(v_1).
0.2::d2(v_1).
0.3::d3(v_1).
0.4::x(v_1) :- d1(v_1).
0.5::x(v_1) :- d2(v_1).
0.1::f(v_1).
0.5::f(v_1) :- d3(v_1).
f(v_1) :- x(v_1).
evidence(f(v_1),true).
";
    assert_eq!(text, want);
}

#[test]
fn a_value_read_asked_or_observed_stays() {
    let table = "\
0.9::d(v_0); 0.1::d(v_1).
0.7::x(v_0); 0.3::x(v_1) :- d(v_0).
0.2::x(v_0); 0.8::x(v_1) :- d(v_1).
";
    // Asked at both values: x keeps its table, and d is read at both
    // values.
    assert_eq!(
        rewritten(&format!("{table}query(x(v_0)).\nquery(x(v_1)).\n")),
        None
    );
    // Read at both values by a table that is no noisy-or (an xor), and
    // so the parents of each.
    let xor = "\
0.5::y(v_0); 0.5::y(v_1).
z(v_0) :- x(v_0), y(v_0).
z(v_1) :- x(v_0), y(v_1).
z(v_1) :- x(v_1), y(v_0).
z(v_0) :- x(v_1), y(v_1).
query(z(v_1)).
";
    assert_eq!(rewritten(&format!("{table}{xor}")), None);
    // Read at both values only by tables that no query or observation
    // depends on, which the relevance cut drops: written as without
    // them, which stay as written.
    let unasked = xor.replace("query(z(v_1)).\n", "");
    let (text, n) = rewritten(&format!("{table}{unasked}query(x(v_1)).\n")).expect("rewritten");
    assert_eq!(n, 2);
    assert_eq!(
        text,
        format!(
            "0.1::d(v_1).\n0.3::x(v_1).\n0.7142857142857142::x(v_1) :- d(v_1).\n{unasked}query(x(v_1)).\n"
        )
    );
    // Asked at one value: written as its noisy-or, with d a fact.
    let (text, n) = rewritten(&format!("{table}query(x(v_1)).\n")).expect("rewritten");
    assert_eq!(n, 2);
    assert_eq!(
        text,
        "0.1::d(v_1).\n0.3::x(v_1).\n0.7142857142857142::x(v_1) :- d(v_1).\nquery(x(v_1)).\n"
    );
}

#[test]
fn an_observation_of_the_absent_value_is_one_of_the_present_value_negated() {
    // x observed at v_0, its absent value, at both values, or at v_1
    // false: written as its noisy-or, observed at v_1 false, as a
    // diagnosis program observes a finding absent.
    let table = "\
0.9::d(v_0); 0.1::d(v_1).
0.7::x(v_0); 0.3::x(v_1) :- d(v_0).
0.2::x(v_0); 0.8::x(v_1) :- d(v_1).
";
    let written = "0.1::d(v_1).\n0.3::x(v_1).\n0.7142857142857142::x(v_1) :- d(v_1).\n";
    for evidence in [
        "evidence(x(v_0)).\n",
        "evidence(x(v_0)).\nevidence(x(v_1),false).\n",
        "evidence(x(v_1),false).\n",
    ] {
        let (text, n) = rewritten(&format!("{table}{evidence}query(d(v_1)).\n"))
            .unwrap_or_else(|| panic!("{evidence}: rewritten"));
        assert_eq!(n, 2, "{evidence}");
        assert!(
            text.starts_with(written) && text.contains("evidence(x(v_1),false).\n"),
            "{evidence}: {text}"
        );
    }
}

#[test]
fn an_observed_table_whose_parent_stays_stays() {
    // y, a noisy-or of d and e, and z, a noisy-or of e, are observed
    // present, and d is asked at both values. Written as a noisy-or, y
    // would read d at one value while d stays a table: y stays, e, which
    // y then reads at both values, stays, and z with it.
    let tables = "\
0.9::d(v_0); 0.1::d(v_1).
0.8::e(v_0); 0.2::e(v_1).
y(v_0) :- d(v_0), e(v_0).
0.5::y(v_0); 0.5::y(v_1) :- d(v_0), e(v_1).
0.4::y(v_0); 0.6::y(v_1) :- d(v_1), e(v_0).
0.2::y(v_0); 0.8::y(v_1) :- d(v_1), e(v_1).
0.7::z(v_0); 0.3::z(v_1) :- e(v_0).
0.1::z(v_0); 0.9::z(v_1) :- e(v_1).
";
    let observed = "evidence(y(v_1)).\nevidence(z(v_1)).\n";
    assert_eq!(
        rewritten(&format!(
            "{tables}{observed}query(d(v_0)).\nquery(d(v_1)).\n"
        )),
        None
    );
    // Asked at one value, d is written as a fact, and the four tables
    // are written.
    assert_eq!(
        rewritten(&format!("{tables}{observed}query(d(v_1)).\n")).map(|(_, n)| n),
        Some(4)
    );
    // Not observed, y is written over d, which stays, and so are e, z
    // and w, which reads y's value and is observed.
    let read = "\
0.6::w(v_0); 0.4::w(v_1) :- y(v_0).
0.1::w(v_0); 0.9::w(v_1) :- y(v_1).
evidence(w(v_1)).
evidence(z(v_1)).
query(d(v_0)).
query(d(v_1)).
";
    let (text, n) = rewritten(&format!("{tables}{read}")).expect("rewritten");
    assert_eq!(n, 4, "{text}");
    assert!(
        text.contains("0.6::y(v_1) :- d(v_1).\n") && text.contains("0.9::d(v_0); 0.1::d(v_1).\n"),
        "{text}"
    );
    // Observed absent, w is under its observation, and so is y, which
    // it reads: y reads d, which stays, and stays a table; w, whose
    // parent stays, stays too, and e and z with them.
    let absent = read.replace("evidence(w(v_1)).", "evidence(w(v_0)).");
    assert_eq!(rewritten(&format!("{tables}{absent}")), None);
}

/// `program` with each name held anew, shared with no other atom.
fn held_apart(program: &Program) -> Program {
    let apart = |a: &Atom| Atom {
        name: Arc::from(&*a.name),
        args: a
            .args
            .iter()
            .map(|t| {
                if let Term::Const(c) = t {
                    Term::Const(Arc::from(&**c))
                } else {
                    t.clone()
                }
            })
            .collect(),
    };
    let mut p = program.clone();
    for c in &mut p.clauses {
        for h in &mut c.heads {
            h.atom = apart(&h.atom);
        }
        for l in &mut c.body {
            if let Literal::Pos(a) | Literal::Neg(a) = l {
                *a = apart(a);
            }
        }
    }
    for (a, _) in p.queries.iter_mut().chain(&mut p.evidence) {
        *a = apart(a);
    }
    p
}

#[test]
fn values_are_told_by_their_text_where_names_are_not_shared() {
    // A value is told by its names, by address first ([`value_of`]),
    // as the parser holds one name per text; with every name held
    // anew, by their text, to the same tables written.
    let source = "\
0.5::a(v_0); 0.5::a(v_1).
0.25::b(v_0); 0.75::b(v_1).
x(v_0) :- a(v_0), b(v_0).
x(v_0) :- a(v_0), b(v_1).
x(v_0) :- a(v_1), b(v_0).
x(v_1) :- a(v_1), b(v_1).
0.6::c(v_0); 0.4::c(v_1) :- x(v_0).
0.3::c(v_0); 0.7::c(v_1) :- x(v_1).
evidence(c(v_0)).
";
    let program = parse_program(source).unwrap();
    let (p, n) = rewritten_alike(&program).expect("rewritten");
    let (q, m) = rewritten_alike(&held_apart(&program)).expect("rewritten with its names apart");
    assert_eq!(n, 4);
    assert_eq!((q.to_string(), m), (p.to_string(), n));
}

#[test]
fn an_and_is_an_or_of_its_absent_values() {
    // a ∧ b written as a table: its value v_0 holds where either parent
    // is v_0, and v_1 is the absent value where only v_0 is read.
    let source = "\
0.5::a(v_0); 0.5::a(v_1).
0.25::b(v_0); 0.75::b(v_1).
x(v_0) :- a(v_0), b(v_0).
x(v_0) :- a(v_0), b(v_1).
x(v_0) :- a(v_1), b(v_0).
x(v_1) :- a(v_1), b(v_1).
evidence(x(v_0)).
";
    let (text, n) = rewritten(source).expect("rewritten");
    assert_eq!(n, 3);
    assert_eq!(
        text,
        "0.5::a(v_0).\n0.25::b(v_0).\nx(v_0) :- a(v_0).\nx(v_0) :- b(v_0).\nevidence(x(v_0),true).\n"
    );
}

#[test]
fn a_table_that_is_no_noisy_or_or_no_partition_stays() {
    // 0.3 is not 0.5 · 0.4: no noisy-or with either absent value, and
    // its parents are read at both values.
    let source = "\
0.5::a(v_0); 0.5::a(v_1).
0.5::b(v_0); 0.5::b(v_1).
x(v_0) :- a(v_0), b(v_0).
0.5::x(v_0); 0.5::x(v_1) :- a(v_0), b(v_1).
0.4::x(v_0); 0.6::x(v_1) :- a(v_1), b(v_0).
0.3::x(v_0); 0.7::x(v_1) :- a(v_1), b(v_1).
evidence(x(v_1)).
";
    assert_eq!(rewritten(source), None);
    // A table of one value is no table of two: a is read at v_0 alone.
    let one = "\
0.5::a(v_0); 0.5::a(v_1).
x(v_0) :- a(v_0).
evidence(x(v_0)).
";
    assert_eq!(
        rewritten(one),
        Some((
            "0.5::a(v_0).\nx(v_0) :- a(v_0).\nevidence(x(v_0),true).\n".to_string(),
            1
        ))
    );
    // A row missing or twice: the rows do not partition the parent's
    // values, and x stays as written; a, read at v_0 alone, is a fact.
    let twice = "\
0.5::a(v_0); 0.5::a(v_1).
0.5::x(v_0); 0.5::x(v_1) :- a(v_0).
0.5::x(v_0); 0.5::x(v_1) :- a(v_0).
evidence(x(v_1)).
";
    let kept = "0.5::x(v_0); 0.5::x(v_1) :- a(v_0).\n";
    let want = format!("0.5::a(v_0).\n{kept}{kept}evidence(x(v_1),true).\n");
    assert_eq!(rewritten(twice), Some((want, 1)));
    // A program with variables is no table.
    assert_eq!(rewritten("0.5::p(X) :- q(X).\nq(1).\nquery(p(1)).\n"), None);
}

#[test]
fn the_shape_rewritten_numbers_as_the_program_rewritten() {
    // x's clauses apart in the program, read before its parents' own,
    // the first at e, which x written as a noisy-or leaves out (its q is
    // one), and d. The program written meets d before e, and z, between
    // x's clauses, before e's: its predicates are numbered w, x, d, z,
    // e, against w, x, e, d, z, and evaluated d, x, w, z, e, against
    // e, d, x, w, z.
    let source = "\
w(v_0) :- x(v_0).
0.3::w(v_0); 0.7::w(v_1) :- x(v_1).
x(v_0) :- e(v_0), d(v_0).
0.5::x(v_0); 0.5::x(v_1) :- e(v_0), d(v_1).
0.2::z(v_0); 0.8::z(v_1) :- d(v_0).
x(v_0) :- e(v_1), d(v_0).
0.5::x(v_0); 0.5::x(v_1) :- e(v_1), d(v_1).
0.4::z(v_0); 0.6::z(v_1) :- d(v_1).
0.9::d(v_0); 0.1::d(v_1).
0.5::e(v_0); 0.5::e(v_1).
query(w(v_1)).
query(z(v_0)).
query(z(v_1)).
evidence(e(v_1)).
";
    let (text, n) = rewritten(source).expect("rewritten");
    assert_eq!(n, 3);
    let want = "\
0.7::w(v_1) :- x(v_1).
0.5::x(v_1) :- d(v_1).
0.2::z(v_0); 0.8::z(v_1) :- d(v_0).
0.4::z(v_0); 0.6::z(v_1) :- d(v_1).
0.9::d(v_0); 0.1::d(v_1).
0.5::e(v_1).
evidence(e(v_1),true).
query(w(v_1)).
query(z(v_0)).
query(z(v_1)).
";
    assert_eq!(text, want);
}
