//! A dynamic vtree changes how the formulas are represented, never what they
//! are: every example program answers the same with a search at every step
//! of its compile as on the vtree the search starts from, which
//! `tests/it/examples.rs` checks against ProbLog.

use super::*;
use crate::ground::deps::Deps;
use crate::ground::{GroundOptions, ground};
use crate::query::{QueryResult, query_probabilities};
use crate::syntax::parse_program;
use crate::vtree::{self, Kind};

fn answers(
    gp: &GroundProgram,
    formulation: Formulation,
    first_pairs: Option<usize>,
) -> (Option<Vec<QueryResult>>, Option<SearchStats>) {
    let deps = Deps::of(gp);
    let (vtree::Layout { vtree, order, .. }, _) =
        vtree::build(gp, &deps, Kind::Dynamic).expect("builds");
    vtree.context().run(|engine| {
        let backend = TddBackend::new(engine, vtree.clone());
        let var_of = fact_variables(gp, &order);
        let mut compilation =
            Compilation::new(gp, &deps, var_of, formulation, &backend, Projection::Off)
                .expect("maps every fact");
        if let Some(first) = first_pairs {
            compilation = compilation.dynamic(first);
        }
        compilation.run(gp, &backend, true).expect("compiles");
        let mut compiled = compilation.finish(&backend).expect("finishes");
        let (results, _) = query_probabilities(gp, &backend, &mut compiled).expect("answers");
        (results, compiled.stats.search)
    })
}

#[test]
fn every_example_answers_the_same_on_a_vtree_searched_at_every_step() {
    let mut kept = 0;
    for entry in std::fs::read_dir("examples").expect("the examples directory") {
        let path = entry.expect("an entry").path();
        // unsound.pl has no answer to compare; tests/it/examples.rs checks that
        // it is refused. chain.pl takes arguments, with which
        // tests/it/examples.rs runs it.
        if path.extension().is_none_or(|e| e != "pl")
            || path.ends_with("unsound.pl")
            || path.ends_with("chain.pl")
        {
            continue;
        }
        let program =
            parse_program(&std::fs::read_to_string(&path).expect("reads")).expect("parses");
        let gp = ground(&program, &GroundOptions::default()).expect("grounds");
        for formulation in [Formulation::Dual, Formulation::Primal] {
            let (fixed, none) = answers(&gp, formulation, None);
            assert!(
                none.is_none(),
                "{path:?}: a static compile reports no search"
            );
            let (moved, search) = answers(&gp, formulation, Some(0));
            kept += search
                .expect("a dynamic compile reports its search")
                .accepts;
            let (fixed, moved) = (
                fixed.expect("evidence possible"),
                moved.expect("evidence possible"),
            );
            assert_eq!(fixed.len(), moved.len());
            for (f, m) in fixed.iter().zip(&moved) {
                assert_eq!((&f.atom, f.positive), (&m.atom, m.positive), "{path:?}");
                assert!(
                    (f.probability - m.probability).abs() < 1e-9,
                    "{path:?} {formulation:?} {}: {} against {}",
                    f.atom,
                    f.probability,
                    m.probability
                );
            }
        }
    }
    assert!(kept > 0, "no example kept a move");
}

/// A dynamic compile keeps each stored formula's search size rather than
/// reading it again: the convergence tests and the searches' seeds read the
/// kept sizes, which the compile checks in tests against the formulas. Some
/// formulas live on projections of the home, where the search size also
/// counts the home's nodes they have no level at; the largest final formula
/// is counted in the pairs it holds.
#[test]
fn kept_sizes_are_the_formulas_sizes() {
    let mut projected = 0;
    for entry in std::fs::read_dir("examples").expect("the examples directory") {
        let name = entry.expect("an entry").path();
        if name.extension().is_none_or(|e| e != "pl")
            || name.ends_with("unsound.pl")
            || name.ends_with("chain.pl")
        {
            continue;
        }
        let program =
            parse_program(&std::fs::read_to_string(&name).expect("reads")).expect("parses");
        let gp = ground(&program, &GroundOptions::default()).expect("grounds");
        let deps = Deps::of(&gp);
        let (vtree::Layout { vtree, order, .. }, _) =
            vtree::build(&gp, &deps, Kind::Dynamic).expect("builds");
        for formulation in [Formulation::Dual, Formulation::Primal] {
            vtree.context().run(|engine| {
                let backend = TddBackend::new(engine, vtree.clone());
                let var_of = fact_variables(&gp, &order);
                let mut compilation =
                    Compilation::new(&gp, &deps, var_of, formulation, &backend, Projection::Off)
                        .expect("maps every fact")
                        .dynamic(0);
                compilation.run(&gp, &backend, true).expect("compiles");
                let compiled = compilation.finish(&backend).expect("finishes");
                let formulas: Vec<_> = compiled.formulas.iter().flatten().collect();
                projected += formulas
                    .iter()
                    .filter(|f| backend.search_size(f) > f.pair_count())
                    .count();
                let largest = formulas.iter().map(|f| f.pair_count()).max();
                assert_eq!(
                    compiled.stats.final_max_pairs,
                    largest.unwrap_or(0),
                    "{name:?}"
                );
            });
        }
    }
    assert!(projected > 0, "no formula on a projection carries pairs");
}
