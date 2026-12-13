
use super::*;
use crate::ground::{GroundOptions, ground};
use crate::syntax::parse_program;

fn program(source: &str) -> GroundProgram {
    let options = GroundOptions {
        views: false,
        ..GroundOptions::default()
    };
    ground(&parse_program(source).unwrap(), &options).unwrap()
}

/// A decision list of six steps, `g_k :- g_{k-1}, \+h_k. g_k :- c_k.`,
/// becomes a tree whose end reads the chain's start and the
/// compositions.
#[test]
fn a_decision_list_becomes_a_tree() {
    let mut source = String::from(
        "0.5::f0. 0.4::f1. 0.3::f2. 0.2::f3. 0.6::f4. 0.7::f5. 0.8::f6.\ng0 :- f0, f1.\n",
    );
    for k in 1..=6 {
        source += &format!(
            "g{k} :- g{}, \\+f{}.\ng{k} :- f{}, f{}.\n",
            k - 1,
            k % 7,
            (k + 2) % 7,
            (k + 4) % 7
        );
    }
    source += "query(g6).\n";
    let mut gp = program(&source);
    assert_eq!(balance(&mut gp), 1, "{gp}");
    let text = gp.to_string();
    assert!(text.contains("g6 :- g0,"), "{text}");
    assert!(!text.contains("g3 :-"), "{text}");
}

/// An atom read twice is no step, nor is a chain shorter than
/// `MIN_STEPS`.
#[test]
fn short_chains_and_shared_atoms_stay() {
    let mut gp = program(
        "0.5::f0. 0.4::f1. g0 :- f0. g1 :- g0, f1. g2 :- g1, \\+f0. g3 :- g2. g3 :- f1. query(g3).",
    );
    assert_eq!(balance(&mut gp), 0);
    let mut gp = program(
        "0.5::f0. 0.4::f1. g0 :- f0. g1 :- g0, f1. g2 :- g1, \\+f0. g3 :- g2, f0. g4 :- g3, f1. g5 :- g4, \\+f1. query(g5). query(g2).",
    );
    assert_eq!(
        balance(&mut gp),
        0,
        "g2 is named, which leaves chains of two and three steps"
    );
}
