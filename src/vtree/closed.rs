//! The `closed` layout, bushy over the program's dependencies.

use crate::disjoint::find;
use crate::ground::deps::Deps;
use crate::ground::{AtomId, GroundProgram};

use super::fold::{Atop, UnitTree, stacked};
use super::forest::Forest;

/// The `closed` vtree: bushy over the program's dependencies.
///
/// Every formula tddlog stores is over facts alone, the derived atoms it
/// reads already composed away. At a vtree node over the facts `F`, a
/// formula's TDD keeps one node per class of assignments to `F` that leaves
/// the rest of the formula the same. When the atoms that read `F` also read
/// atoms decided outside `F`, a class is a whole function from those outside
/// values to the values inside, so the count is exponential in the number of
/// such functions: doubly exponential in the atoms read across the cut the
/// wrong way. When nothing inside `F` reads an atom from outside it, a class
/// is an assignment to the atoms `F` decides for its readers, and the count
/// is singly exponential in them. A right-linear vtree over the reverse of a
/// dependency order has only subtrees of the second kind, and so does this
/// one; a vtree from a tree decomposition of the undirected interaction
/// graph, or of the Clark completion, does not know the direction and has
/// subtrees of the first kind (`docs/design.md`).
///
/// The components are taken in [`super::order::by_roots`]'s order. Each is a
/// *block*: its facts not yet placed, on a right-linear spine whose
/// first-used fact is deepest, above a balanced join of the blocks its rules
/// read. A block read by a later component becomes part of that
/// component's block, so a block read by two components is absorbed by the
/// first and the second reads the first's whole block. Blocks read by one
/// component and sharing nothing are siblings, and that is the only place
/// the tree branches: on a program where every component reads the one
/// before it this is the right-linear vtree over the reverse of the
/// facts' first-use order. The blocks nothing reads, and the facts no
/// rule reads, are joined balanced at the root.
///
/// A TDD node at a join holds a pair for every combination of the two
/// sides' classes, whatever the formula above does with them. The rows of a
/// Bayesian network's table read every combination of the parents' values,
/// so the product is paid in any vtree and the join costs nothing extra;
/// that is where `closed` wins. Rules that pair the blocks' atoms up, the
/// i-th atom of one block with the i-th of the other, make an OR of
/// pairwise ANDs, exponential across the join; on the programs `closed`
/// wins no join is of that kind, and where one is, another layout wins.
///
/// Returns `None` when the program has no facts.
pub(super) fn closed_forest(gp: &GroundProgram, deps: &Deps) -> Option<(Forest, usize, String)> {
    gp.facts().next()?;
    let by_head = &deps.by_head;
    let components = super::order::by_roots(gp, by_head, deps.sccs.clone());
    let num_atoms = gp.num_atoms();
    let mut component_of = vec![usize::MAX; num_atoms];
    for (i, c) in components.iter().enumerate() {
        for &a in c {
            component_of[a as usize] = i;
        }
    }
    // Union-find over blocks. Each block is a unit of the fold ([`stacked`]):
    // its children the blocks it reads, its own facts those it places.
    let mut parent: Vec<usize> = Vec::new();
    let mut tree = UnitTree::default();
    let mut own: Vec<Vec<AtomId>> = Vec::new();
    let mut size: Vec<usize> = Vec::new();
    let mut block_of = vec![usize::MAX; num_atoms];
    let mut fresh = vec![false; num_atoms];
    let (mut joins, mut widest) = (0usize, 0usize);
    // The join whose second-largest side has the most facts, the one a
    // product of class counts is likeliest to hurt: its component's first
    // atom and the facts of each side.
    let mut largest: Option<(AtomId, Vec<usize>)> = None;
    for (ci, comp) in components.iter().enumerate() {
        let mut reads: Vec<usize> = Vec::new();
        let mut new: Vec<AtomId> = Vec::new();
        for &h in comp {
            for &ri in &by_head[h as usize] {
                for l in &gp.rules()[ri].body {
                    let a = l.atom();
                    let ai = a as usize;
                    if block_of[ai] != usize::MAX && (gp.is_fact(a) || component_of[ai] != ci) {
                        let b = find(&mut parent, block_of[ai]);
                        if !reads.contains(&b) {
                            reads.push(b);
                        }
                    } else if gp.is_fact(a) && !fresh[ai] {
                        fresh[ai] = true;
                        new.push(a);
                    }
                }
            }
        }
        if reads.is_empty() && new.is_empty() {
            continue;
        }
        let block_size = new.len() + reads.iter().map(|&r| size[r]).sum::<usize>();
        if reads.len() > 1 {
            joins += 1;
            widest = widest.max(reads.len());
            let mut sides: Vec<usize> = reads.iter().map(|&b| size[b]).collect();
            sides.sort_unstable_by(|x, y| y.cmp(x));
            if largest.as_ref().is_none_or(|(_, best)| sides[1] > best[1]) {
                largest = Some((comp[0], sides));
            }
        }
        let b = parent.len();
        parent.push(b);
        size.push(block_size);
        for &r in &reads {
            parent[r] = b;
        }
        for &a in new.iter().chain(comp.iter()) {
            block_of[a as usize] = b;
        }
        // The first-used fact deepest on the spine.
        new.reverse();
        own.push(new);
        tree.children.push(reads);
        tree.order.push(b);
    }
    // The blocks nothing reads, then each fact no rule reads as a unit of
    // its own.
    tree.roots = (0..parent.len()).filter(|&b| parent[b] == b).collect();
    let unread = tree.roots.len();
    for (a, _) in gp.facts() {
        if block_of[a as usize] == usize::MAX {
            tree.roots.push(own.len());
            tree.order.push(own.len());
            tree.children.push(Vec::new());
            own.push(vec![a]);
        }
    }
    let (forest, root) = stacked(&tree, &own, &Atop::default())?;
    let mut note = format!(
        "closed: {} components, {joins} of them joining two or more blocks (at most {widest}), \
         {unread} blocks at the root",
        components.len(),
    );
    if let Some((a, sides)) = largest {
        let sides: Vec<String> = sides.iter().map(|n| n.to_string()).collect();
        note += &format!(
            "; the largest join at {}, of blocks of {} facts",
            gp.atoms()[a as usize],
            sides.join(" + ")
        );
    }
    Some((forest, root, note))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ground::shape::nothing_to_order;
    use crate::ground::{GroundOptions, ground};
    use crate::syntax::parse_program;
    use crate::vtree::graph::facts_at_first_use;
    use crate::vtree::{Kind, Layout, build};
    use tididi::Vtree;
    use tididi::vtree::{VarId, VtreeIdx, VtreeNode};

    /// `src` ground with its derived atoms as written, each its own
    /// component (`GroundOptions::views` and `contexts` off): the shapes
    /// the layout is tested on.
    fn as_written(src: &str) -> GroundProgram {
        ground(
            &parse_program(src).expect("parses"),
            &GroundOptions {
                views: false,
                contexts: false,
                ..GroundOptions::default()
            },
        )
        .expect("grounds")
    }

    /// The right-linear vtree over the reverse of the order in which the
    /// compiler consumes the facts when it takes the components in
    /// `closed`'s order: what `closed` builds where it finds nothing to
    /// join.
    fn ordered_right_linear(gp: &GroundProgram) -> (String, Vec<AtomId>) {
        let by_head = gp.rules_by_head();
        let sccs = crate::ground::deps::derived_sccs(gp, &by_head);
        let components = crate::vtree::order::by_roots(gp, &by_head, sccs);
        let mut order = facts_at_first_use(gp, &by_head, &components);
        order.reverse();
        let vars: Vec<VarId> = (1..=order.len() as u32).map(VarId).collect();
        (
            Vtree::linear_from_order(&vars)
                .expect("nonempty order")
                .to_text(),
            order,
        )
    }

    /// `closed` branches where two parts of the program share nothing until
    /// a later rule reads both, and nowhere else.
    #[test]
    fn closed_branches_only_where_the_dependencies_do() {
        let facts_under =
            |vtree: &Vtree, order: &[AtomId], idx: VtreeIdx, gp: &GroundProgram| -> Vec<String> {
                let mut out = Vec::new();
                let mut stack = vec![idx];
                while let Some(i) = stack.pop() {
                    match vtree.node(i) {
                        VtreeNode::Leaf { var, .. } => {
                            out.push(gp.atoms()[order[var.0 as usize - 1] as usize].to_string())
                        }
                        VtreeNode::Internal { left, right, .. } => stack.extend([*left, *right]),
                    }
                }
                out.sort();
                out
            };
        // `p` and `q` read disjoint facts and `r` reads both: some node
        // joins the two, and `c`, the fact `r` introduces, sits above it.
        // Each reads two facts, so that neither is a fact under another
        // name, and `s` reads `q` alone. `t` is the one root, so the
        // components keep the grounder's order (`order::by_roots`), `r`
        // before `s`. `t`, of two rules, is asked, so that none of them is
        // a queried cube of facts, which would shape no layout.
        let src = "0.5::a. 0.5::b. 0.5::c. 0.5::d. 0.5::e. 0.5::f.
                   p :- a, d. q :- b, e. r :- p, q, c. s :- q, f.
                   t :- r. t :- s. query(t).";
        let gp = as_written(src);
        let (Layout { vtree, order, .. }, _) =
            build(&gp, &Deps::of(&gp), Kind::Closed).expect("builds");
        let join = (0..vtree.num_nodes() as u32)
            .map(VtreeIdx)
            .find(|&i| match vtree.node(i) {
                VtreeNode::Internal { left, right, .. } => {
                    let mut sides = [
                        facts_under(&vtree, &order, *left, &gp),
                        facts_under(&vtree, &order, *right, &gp),
                    ];
                    sides.sort();
                    sides == [["a", "d"], ["b", "e"]]
                }
                VtreeNode::Leaf { .. } => false,
            });
        let join = join.expect("a node joins p's facts and q's");
        let above = vtree.node(join).parent().expect("the join is not the root");
        let (left, _) = vtree.children(above);
        assert_eq!(facts_under(&vtree, &order, left, &gp), ["c"]);
        // A chain, each atom reading the one before: nothing to join, and
        // the vtree is right-linear over the components' order, leaf for leaf.
        // `r` reads `d` too, so that it is not a queried cube.
        let src = "0.5::a. 0.5::b. 0.5::c. 0.5::d.
                   p :- a. q :- p, b. r :- q, c. r :- d.
                   query(r).";
        let gp = as_written(src);
        let (
            Layout {
                vtree: closed,
                order: closed_order,
                ..
            },
            _,
        ) = build(&gp, &Deps::of(&gp), Kind::Closed).expect("builds");
        let (linear, linear_order) = ordered_right_linear(&gp);
        assert_eq!(closed.to_text(), linear);
        assert_eq!(closed_order, linear_order);
    }

    /// A closure grounded from its source is a recursive component and an
    /// atom for the sink past it, two components with nothing to order
    /// between them; two components without recursion have an order.
    #[test]
    fn a_recursive_core_leaves_nothing_to_order() {
        let components = |gp: &GroundProgram| {
            let by_head = gp.rules_by_head();
            crate::ground::deps::unit_ranks(
                gp,
                &by_head,
                &crate::ground::deps::derived_sccs(gp, &by_head),
            )
            .1
        };
        let graph = "0.5::edge(1,2). 0.6::edge(2,3). 0.7::edge(3,2). 0.8::edge(2,4).
                     path(X,Y) :- edge(X,Y).
                     path(X,Y) :- edge(X,Z), path(Z,Y).
                     query(path(1,3)). query(path(1,4)).";
        let gp = as_written(graph);
        assert_eq!(components(&gp), 2);
        assert!(nothing_to_order(&gp));
        // Undirected, each link read both ways through `conn`, which reads
        // the fact alone: the component reads the facts as `conn` atoms
        // (`simplify::alias_fact_atoms`).
        let undirected = "0.5::edge(1,2). 0.6::edge(2,3). 0.7::edge(3,1). 0.8::edge(2,4).
                          conn(X,Y) :- edge(X,Y). conn(X,Y) :- edge(Y,X).
                          path(X,Y) :- conn(X,Y).
                          path(X,Y) :- conn(X,Z), path(Z,Y).
                          query(path(1,3)). query(path(1,4)).";
        let gp = ground(
            &parse_program(undirected).expect("parses"),
            &GroundOptions::default(),
        )
        .expect("grounds");
        assert!(nothing_to_order(&gp));
        let chain = "0.5::a. 0.5::b. 0.5::c. 0.5::d.
                     x :- a, c. y :- x, b, d.
                     query(y).";
        let gp = as_written(chain);
        assert_eq!(components(&gp), 2);
        assert!(!nothing_to_order(&gp));
    }
}
