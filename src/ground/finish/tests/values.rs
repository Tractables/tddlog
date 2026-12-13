
use crate::GroundOptions;

/// What the pass writes it leaves as it is: a program written over its
/// values, simplified again as the conditioning on guards finishes it
/// again, holds no variable as bits.
#[test]
fn a_variable_written_over_its_values_is_not_written_again() {
    let source = crate::syntax::dice::read(
        "let B = discrete(0.2, 0.3, 0.5) in
             let C = if (B == int(2, 0)) then (discrete(0.1, 0.6, 0.3))
                 else (if (B == int(2, 1)) then (discrete(0.4, 0.4, 0.2))
                 else (discrete(0.7, 0.2, 0.1))) in
             (C == int(2, 0), C == int(2, 1))",
    )
    .expect("reads");
    let program = crate::syntax::parse_program(&source).expect("parses");
    let mut gp = crate::ground::ground(&program, &GroundOptions::default()).expect("grounds");
    assert!(gp.stats.values > 0, "{gp}");
    assert_eq!(super::bits_as_values(&mut gp), 0, "{gp}");
}

/// The first step a list misses is the first a binary search for each
/// step in turn misses, on lists with repeats, gaps and long tails.
#[test]
fn the_first_missing_step_is_the_searches_first_miss() {
    let lists: Vec<Vec<u32>> = vec![
        vec![],
        vec![3],
        vec![1, 1, 2, 3, 3, 3, 7, 9, 9],
        (0..200).collect(),
        (0..200).filter(|x| x % 7 != 5).collect(),
        (0..400).map(|x| x / 2).collect(),
    ];
    let steps: Vec<Vec<u32>> = vec![
        vec![],
        vec![3],
        vec![1, 2, 3, 9],
        vec![1, 2, 4],
        (0..200).collect(),
        (0..200).step_by(3).collect(),
        vec![0, 150, 199],
        vec![5, 12, 19],
    ];
    for list in &lists {
        for steps in &steps {
            let searched = steps
                .iter()
                .position(|r| list.binary_search(r).is_err())
                .unwrap_or(steps.len());
            assert_eq!(
                super::first_missing(steps, list),
                searched,
                "{steps:?} in {list:?}"
            );
        }
    }
}
