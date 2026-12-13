
use crate::GroundOptions;
use crate::ground::structure::Structure;

fn ground(source: &str) -> crate::GroundProgram {
    let program = crate::syntax::parse_program(source).expect("parses");
    let options = GroundOptions {
        views: false,
        ..GroundOptions::default()
    };
    crate::ground::ground(&program, &options).expect("grounds")
}

/// The values of a table without parents written as rules, its first a
/// fact, are one exclusive set, as written as an annotated disjunction.
#[test]
fn a_table_without_parents_written_as_rules_is_one_set() {
    let source = "0.2::b(1). 0.625::b(2) :- \\+b(1). b(3) :- \\+b(1), \\+b(2).
            0.5::c :- b(1). 0.25::c :- b(2). 0.75::c :- b(3).
            query(c).";
    let gp = ground(source);
    let sets = Structure::of(&gp).sets;
    assert!(sets.iter().any(|s| s.len() == 3), "{gp}\n{sets:?}");
}

/// The bits of a number, each read negatively by the later ones, are
/// gates their readers share and stay as read.
#[test]
fn the_bits_of_a_number_stay_as_read() {
    let source = "0.2::f3. 0.4::f2. 0.5::f1. 0.6::f11.
            b2 :- f2, \\+f3.
            b1 :- f1, \\+f3, \\+b2.
            b1 :- b2, f11, \\+f3.
            zero :- \\+f3, \\+b2, \\+b1.
            0.3::o :- zero. 0.7::o :- b1.
            query(o). query(b2).";
    let gp = ground(source);
    assert_eq!(gp.stats.unfolded, 0, "{gp}");
}
