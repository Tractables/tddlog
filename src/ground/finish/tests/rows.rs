
use super::*;
use crate::ground::structure::Structure;

#[test]
fn the_structure_after_sharing_is_the_structure_found_anew() {
    // x has a row for each of the 40 values of a, of three
    // distributions between them, so that its switches merge to six
    // facts and the others are dropped; y reads x. The rows are kept
    // apart: as classes they would be three, too few to share.
    let rows = MIN_ROWS + 8;
    let mut source = (1..=rows)
        .map(|i| format!("{}::a({i})", 1.0 / rows as f64))
        .collect::<Vec<_>>()
        .join("; ")
        + ".\n";
    for i in 1..=rows {
        let [u, v, w] = [[0.2, 0.3, 0.5], [0.1, 0.6, 0.3], [0.4, 0.4, 0.2]][i % 3];
        source += &format!("{u}::x(u); {v}::x(v); {w}::x(w) :- a({i}).\n");
    }
    source += "0.2::y :- x(u). 0.7::y :- x(v). query(y). query(x(u)).";
    let program = crate::syntax::parse_program(&source).expect("parses");
    let gp = crate::ground::ground(
        &program,
        &crate::GroundOptions {
            classes: false,
            ..crate::GroundOptions::default()
        },
    )
    .expect("grounds");
    let facts = gp.facts().count();
    assert!(
        facts < 2 * rows,
        "{facts} facts: the switches of x were not shared"
    );
    let kept = gp
        .kept_structure()
        .expect("the grounder keeps the structure");
    assert!(
        **kept == Structure::of(&gp),
        "the structure kept is not the structure found anew"
    );
}
