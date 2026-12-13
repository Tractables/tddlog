
use super::*;
use crate::ground::{engine, normalize};

/// The table path's output for `source` where it is table-shaped, with
/// the generic grounder's, which must be the same.
fn both(source: &str) -> Option<(GroundProgram, GroundProgram)> {
    let program = crate::syntax::parse_program(source).expect("parses");
    let rows = ground_rows(&program)?;
    let norm = normalize::normalize(&program, Default::default()).expect("normalizes");
    Some((
        engine::ground_normalized(&norm, None).expect("grounds"),
        rows,
    ))
}

fn assert_same(what: &str, generic: &GroundProgram, rows: &GroundProgram) {
    assert_eq!(generic.atoms(), rows.atoms(), "{what}: atoms");
    assert_eq!(generic.kinds(), rows.kinds(), "{what}: kinds");
    assert_eq!(generic.rules(), rows.rules(), "{what}: rules");
    assert_eq!(generic.queries, rows.queries, "{what}: queries");
    assert_eq!(generic.evidence, rows.evidence, "{what}: evidence");
    assert!(rows.encoding.is_empty() && rows.stats.from_bound_end.is_empty());
}

fn table_shaped(source: &str) {
    let (generic, rows) = both(source).expect("table-shaped");
    assert_same(source, &generic, &rows);
}

fn not_table_shaped(source: &str) {
    assert!(both(source).is_none(), "{source}");
}

#[test]
fn rows_ground_as_the_grounder_grounds_them() {
    // Parents after their children in the program, a row of one value
    // with its rest to none, a value of probability one, a value that
    // takes no mass, deterministic rows (one twice), a value repeated
    // in a row, integer values.
    table_shaped(
        "0.3::c(1); 0.7::c(2) :- a(x), b(t).
             0.5::c(1) :- a(y), b(t).
             1.0::c(2); 0.0::c(1) :- a(x), b(f).
             0.2::c(1); 0.2::c(1); 0.6::c(2) :- a(y), b(f).
             0.6::b(t); 0.4::b(f).
             0.4::a(x); 0.6::a(y).
             d(yes) :- c(1). d(no) :- c(2). d(no) :- c(2).
             query(d(yes)). query(\\+c(1)). evidence(b(t)). evidence(a(y), false).",
    );
}

#[test]
fn impossible_parents_and_queries_ground_alike() {
    // b(z) has no row and e no table, so rows that read them make
    // nothing, not even their switches; queries and evidence
    // on atoms that do not exist or are of no table.
    table_shaped(
        "0.6::b(x); 0.4::b(y).
             0.1::c(p); 0.9::c(q) :- b(x).
             0.2::c(p); 0.8::c(q) :- b(z).
             0.5::c(p); 0.5::c(q) :- e(w).
             0.3::f(1); 0.7::f(2) :- c(p), b(y).
             query(c(p)). query(c(r)). query(g(1)). query(h). evidence(f(2), true).",
    );
}

#[test]
fn atoms_of_other_arities_ground_alike() {
    // Facts of no argument, a predicate of two, and a name with two
    // arities.
    table_shaped(
        "0.5::a. 0.4::a(1).
             0.3::b(t, 1) :- a. 0.6::b(t, 1); 0.4::b(f, 2) :- a(1).
             w :- b(t, 1), a. 0.2::w :- b(f, 2).
             query(w). query(b(f, 2)). evidence(a).",
    );
}

#[test]
fn names_written_apart_ground_as_names_shared() {
    // The parser shares one text among the atoms that spell a name; a
    // program whose atoms each have a text of their own grounds alike.
    let source =
        "0.6::b(x); 0.4::b(y).\n0.1::c(p); 0.9::c(q) :- b(x).\nd :- c(p), b(y).\nquery(d).\n";
    let shared = crate::syntax::parse_program(source).expect("parses");
    let mut apart = shared.clone();
    for clause in &mut apart.clauses {
        let atoms = clause
            .heads
            .iter_mut()
            .map(|h| &mut h.atom)
            .chain(clause.body.iter_mut().map(|l| match l {
                Literal::Pos(a) | Literal::Neg(a) => a,
                _ => unreachable!("a row's body is atoms"),
            }));
        for a in atoms {
            a.name = crate::syntax::Name::from(&*a.name);
        }
    }
    let same_text = |p: &Program| {
        let Literal::Pos(read) = &p.clauses[1].body[0] else {
            unreachable!("b(x)")
        };
        std::sync::Arc::ptr_eq(&p.clauses[0].heads[0].atom.name, &read.name)
    };
    assert!(same_text(&shared) && !same_text(&apart));
    assert_same(
        source,
        &ground_rows(&shared).expect("table-shaped"),
        &ground_rows(&apart).expect("table-shaped"),
    );
}

#[test]
fn every_table_shaped_example_grounds_alike() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/examples");
    let mut seen = 0;
    for entry in std::fs::read_dir(dir).expect("examples") {
        let path = entry.expect("an entry").path();
        // chain.pl takes arguments, with which tests/it/examples.rs
        // runs it.
        if path.extension().is_none_or(|e| e != "pl") || path.ends_with("chain.pl") {
            continue;
        }
        let source = std::fs::read_to_string(&path).expect("reads");
        if let Some((generic, rows)) = both(&source) {
            assert_same(&path.display().to_string(), &generic, &rows);
            seen += 1;
        }
    }
    assert!(seen >= 5, "only {seen} table-shaped examples");
}

#[test]
fn other_shapes_are_left_to_the_grounder() {
    // A negated body literal, a variable, two predicates in one head, a
    // cycle, a body disjunction, a query pattern.
    not_table_shaped("0.5::a(x); 0.5::a(y). 0.3::b(t) :- \\+a(x).");
    not_table_shaped("0.5::a(X) :- b(X). b(1).");
    not_table_shaped("0.5::a(x); 0.5::b(y).");
    not_table_shaped("0.5::a(x) :- b(t). 0.5::b(t) :- a(x).");
    not_table_shaped("0.5::a(x). 0.5::a(y). 0.3::b(t) :- a(x) ; a(y).");
    not_table_shaped("0.5::a(x); 0.5::a(y). query(a(_)).");
    // Probabilities past one are the grounder's to report.
    not_table_shaped("0.6::a(x); 0.6::a(y).");
}
