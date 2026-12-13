
use super::{AtomId, GLit, Graph, Pruner, Sweep, SweepStats, WORDS};
use GLit::{Neg, Pos};

/// A cone the steps cannot pay for stays unencoded, so that a call
/// after the steps grow, as the pruner grows them with each gate it
/// builds, encodes it in full: the cone had kept the solver variables
/// it was numbered with, which the solver never had, and the next cone
/// was numbered over them.
#[test]
fn a_cone_the_steps_cannot_pay_for_stays_unencoded() {
    let mut g = Graph::new(WORDS);
    let (x, y, z) = (g.input(), g.input(), g.input());
    let xy = g.and(x, y);
    let a = g.and(xy, z);
    let yz = g.and(y, z);
    let b = g.and(x, yz);
    let mut sweep = Sweep::new(&g, 0);
    let (mut budget, mut stats) = (1, SweepStats::default());
    assert_eq!(sweep.window.encode(&g, a, &mut budget, &mut stats), None);
    sweep.budget = 1 << 20;
    assert_eq!(sweep.prove(&mut g, a, b, false, true), Some(true));
    let c = g.and(x, y);
    assert_eq!(sweep.prove(&mut g, a, c, false, true), Some(false));
}

/// Grounding level by level, a gate is proved over the cones of its
/// level and the level before: facts f 0, g 1, h 2; x 3 = f and g at
/// level 0; y 4 = x and f at level 1, x over the level before, merged
/// into x. At level 3, z 5 = (x and h) or (not x and h) is h whatever x
/// is, and merged into h, x an input there; w 6 = x and f is x only
/// through x's cone, two levels back, and stays.
#[test]
fn a_level_proves_over_its_cones_and_the_level_before() {
    let mut p = Pruner::new();
    let none = |_: AtomId| None;
    p.level(0);
    assert_eq!(p.gate(3, &[&[Pos(0), Pos(1)]], &none), None);
    p.level(1);
    assert_eq!(p.gate(4, &[&[Pos(3), Pos(0)]], &none), None);
    assert_eq!(p.lit[4], p.lit[3]);
    p.level(2);
    p.level(3);
    p.gate(5, &[&[Pos(3), Pos(2)], &[Neg(3), Pos(2)]], &none);
    assert_eq!(p.lit[5], p.lit[2]);
    p.gate(6, &[&[Pos(3), Pos(0)]], &none);
    assert_ne!(p.lit[6], p.lit[3]);
    assert_eq!(p.stats().proved, 2);
}
