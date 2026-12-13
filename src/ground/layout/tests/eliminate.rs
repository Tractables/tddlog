
use super::*;
use crate::ground::{GroundOptions, ground};
use crate::syntax::parse_program;
use crate::{Kind, Options, Strategy};

fn grounded(src: &str) -> GroundProgram {
    ground(
        &parse_program(src).expect("parses"),
        &GroundOptions::default(),
    )
    .expect("grounds")
}

fn answers(src: &str, kind: Kind) -> Vec<f64> {
    let run = crate::solve::run_source(src, &Options::with(Strategy::Trial(kind))).expect("runs");
    run.results
        .expect("consistent evidence")
        .iter()
        .map(|r| r.probability)
        .collect()
}

fn recursive(gp: &GroundProgram) -> bool {
    let by_head = gp.rules_by_head();
    deps::derived_sccs(gp, &by_head)
        .iter()
        .any(|c| deps::is_cyclic(gp, &by_head, c))
}

/// Paths from 1 over a cycle between 2 and 3, by hand: 1 reaches 2
/// directly or through 3, `1 - (1 - 0.5)(1 - 0.2 · 0.3) = 0.53`, and 3
/// directly or through 2, `1 - (1 - 0.2)(1 - 0.5 · 0.4) = 0.36`.
#[test]
fn a_cycle_written_without_recursion_answers_by_hand() {
    let src = "0.5::e(1,2). 0.4::e(2,3). 0.3::e(3,2). 0.2::e(1,3).
                   p(X,Y) :- e(X,Y). p(X,Y) :- e(X,Z), p(Z,Y).
                   query(p(1,2)). query(p(1,3)).";
    let mut gp = grounded(src);
    assert!(recursive(&gp));
    assert_eq!(linear_recursion(&mut gp), 1);
    assert!(!recursive(&gp));
    for (got, want) in answers(src, Kind::Closed).into_iter().zip([0.53, 0.36]) {
        assert!((got - want).abs() < 1e-12, "{got} against {want}");
    }
}

/// Each label's atom holds where its name says: `'$via'(I, J, K)` in
/// exactly the worlds where a path leads from `I`'s node (1, the
/// source, for `true`) to `J`'s with every inner node among the first
/// `K` eliminated. Checked in every world of examples/cycle_graph.pl,
/// whose atoms are `path(1, Y)`.
#[test]
fn a_label_holds_where_its_name_says() {
    let src = "0.6::edge(1,2). 0.5::edge(2,3). 0.7::edge(3,1). 0.4::edge(3,4).
            0.8::edge(4,5). 0.3::edge(5,3). 0.6::edge(5,6). 0.5::edge(6,4). 0.4::edge(2,6).
            0.3::edge(6,1). 0.5::edge(4,7). 0.6::edge(7,2). 0.4::edge(7,5). 0.7::edge(1,5).
            path(X,Y) :- edge(X,Y). path(X,Y) :- edge(X,Z), path(Z,Y).
            query(path(1,2)). query(path(1,3)). query(path(1,4)). query(path(1,5)).
            query(path(1,6)). query(path(1,7)).";
    let mut gp = grounded(src);
    assert_eq!(linear_recursion(&mut gp), 1);
    let int = |t: &Term| match t {
        Term::Int(n) => *n,
        t => panic!("{t:?} is not a node"),
    };
    // `path(1, Y)` as its node Y.
    let node = |t: &Term| match t.as_compound() {
        Some((name, [_, y])) if &**name == "path" => int(y),
        _ => panic!("{t:?} is not an atom of the component"),
    };
    let [order] = &gp.stats.eliminated[..] else {
        panic!("one component")
    };
    let order: Vec<i64> = order.iter().map(|a| node(&a.as_term())).collect();
    let edges: Vec<(AtomId, i64, i64)> = gp
        .facts()
        .map(|(a, _)| {
            let args = &gp.atoms()[a as usize].args;
            (a, int(&args[0]), int(&args[1]))
        })
        .collect();
    let labels: Vec<(AtomId, Option<i64>, i64, usize)> = (0..gp.num_atoms())
        .filter(|&a| &*gp.atoms()[a].name == LABEL_NAME)
        .map(|a| {
            let [from, to, k] = &gp.atoms()[a].args[..] else {
                panic!("three arguments")
            };
            let from = (*from != Term::Const("true".into())).then(|| node(from));
            (a as AtomId, from, node(to), int(k) as usize)
        })
        .collect();
    assert!(labels.len() > 1, "{gp}");
    assert!(gp.rules().iter().all(|r| !r.pairs));
    for world in 0..1u32 << edges.len() {
        let mut holds = vec![false; gp.num_atoms()];
        for (i, &(a, ..)) in edges.iter().enumerate() {
            holds[a as usize] = (world >> i) & 1 == 1;
        }
        // The least model, the program being acyclic and positive.
        let mut changed = true;
        while changed {
            changed = false;
            for r in gp.rules() {
                if !holds[r.head as usize] && r.body.iter().all(|l| holds[l.atom() as usize]) {
                    holds[r.head as usize] = true;
                    changed = true;
                }
            }
        }
        for &(a, from, to, k) in &labels {
            // The nodes reached from `from` through the first k eliminated.
            let mut reached = vec![from.unwrap_or(1)];
            let mut at = 0;
            let mut path = false;
            while at < reached.len() {
                let u = reached[at];
                at += 1;
                for &(e, x, y) in &edges {
                    if x == u && holds[e as usize] {
                        path |= y == to;
                        if order[..k].contains(&y) && !reached.contains(&y) {
                            reached.push(y);
                        }
                    }
                }
            }
            assert_eq!(
                holds[a as usize],
                path,
                "{} in world {world:b}",
                gp.atoms()[a as usize]
            );
        }
    }
}

/// Programs whose recursion is linear, written without it under
/// `closed`, answer as their recursive selves under `dynamic` and the
/// families layouts: cycles through several atoms, a rule that passes
/// truth on unconditionally, a step that negates an atom below the
/// component, evidence on an atom of the component, a component read
/// by a rule above it, and two components, one above the other.
#[test]
fn linear_recursion_written_without_it_answers_as_before() {
    let sources = [
        "0.6::edge(1,2). 0.5::edge(2,3). 0.7::edge(3,1). 0.4::edge(3,4). 0.8::edge(4,5).
             0.3::edge(5,3). 0.6::edge(5,6). 0.5::edge(6,4). 0.4::edge(2,6). 0.3::edge(6,1).
             path(X,Y) :- edge(X,Y). path(X,Y) :- edge(X,Z), path(Z,Y).
             query(path(1,4)). query(path(1,6)). query(path(2,1)).",
        "0.3::stress(X) :- person(X). 0.2::influences(X,Y) :- person(X), person(Y).
             0.4::calm(X) :- person(X).
             person(p1). person(p2). person(p3). person(p4).
             friend(p1,p2). friend(p2,p1). friend(p2,p3). friend(p3,p4). friend(p4,p2).
             smokes(X) :- stress(X), \\+calm(X).
             smokes(X) :- friend(X,Y), influences(Y,X), smokes(Y).
             smokes(X) :- friend(X,Y), smokes(Y), calm(Y).
             0.6::cough(X) :- smokes(X).
             evidence(smokes(p3), true).
             query(smokes(p1)). query(smokes(p4)). query(cough(p2)).",
        "0.5::a. 0.4::b. 0.3::c. 0.6::d. 0.7::f.
             x :- a. x :- y. y :- x, b. y :- z. z :- y, c. z :- d.
             u :- z, f. u :- v. v :- u. v :- x, \\+f.
             query(x). query(z). query(u). query(v).",
    ];
    for src in sources {
        let mut gp = grounded(src);
        assert!(linear_recursion(&mut gp) > 0, "{src}");
        assert!(!recursive(&gp), "{src}");
        // `families:0` compiles the recursive program.
        let recursive = answers(src, Kind::Families { search: false });
        for strategy in [Kind::Closed, Kind::Dynamic] {
            for (got, want) in answers(src, strategy).iter().zip(&recursive) {
                assert!(
                    (got - want).abs() < 1e-9,
                    "{strategy}: {got} against {want} on {src}"
                );
            }
        }
    }
}

/// A component that reads its own atoms twice in one rule is not linear,
/// and stays as it is. (The chain rule alone the grounder writes linear
/// first; an edge between the two reads keeps it from doing so.)
#[test]
fn a_doubly_recursive_component_is_left_alone() {
    let mut gp = grounded(
        "0.5::e(1,2). 0.4::e(2,3). 0.3::e(3,1).
             p(X,Y) :- e(X,Y). p(X,Y) :- p(X,Z), e(Z,W), p(W,Y).
             query(p(1,3)).",
    );
    let before = gp.to_string();
    assert_eq!(linear_recursion(&mut gp), 0);
    assert_eq!(gp.to_string(), before);
}
