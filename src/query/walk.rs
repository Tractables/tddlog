//! The evidence walk.
//!
//! Evidence formula: the conjunction of the observed atoms' formulas (or
//! negations). Each factor is put at the lowest node of the vtree holding
//! its variables, and the vtree is walked bottom up: a node conjoins what
//! its children built with the factors put there. A conjunction of the
//! factors in any other order has, at a node, factors that read variables
//! decided outside it without the factors deciding them, and a diagram of
//! it tells apart assignments the whole conjunction would rule out.
//!
//! The factors at one node, the children's results among them, are
//! conjoined pairwise as a balanced tree. A chain of thousands of
//! conjunctions (a naive Bayes classifier observes one atom per feature,
//! and every one of them is at the root when its cone is the program)
//! touches the growing conjunction once per atom, so it costs the square
//! of the evidence size; the tree touches each level's total once. `and`
//! does not minimize its output, so every result is reduced (the schedule
//! is in `EvidenceWalk::run`).
//!
//! The walk is itself a chain where the vtree is one: on a right-linear
//! vtree each step conjoins a factor of a few pairs into a large result,
//! which is the square of the evidence again. So a node whose items
//! other than the largest (its own factors, the other child's result,
//! what the children put off) total under 1/PUT_OFF_BELOW of the
//! largest's charge passes the largest up with the others put off. The
//! first node where that fails conjoins each child's put-off factors
//! among themselves and into the child's result, then takes the walk's
//! step; the root always does. A traversal of a large result then waits
//! until the factors put off reach a thirty-second of it, and each of
//! their pairs pays for at most thirty-two of its pairs. Putting off more
//! conjoins factors of different nodes without what lies between them,
//! and their products grow.
//!
//! Where the walk sums out what no later join reads (`super::sum_out`), a
//! factor put off holds its variables until it meets the result, so no
//! subtree over them is finished and none is summed: the result keeps
//! what it would have summed, and its pairs multiply with each factor that
//! meets it. Putting nothing off there loses where a factor joined at its
//! node brings in variables that a factor higher up also reads, which put
//! off the two would have met first (1aie of the UAI 2022 PR set under
//! `families:0`, 29 s with put-offs against 230 s without). So a summing
//! walk puts items off, and the query phase starts it over once,
//! putting nothing off, where it is refused memory or outgrows an index
//! (`crate::evaluation::Evaluation::run`): on the PR proteins under
//! `families:0` at 29.59 GB, 1cxy, 1fas, 1nkd and 1svy were refused near
//! the end of the walk with put-offs, and answer without (the root
//! formulas of 2rta, 1vfy and 1a7w held 4.85e9, 2.79e9 and 586 M pairs
//! with put-offs, 274 M, 203 M and 34 M without).
//!
//! A join also walks every level of the scope it is built on, the union
//! of its operands', whatever their pairs: a factor of a few pairs joined
//! into a result over hundreds of variables pays for all of them. The
//! test charges the largest item [`LEVEL_PAIRS`] pairs per node of its
//! scope's vtree on top of its own pairs. A spine of nodes, each with a
//! small factor beside the result coming up, then puts the factors off
//! and joins them among themselves before they meet the result, where
//! each met it at its own node. A summing walk drops the variables a join
//! summed out from its result's scope (`SumOut::collapse`), and the test
//! charges such a result two nodes for each dropped variable, the nodes
//! the variable had. Charged at its smaller scope, a result passes up
//! less, and factors that put off would meet among themselves first are
//! joined into it at their own nodes.
//!
//! A summing walk also passes a node's largest up where its parent's step
//! sums out every variable a step at the node would leave open (rule P).
//! A variable is summed at the highest node whose own factors read it, so
//! a result made at the node keeps the variables under it that a factor
//! above reads, whatever the order of its joins. Where the parent's own
//! factors are the last to read all of them, that result is a step of the
//! parent's sum taken in one order, the node's subtree first; passed up,
//! the parent's factors meet the node's put-off ones in a batch, and its
//! last join sums them out without the result ever held (DBN_11: a node
//! whose step made 31.0 M pairs on 76 variables, all summed at the root;
//! passed, the walk's largest formula holds 76 992 pairs, the batch joins
//! given up as below). Where one variable stays open past the parent, a
//! result over it is made further up in any case, and the pair test
//! decides. The counts are taken once, when the observations are placed
//! (`open_counts`).
//!
//! The test reads a summing join's result at the pairs it has before the
//! full pass that `finish_join` runs on it ([`SETTLE_NODES`]), not after.
//! The pass merges the nodes above the regions the join made, and a walk
//! without it, which minimizes only on the schedule, reads up to 28 times
//! more pairs at the same node (1svy: a result of 106 291 pairs before the
//! pass and 4 037 after, which without the pass held 114 579). Read after
//! the pass, queen5_5_3's 24 089-pair result (51 925 without the pass) met
//! the factors its node put off before they summed among themselves and
//! made 14.9 M pairs, where passed up to the root it met their product in
//! the count. A smallest-first step orders its items by the same reading:
//! the plan that set the step aside read it, and ordered after the pass
//! the step joined DBN_11's operands one at a time into a result that grew
//! to 31.0 M pairs.
//!
//! The factors a child put off are conjoined among themselves, a batch,
//! and their product meets the child's result, the batch's target. A node
//! that takes its step puts its own factors off into the batch of the
//! child it sets aside, as one more group, as a node that passes its
//! largest up puts its other items off: its own factors read variables
//! below it as much as put-off factors do. Factors that read variables the
//! target ties together then meet without the formula that ties them, and
//! their product can grow with each of them (several readers of one
//! variable, with the rows of their tables apart; data points observed
//! bit by bit, which read a shared number's lower bits that the target
//! decides). Each join of a batch is tried capped at the larger of
//! [`DEFER_GROWTH`] times its operands' pairs, the floor any capped join
//! has, and what the put-off test charges the target. Given up, the batch
//! would put each of the join's operands into the target instead, a join
//! that walks the target; a join of the batch that makes no more than
//! that costs no more than the join it saves. A batch whose joins stay
//! within their caps is finished however large its product: where the
//! target does not decide the factors, each of them put into the target
//! grows it, the chain the balanced tree avoids. Past the cap the batch
//! is given up: what its joins still to come would have read goes
//! into the target one at a time, and what they make is what their
//! product with the target would have been. The chain takes the operands
//! small beside the target first, by pairs per variable, then the others,
//! and those that share few variables with the target last
//! (`chain_order`): joined while the chain is the target's size, a small
//! operand costs little, and one apart from the target multiplies the
//! chain. The cap reads the pairs a conjunction stores in flight, which pass it before the result
//! would where every level is written out; a result whose levels hold
//! pairs as their description can finish past the cap, and gives its batch
//! up after the join instead (`EvidenceWalk::finish_join`).
//!
//! Where the walk sums out, a join past its cap gives up that join, not
//! its batch (rule J): the cap compares one join with the target-side
//! joins it saves and says nothing of the others. Its two operands, or its
//! result where it was made past the cap, leave the batch; the join that
//! read its result reads its other operand, and the batch's other joins go
//! on under their caps. Where the batch has joins to come and the given-up
//! join's floor, [`DEFER_GROWTH`] times the pairs it gives up, is at or
//! above the target's pairs, the target takes them at once, with the made
//! items of the join that was to read the product, smallest first, into a
//! new slot that this join reads in the target's place and the batch's
//! caps and full plans read as its target. Operands that large grow the
//! target, and caps that read the target as it was give the batch's next
//! joins up too (pedigree42: a join of 1 587 and 372 265 pairs beside a
//! target of 380 829; left for the reader, the batch's next join, capped
//! at the target, was given up as well, its 209 846-pair operand took the
//! chain to 3.2 M pairs, and the chain's last join, summing it with the
//! 372 265 pairs, took more than half the walk; taken at once, the
//! batch's product was made whole, 1.34 M pairs, and met the 1.17 M-pair
//! target last, 0.19 of the instructions).
//! Otherwise the target takes them at the reader, with the batch's product
//! and the other items of that join, one at a time, smallest first and
//! uncapped (`EvidenceWalk::give_up_join`): at a node's step its own small
//! items come before the operands (pedigree25: a 339-pair item joined last
//! behind two of 37 K and 39 K pairs made 3.2 M pairs, and first 2.5 M then
//! 183 K; operands of 1 709 and 4 887 pairs beside a target of 68 672,
//! taken at once, made 5.36 M pairs, where the batch's product of 1 414
//! pairs joined the target first). Given up whole, DBN_11's root batch
//! put each of its factors into the target, which carried the open
//! variables through the chain to 31 M pairs; with only its join past the
//! cap given up, the batch goes on to 45 536 pairs, and the last join sums
//! everything.
//!
//! Where the batch given up is the largest child's, which the node sets
//! aside to meet its other items smallest first, those items are conjoined
//! first, and their product goes into the target before the batch's
//! operands: the chain is the node's last joins, and at the root the walk's.
//!
//! A result that meets a target is minimized in full off the schedule
//! (see `EvidenceWalk::run`) where that costs less than the join it
//! precedes: the last result of a given-up batch's chain, which stands for
//! the batch's product with the target, and a batch's product that holds
//! fewer pairs than its target. Each join's result is only pruned where
//! the schedule's full plans do not fall, and the twins left multiply in
//! the join with the target and in every join after it
//! (normal_mixture_theta under auto's `closed`: a batch's product pruned
//! to 475 745 pairs where the same factors' product came to 37 188, and
//! the target's join 17.8 M pairs against 5.5 M; clickGraph_w14: a
//! chain's 2.94 M pairs pruned against 1.04 M minimized, and the root's
//! last join 47.9 M pairs instead of 12.4 M). A full minimization costs as
//! much as its result is large, and a product larger than its target is
//! minimized on the schedule, as any join's result is (GeNI's weather_h400
//! under `program`: a root product of 202 M pairs, its target 23 M,
//! minimized in full to 200 pairs fewer for 143 M work units, 7% of the
//! walk).
//!
//! The batch conjoins its factors in groups. A node that passes its largest
//! item up puts off its children's put-off factors in their groups and its
//! other items as one more, and a group merges into the one before it while
//! it holds at least as many pairs, as a binary counter carries: the groups
//! hold fewer pairs from first to last. Each group is conjoined as a
//! balanced tree over its list, the rounds of all of them planned together,
//! round by round, and the groups' products meet two smallest first. A
//! balanced tree over the whole list pairs factors put off at nodes far
//! apart in the walk, of pairs far apart. The groups and the chain at the
//! end of a node's step make the walk's work vary less with the put-off
//! test's constants.
//!
//! The vtree's top can be a chain, a node whose one child is a leaf over
//! a node whose one child is a leaf, and so on (`decision`'s layout puts
//! the decisions all the parts read there, Alea.jl's means). Factors put
//! off on the chain read its leaves beside the parts below it, and the
//! nodes they were put off at are the chain's, one per leaf they reach up
//! to: a group per node holds the factors of one leaf, of every part. A
//! batch whose factors read the chain's leaves is therefore grouped by
//! part, where they read two parts or more: a factor's part is the lowest
//! node holding what it reads off the chain, and parts one above the other
//! are one, the higher; a group per part in the order the parts first
//! come, the factors that read only the chain one group, each in the order
//! the factors were put off. Factors of two parts share no variable off
//! the chain, they agree only through its leaves, and their product holds
//! every pair of what each keeps apart there; the factors of one part
//! meet first. altermu2 observes, bit by bit, each data point's draw plus
//! the means' sum, and the bits of different data points met first: at 15
//! bits the root's batch, given up, went into the target as products of
//! bits of several data points, and its third join made 2.2 G pairs (11.4
//! M minimized) where grouped by data point the walk's largest formula
//! holds 10.5 M. Where the factors off the chain lie in one part, grouping
//! only sets the factors on the chain apart from the others, and there is
//! no product of parts to avoid: a right-linear vtree is a chain but for
//! its last leaf, the one part, and a chain of one leaf over a tree that
//! factors read across (Roulette's networks, genes5 under `decision`) has
//! its parts one inside the other. Grouped there all the same, the
//! batches' products changed for nothing (GeNI's router_16 1.92x and
//! weather_n16 1.94x as long, and multimodal_w11's `closed` refused
//! memory at its root; `EvidenceWalk::by_part`).
//!
//! Each factor starts on its own scope and a pair is brought together on
//! the union of the two, which is the smallest vtree that can hold their
//! conjunction. Putting every factor on the union of all of them first
//! would pay the whole fact set at every leaf of the tree, which is the
//! cost the compiler just avoided.
//!
//! A node's last join below the root, of two operands of [`DEFER_FROM`]
//! pairs or more each, is tried with its result capped at
//! [`DEFER_GROWTH`] times their pairs. Past the cap the join waits: its
//! operands stay in their slots, and the walk goes on with the cap for
//! its result's size, which the result would exceed. Where the walk's
//! last join reads a waiting result with an operand smaller than both of
//! its own, that operand goes into the larger of the two first and their
//! product meets the smaller (pedigree6_10's root joins a few thousand
//! pairs with two operands whose product is tens of millions).
//! Anywhere else a waiting join is done before its result is read, and
//! before a node plans with its size other than to pass it up or set it
//! aside at the root, so that the walk decides as it would have on the
//! result. The cap keeps the attempt cheap where a join grows little, and
//! [`DEFER_FROM`] keeps small joins from waiting for nothing.
//!
//! A join stopped at its cap has its operands minimized in full first
//! (`EvidenceWalk::settle_operands`): a result is only pruned off the full
//! plan's schedule, and the twins a prune leaves multiply in the product
//! the cap measures. A node's last join is then tried again if that freed
//! a pair; a batch's join gives its batch up as before, on the smaller
//! operands. The last join's result, tried again or waiting, is minimized
//! in full when it is made: a summing walk's operands come from the full
//! pass already, so the minimization frees nothing and the join waits, and
//! its result was then only pruned (1qt9: the root's main, 23.0 M pairs
//! pruned, 11.8 M minimized).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};

use tididi::limits::{StopAt, StopRules};
use tididi::vtree::{VarId, VtreeIdx};
use tididi::{OperationError, Tdd};

use super::sum_out::SumOut;
use super::{Formula, QuerySizes, Scopes};
use crate::ground::AtomId;
use crate::tp::backend::{FullSchedule, Part};
use crate::tp::{
    CompileError, Compiled, NegationSource, Reduce, ScopeTable, TddBackend, VtreeScope,
};

/// The evidence phase puts a node's smaller items off while they total under
/// 1/PUT_OFF_BELOW of its largest (see the module doc).
const PUT_OFF_BELOW: usize = 32;

/// The pairs the put-off test charges a node's largest item per node of its
/// scope's vtree, which every join with it walks (see the module
/// documentation).
const LEVEL_PAIRS: usize = 8;

/// Where the last full minimization freed nothing, one due on a result over
/// this many times the result the last one was due on is a prune instead
/// (see `EvidenceWalk::run`).
const FULL_GROWTH: usize = 16;

/// A summing join's result is minimized in full before the walk keeps it
/// where it holds at most `SETTLE_NODES` nodes or over `SETTLE_GROWTH`
/// times its operands' pairs; any other waits for the full plan. On
/// pedigree51, with every such result minimized, 23 G of the walk's 34 G
/// work units went to the twelve results over 1 M pairs that grew less
/// than 8 times their operands, which it shrank by 2% at the median and 52%
/// at most; the six over 64 times their operands it shrank by 13% to 74%
/// for 1 G units, and queen5_5_3's one, 19 M pairs, by 22%.
const SETTLE_NODES: usize = 1 << 20;
const SETTLE_GROWTH: usize = 16;

/// The pairs each operand of a node's last join reaches for the join to be
/// tried capped, and the cap, a multiple of their pairs (see the module
/// documentation).
const DEFER_FROM: usize = 40_000;
const DEFER_GROWTH: u64 = 4;

/// A given-up batch's operand of which fewer than 1/APART_BELOW of the
/// variables are its target's joins the target after the others
/// ([`chain_order`]). Between the 1/16 that two of
/// several_readers_of_one_variable's operands share and the 1/8 that the
/// one sharing least does of noisyor240_360's.
const APART_BELOW: usize = 10;

/// A given-up batch's operand with at most 1/SMALL_BELOW of its target's
/// pairs joins the target before the others ([`chain_order`]). Under
/// the 1/112 of noisyor240_360's largest operand and over the 1/29 of
/// several_readers_of_one_variable's smallest.
const SMALL_BELOW: usize = 64;

/// The most variables the factors a node conjoins among themselves may hold
/// for their joins to share the scope over all of them (see
/// [`EvidenceWalk::shared_scope`]).
const SHARED_UP_TO: usize = 16;

/// A conjunction the walk has planned: of two slots into a third; of
/// several, whose two smallest are joined first when they all exist, then
/// the two smallest of what is left, into the last slot; or of a target
/// that takes the other items one at a time, smallest first, the chain of
/// a batch join given up (`EvidenceWalk::give_up_join`).
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
enum Join {
    Two(usize, usize, usize),
    Smallest(Vec<usize>, usize),
    Chain(usize, Vec<usize>, usize),
}

impl Join {
    /// The slot the join fills.
    fn out(&self) -> usize {
        match self {
            Join::Two(_, _, out) | Join::Smallest(_, out) | Join::Chain(_, _, out) => *out,
        }
    }

    /// The join's operands.
    fn arity(&self) -> usize {
        match self {
            Join::Two(..) => 2,
            Join::Smallest(items, _) => items.len(),
            Join::Chain(_, items, _) => items.len() + 1,
        }
    }

    /// Whether `slot` is one of the join's operands.
    fn reads(&self, slot: usize) -> bool {
        match self {
            Join::Two(a, b, _) => *a == slot || *b == slot,
            Join::Smallest(items, _) => items.contains(&slot),
            Join::Chain(target, items, _) => *target == slot || items.contains(&slot),
        }
    }

    /// The join reads `to` where it read `from`.
    fn rename(&mut self, from: usize, to: usize) {
        let swap = |slot: &mut usize| {
            if *slot == from {
                *slot = to;
            }
        };
        match self {
            Join::Two(a, b, _) => {
                swap(a);
                swap(b);
            }
            Join::Smallest(items, _) => items.iter_mut().for_each(swap),
            Join::Chain(target, items, _) => {
                swap(target);
                items.iter_mut().for_each(swap);
            }
        }
    }
}

/// A join's scope, or the operands' scopes where it is their union and no
/// live scope holds it. A join that happens leaves its result on that union
/// (`Scopes::union_of_result`), and the union built before it would be built
/// twice per join (rl_diamond_100000: 1.5 G instructions of 36.8 G); only a
/// cap refusal reads it before.
enum JoinScope {
    Built(VtreeScope),
    Union(VtreeScope, VtreeScope),
}

/// A join's result kept across a stop, whether its scope is still to be
/// narrowed (`SumOut::collapse`), and whether it was reduced since: the
/// walk resumes from it rather than joining again, as the join spent its
/// operands. A capped join of a batch keeps the batch and its cap
/// (`EvidenceWalk::finish_join`).
struct PendingFormula {
    formula: Formula,
    collapse: bool,
    reduced: bool,
    capped: Option<(usize, u64)>,
}

/// A child's put-off factors conjoined among themselves into `product`,
/// which a later join of the node conjoins with `target`, the child's
/// result (see the module documentation).
struct Batch {
    target: usize,
    product: usize,
}

/// What a node built: its result, and where it passed that up, the factors
/// it put off, in the order they were put off, their pairs, and their
/// groups.
struct Built {
    main: usize,
    put_off: VecDeque<usize>,
    put_off_size: usize,
    groups: Vec<Group>,
}

/// A run of `len` put-off factors of `pairs` pairs in all, which a batch
/// conjoins among themselves before the other runs' products (see the
/// module documentation).
#[derive(Clone, Copy)]
struct Group {
    len: usize,
    pairs: usize,
}

/// Appends `group` to `groups`, the last merging into the one before it
/// while it holds as many pairs, as a binary counter carries: the groups
/// hold fewer pairs from first to last, each fewer than the one before.
fn push_group(groups: &mut Vec<Group>, group: Group) {
    if group.len == 0 {
        return;
    }
    groups.push(group);
    while let [.., before, last] = groups[..]
        && last.pairs >= before.pairs
    {
        groups.pop();
        let before = groups.last_mut().unwrap();
        before.len += last.len;
        before.pairs += last.pairs;
    }
}

/// `front` followed by `back`, the shorter moved into the longer. A
/// put-off list passes up a chain of nodes and gains a few factors at
/// each; copied whole at each node, it cost the square of its length:
/// two thirds of the run on Roulette's diamond at a million steps.
fn concat(mut front: VecDeque<usize>, mut back: VecDeque<usize>) -> VecDeque<usize> {
    if front.len() >= back.len() {
        front.append(&mut back);
        front
    } else {
        while let Some(f) = front.pop_back() {
            back.push_front(f);
        }
        back
    }
}

/// Per variable of `tree`, whether it is a leaf of its top chain: from the
/// root down, while a node has a leaf child, that leaf, and on into the
/// other child; and whether the chain ends over a node that is not a leaf.
fn top_chain(tree: &tididi::Vtree) -> (Vec<bool>, bool) {
    let mut chain = vec![false; tree.num_vars() as usize + 1];
    let mut n = tree.root();
    while !tree.node(n).is_leaf() {
        let (l, r) = tree.children(n);
        let (leaf, rest) = match (tree.node(l).is_leaf(), tree.node(r).is_leaf()) {
            (true, _) => (l, r),
            (false, true) => (r, l),
            (false, false) => return (chain, true),
        };
        chain[tree.leaf_var(leaf).0 as usize] = true;
        n = rest;
    }
    (chain, false)
}

/// Where a given-up batch's operand goes in its chain ([`chain_order`]),
/// in a walk that sums nothing out.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    /// With at most 1/[`SMALL_BELOW`] of the target's pairs.
    Small,
    Other,
    /// With fewer than 1/[`APART_BELOW`] of its variables the target's.
    Apart,
}

/// An operand's place, pairs and the variables of its scope.
struct Width {
    place: Place,
    pairs: usize,
    vars: usize,
}

/// Sorts a given-up batch's `operands`, which go into its target one at a
/// time: the small ones first, by pairs per variable, fewest first,
/// keeping the order of ties, then the others, then those apart from the
/// target, each in their order. `width` is `None` on the global scope,
/// which goes last. The chain's cost is its intermediates' pairs, and a
/// small operand joined while the chain is the target's size
/// costs little; of those, one near a cube of its variables barely grows
/// the chain and one of many pairs per variable can multiply it
/// (noisyor240_360 under `--vtree td`: of a 56 000-pair target's 27
/// operands, 22 at about 2 pairs per variable and four at 4 to 8 that grow
/// it 3 to 25 times each; in the batch's order the chain took the 22 at
/// 4.7 M pairs, for 193 M work units against 110 M). An operand apart from
/// the target is not constrained by it and multiplies the chain until the
/// operands that tie the two are in (several_readers_of_one_variable with
/// the rows apart: two sharing 0 of 43 and 3 of 50 variables with a
/// 4 344-pair target, third and fourth, grew the chain to 1.2 M pairs and
/// the next join to 76 M). The others keep the batch's order: there, all
/// by pairs per variable made 148 M pairs, where the widest operand, 16 of
/// whose 27 variables are the target's, shrinks the chain from 17 M to
/// 0.25 M; and the operands apart from the target, by pairs per variable,
/// cost rl_caesar_2000 2.4 times its instructions.
fn chain_order(operands: &mut [usize], width: impl Fn(usize) -> Option<Width>) {
    operands.sort_by(|&a, &b| match (width(a), width(b)) {
        (Some(x), Some(y)) => x.place.cmp(&y.place).then_with(|| {
            if x.place != Place::Small {
                return std::cmp::Ordering::Equal;
            }
            (x.pairs as u128 * y.vars.max(1) as u128)
                .cmp(&(y.pairs as u128 * x.vars.max(1) as u128))
        }),
        (x, y) => x.is_none().cmp(&y.is_none()),
    });
}

/// The union of `x` and `y`, ascending lists of distinct variables, into
/// `vars`, which the walk keeps between joins: it makes one per join, tens
/// of thousands of them on the small formulas of a large network.
fn merge(vars: &mut Vec<VarId>, x: &[VarId], y: &[VarId]) {
    vars.clear();
    let (mut i, mut j) = (0, 0);
    while i < x.len() && j < y.len() {
        match x[i].cmp(&y[j]) {
            std::cmp::Ordering::Less => {
                vars.push(x[i]);
                i += 1;
            }
            std::cmp::Ordering::Greater => {
                vars.push(y[j]);
                j += 1;
            }
            std::cmp::Ordering::Equal => {
                vars.push(x[i]);
                i += 1;
                j += 1;
            }
        }
    }
    vars.extend_from_slice(&x[i..]);
    vars.extend_from_slice(&y[j..]);
}

/// Of a vtree node's variables, those a factor above the node reads, which
/// a result made at the node keeps (`open`), and among them those that no
/// factor above the node's parent reads (`closed_above`), which the
/// parent's step sums out (rule P in the module documentation).
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Open {
    open: u32,
    closed_above: u32,
}

/// [`Open`] per node of `tree` (by index), for factors at the nodes of
/// `at` reading the variables given beside each, with `spans` the nodes'
/// pre-order spans. A variable is summed at the highest node whose factors
/// read it, its top: it is open at the nodes from its leaf up to the top,
/// the top left out, and closed above at the top's child on that path.
fn open_counts<'a>(
    tree: &tididi::Vtree,
    spans: &[(u32, u32)],
    at: impl IntoIterator<Item = (usize, &'a [VarId])>,
) -> Vec<Open> {
    let mut top: FxHashMap<VarId, usize> = FxHashMap::default();
    for (node, vars) in at {
        for &v in vars {
            let t = top.entry(v).or_insert(node);
            if spans[node].0 < spans[*t].0 {
                *t = node;
            }
        }
    }
    // Each open variable adds one at its leaf and takes one at its top, so
    // that a node's sum over its subtree counts the variables open there.
    let mut open = vec![0i64; tree.num_nodes()];
    let mut closed_above = vec![0u32; tree.num_nodes()];
    for (&v, &t) in &top {
        let Some(leaf) = tree.leaf_of(v) else {
            continue;
        };
        if leaf.idx() == t {
            continue;
        }
        open[leaf.idx()] += 1;
        open[t] -= 1;
        let (l, r) = tree.children(VtreeIdx(t as u32));
        let (from, to) = spans[l.idx()];
        let under_l = (from..=to).contains(&spans[leaf.idx()].0);
        closed_above[if under_l { l } else { r }.idx()] += 1;
    }
    for t in tree.bottomup() {
        if !tree.node(t).is_leaf() {
            let (l, r) = tree.children(t);
            open[t.idx()] += open[l.idx()] + open[r.idx()];
        }
    }
    open.into_iter()
        .zip(closed_above)
        .map(|(open, closed_above)| Open {
            open: u32::try_from(open).expect("a count of variables"),
            closed_above,
        })
        .collect()
}

/// The bottom-up evidence walk, with diagram operands in slots.
/// Planning a node cannot stop; executing its conjunction queue can. A
/// successful conjunction replaces its two operands, so checkpoints retain
/// the frontier of the walk rather than its entire computation history.
/// Each step takes room for the slots and joins it can make before it
/// changes anything ([`EvidenceWalk::room`]), so that the allocator's
/// refusal stops the walk where it can resume.
pub(super) struct EvidenceWalk {
    observed: Vec<(AtomId, bool)>,
    next_observed: usize,
    /// The stored formulas of observed atoms taken from the compile, by
    /// the place in `observed` of the read that consumes each
    /// ([`EvidenceWalk::take_last_reads`]).
    taken: FxHashMap<usize, Tdd>,
    /// Whether each read in `observed` is its atom's last that needs the
    /// stored formula ([`EvidenceWalk::mark_last_reads`]).
    last_reads: Vec<bool>,
    /// The observations put at each vtree node, and what each node built,
    /// until its parent plans: held by node, as only the nodes with an
    /// observation or a frontier of the walk have any.
    at: FxHashMap<usize, Vec<usize>>,
    built: FxHashMap<usize, Built>,
    nodes: Vec<VtreeIdx>,
    next_node: usize,
    /// Boxed, so that a slot emptied by its join, which the walk never
    /// reuses, holds a pointer rather than a formula's room.
    slots: Vec<Option<Box<Formula>>>,
    /// The pairs of each slot's formula as it was put there, or of a
    /// waiting join's cap. A count walks every node of the diagram, and a
    /// slot's is read when its join finishes and again when its vtree node
    /// plans the next joins.
    slot_pairs: Vec<usize>,
    joins: VecDeque<Join>,
    /// The slots a node below the root fills with its last join.
    last_joins: FxHashSet<usize>,
    /// The slots whose join waits, and the slots of its two operands.
    waiting: FxHashMap<usize, (usize, usize)>,
    /// The variables of the scope a planned join builds its result on, by
    /// the join's slot, where its factors share one.
    shared: FxHashMap<usize, Arc<[VarId]>>,
    /// The batches of put-off factors, and the batch each of their planned
    /// joins is in, by the join's slot.
    batches: Vec<Batch>,
    batch_of: FxHashMap<usize, usize>,
    union: Vec<VarId>,
    /// The leaves of the vtree's top chain, by variable, whether it ends
    /// over a node that is not a leaf, and the pre-order spans of the vtree's
    /// nodes, made where a batch first has two parts to tell apart (module
    /// documentation; `EvidenceWalk::by_part`).
    chain: Vec<bool>,
    over_subtree: bool,
    spans: Vec<(u32, u32)>,
    /// When a node's last join is tried capped, and the cap ([`DEFER_FROM`],
    /// [`DEFER_GROWTH`]).
    pub(super) defer_from: usize,
    pub(super) defer_growth: u64,
    pending: Option<PendingFormula>,
    /// A batch whose capped join made more pairs than its cap, to be given
    /// up before the next join (`EvidenceWalk::finish_join`).
    give_up: Option<usize>,
    /// When a join's result is minimized in full rather than pruned.
    full: FullSchedule,
    /// Whether the last full minimization freed a pair, and the pairs of
    /// the result the last one due was due on ([`FULL_GROWTH`]).
    full_freed: bool,
    full_due_on: usize,
    /// The slots whose results are minimized in full off the schedule: the
    /// last results of given-up batches' chains (`None`), and the batches'
    /// products where they hold fewer pairs than their target's slot
    /// (`Some(target)`; see the module documentation).
    in_full: FxHashMap<usize, Option<usize>>,
    /// Among `in_full`'s, the summing joins' results that only
    /// [`SETTLE_NODES`] puts there, and what the put-off test reads of each
    /// such result kept: its pairs before the pass, until another pass
    /// rewrites its `slot_pairs` (see the module documentation).
    sized_before_pass: FxHashSet<usize>,
    plan_pairs: FxHashMap<usize, usize>,
    /// Where only the evidence formula's count is wanted, what the joins
    /// sum out (`super::sum_out`).
    sum_out: Option<SumOut>,
    /// Whether a node may put items off, and the nodes that put any off
    /// (module doc; [`EvidenceWalk::put_nothing_off`]).
    put_off: bool,
    pub(super) put_offs: usize,
    /// In a walk that sums out, [`Open`] per vtree node, filled once the
    /// observations are placed.
    open: Vec<Open>,
    pub(super) done: bool,
    /// The joins finished, each of which makes one formula of two: the
    /// walk makes one of the observed factors in one fewer.
    pub(super) completed_joins: usize,
    #[cfg(test)]
    pub(super) probe: Probe,
}

/// What the tests count of a walk's steps, and the switches that force
/// its rarer paths.
#[cfg(test)]
#[derive(Default)]
pub(super) struct Probe {
    pub(super) reassociated: usize,
    pub(super) unbatched: usize,
    /// Batch joins given up one at a time ([`EvidenceWalk::give_up_join`]).
    pub(super) unbatched_joins: usize,
    pub(super) grouped: usize,
    /// Batches grouped by part.
    pub(super) by_part: usize,
    pub(super) ended_steps: usize,
    /// Every batch is given up at its first join, and in a walk that sums
    /// out every batch join alone.
    pub(super) give_up_batches: bool,
    /// Every third room the walk asks for ([`EvidenceWalk::room`]) is
    /// refused, so that a step, which asks twice at most, is refused at
    /// most once before it is taken; the rooms asked for, and those refused
    /// to [`EvidenceWalk::unbatch`].
    pub(super) refuse_rooms: bool,
    pub(super) rooms: usize,
    pub(super) refused_unbatches: usize,
    /// Every join that sums out is stopped once between the conjunction
    /// and its result's collapse, and the stops.
    pub(super) stop_collapses: bool,
    pub(super) stopped_at: Option<usize>,
    pub(super) stopped_collapses: usize,
}

impl EvidenceWalk {
    pub(super) fn new(observed: Vec<(AtomId, bool)>, tree: &tididi::Vtree) -> Self {
        let (chain, over_subtree) = top_chain(tree);
        Self {
            done: observed.is_empty(),
            observed,
            next_observed: 0,
            taken: FxHashMap::default(),
            last_reads: Vec::new(),
            at: FxHashMap::default(),
            built: FxHashMap::default(),
            nodes: tree.bottomup().collect(),
            next_node: 0,
            slots: Vec::new(),
            slot_pairs: Vec::new(),
            joins: VecDeque::new(),
            last_joins: FxHashSet::default(),
            waiting: FxHashMap::default(),
            shared: FxHashMap::default(),
            batches: Vec::new(),
            batch_of: FxHashMap::default(),
            union: Vec::new(),
            chain,
            over_subtree,
            spans: Vec::new(),
            defer_from: DEFER_FROM,
            defer_growth: DEFER_GROWTH,
            pending: None,
            give_up: None,
            full: FullSchedule::default(),
            full_freed: true,
            full_due_on: 0,
            in_full: FxHashMap::default(),
            sized_before_pass: FxHashSet::default(),
            plan_pairs: FxHashMap::default(),
            sum_out: None,
            put_off: true,
            put_offs: 0,
            open: Vec::new(),
            completed_joins: 0,
            #[cfg(test)]
            probe: Probe::default(),
        }
    }

    /// Marks each atom's last read in `observed`, but for the atoms of ties
    /// and those `read_after` names, whose formulas are read after the walk
    /// or by a tie (`tp/tie.rs`): no read needs the atom's stored formula
    /// after that one, which takes it ([`Self::take_last_reads`]) or drops
    /// it once its copy is in a slot.
    pub(super) fn mark_last_reads(
        &mut self,
        compiled: &Compiled,
        read_after: impl Fn(AtomId) -> bool,
    ) {
        let mut last: FxHashMap<AtomId, usize> = FxHashMap::default();
        for (i, &(a, _)) in self.observed.iter().enumerate() {
            last.insert(a, i);
        }
        self.last_reads = vec![false; self.observed.len()];
        for (a, i) in last {
            self.last_reads[i] = !compiled.for_queries.ties.contains_key(&a) && !read_after(a);
        }
    }

    /// Takes from `compiled` the stored formula of each atom whose last
    /// read ([`Self::mark_last_reads`]) is still to come, to negate or
    /// join in place of a copy. A read that fails may have consumed its
    /// formula, and the walk cannot go on after an error.
    pub(super) fn take_last_reads(&mut self, compiled: &mut Compiled) -> bool {
        for i in self.next_observed..self.observed.len() {
            if !self.last_reads[i] {
                continue;
            }
            if let Some(f) = compiled.formulas.take(self.observed[i].0 as usize) {
                // No read of a formula outlives its compile: nothing is copied.
                self.taken.insert(i, Arc::unwrap_or_clone(f));
            }
        }
        !self.taken.is_empty()
    }

    /// The joins sum out what no later join reads, under the facts'
    /// weights `w`, where no query reads the evidence formula.
    pub(super) fn sum_out(&mut self, tree: &tididi::Vtree, w: &crate::eval::Probabilities) {
        self.sum_out = Some(SumOut::new(tree, w));
    }

    /// Whether a walk that puts nothing off may start over in place of
    /// this one (module doc): it sums out and has put items off.
    pub(super) fn walks_again(&self) -> bool {
        self.sum_out.is_some() && self.put_offs > 0
    }

    /// The nodes holding observations or results, and the slots holding
    /// formulas.
    #[cfg(test)]
    pub(super) fn held(&self) -> (usize, usize, usize) {
        let live = self.slots.iter().filter(|s| s.is_some()).count();
        (self.at.len(), self.built.len(), live)
    }

    /// No node puts items off, for a walk that has not started.
    pub(super) fn put_nothing_off(&mut self) {
        debug_assert!(self.next_node == 0, "the walk has started");
        self.put_off = false;
    }

    /// The joins finished, and all the walk makes: one fewer than the
    /// observed factors.
    pub(super) fn progress(&self) -> (usize, usize) {
        let joins = self.observed.len().saturating_sub(1);
        (
            if self.done {
                joins
            } else {
                self.completed_joins
            },
            joins,
        )
    }

    /// Room for `more` slots and joins, and for one more node in each map
    /// by node, or `OverBudget` where the allocator refuses it. The slots of
    /// a large evidence take gigabytes, and the push that grew them past
    /// what the allocator would give aborted the run (rl_caesar at 100000
    /// under 40 GiB asked for 1.3 GB), where a refusal retires the trial;
    /// so did a map that grew (rl_caesar at 20000 under 9 GiB, 24 MiB).
    fn room(&mut self, more: usize) -> Result<(), CompileError> {
        #[cfg(test)]
        {
            self.probe.rooms += 1;
            if self.probe.refuse_rooms && self.probe.rooms % 3 == 1 {
                return Err(CompileError::Tdd(OperationError::OverBudget));
            }
        }
        let refused = |_| CompileError::Tdd(OperationError::OverBudget);
        self.slots.try_reserve(more).map_err(refused)?;
        self.slot_pairs.try_reserve(more).map_err(refused)?;
        self.at.try_reserve(1).map_err(refused)?;
        self.built.try_reserve(1).map_err(refused)?;
        self.joins.try_reserve(more).map_err(refused)
    }

    /// The items [`EvidenceWalk::plan_node`] conjoins at `node`, its own
    /// factors, its children's results and what they put off, and one
    /// more: each join it plans makes one item of two, and a slot.
    fn plan_room(&self, tree: &tididi::Vtree, node: VtreeIdx) -> usize {
        let mut items = self.at.get(&node.idx()).map_or(0, Vec::len) + 1;
        if !tree.node(node).is_leaf() {
            let (l, r) = tree.children(node);
            for c in [l, r] {
                if let Some(b) = self.built.get(&c.idx()) {
                    items += 1 + b.put_off.len();
                }
            }
        }
        items
    }

    /// A new slot, empty or holding a formula of `pairs` pairs.
    fn slot(&mut self, formula: Option<Formula>, pairs: usize) -> usize {
        let id = self.slots.len();
        self.slots.push(formula.map(Box::new));
        self.slot_pairs.push(pairs);
        id
    }

    /// The conjunction of `factors`, planned as joins: a balanced tree over
    /// their list, [`EvidenceWalk::conjoin_groups`] of one group.
    fn conjoin(&mut self, factors: Vec<usize>) -> Option<usize> {
        self.conjoin_groups(vec![factors])
    }

    /// The conjunction of each of `groups` as a balanced tree over its list,
    /// the rounds of all of them planned together, round by round, and then
    /// of their products, two smallest first as their sizes come out.
    //
    // Pairwise rounds pass an odd tail on to the next round, and the last
    // three are joined two smallest first: the tail, often the children's
    // result, is joined last where it is large and early where it is small.
    // Changing that order changes intermediate sizes substantially.
    fn conjoin_groups(&mut self, mut groups: Vec<Vec<usize>>) -> Option<usize> {
        let shared: Vec<_> = groups
            .iter()
            .map(|factors| self.shared_scope(factors))
            .collect();
        while groups.iter().any(|factors| factors.len() > 3) {
            for (factors, shared) in groups.iter_mut().zip(&shared) {
                if factors.len() <= 3 {
                    continue;
                }
                let mut next = Vec::with_capacity(factors.len().div_ceil(2));
                let mut it = std::mem::take(factors).into_iter();
                while let Some(a) = it.next() {
                    next.push(match it.next() {
                        Some(b) => {
                            let out = self.planned(shared.as_ref());
                            self.joins.push_back(Join::Two(a, b, out));
                            out
                        }
                        None => a,
                    });
                }
                *factors = next;
            }
        }
        let mut products = Vec::with_capacity(groups.len());
        for (factors, shared) in groups.into_iter().zip(&shared) {
            match factors[..] {
                // The last three, one of them passed up from an odd round,
                // two smallest first as their sizes come out.
                [_, _, _] => {
                    let out = self.planned(shared.as_ref());
                    self.joins.push_back(Join::Smallest(factors, out));
                    products.push(out);
                }
                [a, b] => {
                    let out = self.planned(shared.as_ref());
                    self.joins.push_back(Join::Two(a, b, out));
                    products.push(out);
                }
                _ => products.extend(factors),
            }
        }
        match products[..] {
            [a, b] => {
                let out = self.slot(None, 0);
                self.joins.push_back(Join::Two(a, b, out));
                Some(out)
            }
            [_, _, _, ..] => {
                let out = self.slot(None, 0);
                self.joins.push_back(Join::Smallest(products, out));
                Some(out)
            }
            _ => products.pop(),
        }
    }

    /// [`EvidenceWalk::conjoin_groups`] of a child's put-off factors in
    /// their `groups`, whose product meets `target`, the child's result, in
    /// a join the node plans after it: the joins planned here make a batch,
    /// each tried capped.
    fn conjoin_put_off(
        &mut self,
        factors: VecDeque<usize>,
        groups: &[Group],
        target: usize,
    ) -> Option<usize> {
        debug_assert_eq!(
            groups.iter().map(|group| group.len).sum::<usize>(),
            factors.len()
        );
        let mut factors = factors.into_iter();
        let groups: Vec<Vec<usize>> = groups
            .iter()
            .map(|group| factors.by_ref().take(group.len).collect())
            .collect();
        #[cfg(test)]
        {
            self.probe.grouped += usize::from(groups.len() > 1);
        }
        let from = self.joins.len();
        let product = self.conjoin_groups(groups);
        if let Some(product) = product
            && self.joins.len() > from
        {
            let id = self.batches.len();
            self.batches.push(Batch { target, product });
            for join in self.joins.range(from..) {
                self.batch_of.insert(join.out(), id);
            }
            self.in_full.insert(product, Some(target));
        }
        product
    }

    /// `factors`, put off in `groups`, grouped by part where some of them
    /// read the top chain's leaves and what they read off it lies in two
    /// parts or more (module documentation): the parts are the lowest nodes
    /// holding what a factor reads off the chain that have none of those
    /// nodes above them, one group per part in the order the parts first
    /// come, and one for the factors that read only the chain. Otherwise
    /// `groups` stays, and at once at `node` where `node` is not on the
    /// chain or the chain ends on a leaf (a right-linear vtree).
    fn by_part(
        &mut self,
        node: VtreeIdx,
        factors: VecDeque<usize>,
        groups: Vec<Group>,
        backend: &TddBackend,
    ) -> (VecDeque<usize>, Vec<Group>) {
        // A factor that reads the chain was put off at a node of it, one
        // with a leaf of the chain for a child; where the chain ends on a
        // leaf, every factor off the chain reads it, one part.
        let tree = backend.vtree();
        let chain_leaf =
            |c: VtreeIdx| tree.node(c).is_leaf() && self.chain[tree.leaf_var(c).0 as usize];
        let of_chain = !tree.node(node).is_leaf() && {
            let (l, r) = tree.children(node);
            chain_leaf(l) || chain_leaf(r)
        };
        if !self.over_subtree || !of_chain {
            return (factors, groups);
        }
        let on_chain = |v: &VarId| self.chain.get(v.0 as usize).copied().unwrap_or(false);
        let vars = |f: usize| self.slots[f].as_deref().and_then(|(_, scope)| scope.vars());
        if !factors
            .iter()
            .any(|&f| vars(f).is_some_and(|vs| vs.iter().any(on_chain)))
        {
            return (factors, groups);
        }
        // The lowest node over what each factor reads off the chain, `None`
        // where it reads only the chain; a factor on the global scope reads
        // every part.
        let lowest: Vec<Option<VtreeIdx>> = factors
            .iter()
            .map(|&f| match vars(f) {
                None => Some(tree.root()),
                Some(vs) => {
                    let off: Vec<VarId> = vs.iter().copied().filter(|v| !on_chain(v)).collect();
                    (!off.is_empty()).then(|| backend.lowest_over_vars(&off))
                }
            })
            .collect();
        // The parts: those nodes with none of them above, each the part of
        // the nodes under it. Spans are nested or apart, and in pre-order a
        // node comes after the nodes above it: a node under the last part
        // found lies in it.
        let mut nodes: Vec<VtreeIdx> = lowest.iter().flatten().copied().collect();
        nodes.sort_unstable_by_key(|n| n.idx());
        nodes.dedup();
        if nodes.len() < 2 {
            return (factors, groups);
        }
        if self.spans.is_empty() {
            self.spans = crate::eval::spans(&tree);
        }
        nodes.sort_unstable_by_key(|n| self.spans[n.idx()].0);
        let mut part_of: FxHashMap<VtreeIdx, VtreeIdx> = FxHashMap::default();
        let mut parts = 0;
        let mut last: Option<VtreeIdx> = None;
        for n in nodes {
            let part = match last {
                Some(p) if self.spans[n.idx()].0 <= self.spans[p.idx()].1 => p,
                _ => {
                    parts += 1;
                    last = Some(n);
                    n
                }
            };
            part_of.insert(n, part);
        }
        if parts < 2 {
            return (factors, groups);
        }
        #[cfg(test)]
        {
            self.probe.by_part += 1;
        }
        let mut rank: FxHashMap<Option<VtreeIdx>, usize> = FxHashMap::default();
        let ranks: Vec<usize> = lowest
            .iter()
            .map(|n| {
                let next = rank.len();
                *rank.entry(n.map(|n| part_of[&n])).or_insert(next)
            })
            .collect();
        let mut by: Vec<Vec<usize>> = vec![Vec::new(); rank.len()];
        for (&f, &k) in factors.iter().zip(&ranks) {
            by[k].push(f);
        }
        let groups = by
            .iter()
            .map(|part| Group {
                len: part.len(),
                pairs: part.iter().map(|&f| self.slot_pairs[f]).sum(),
            })
            .collect();
        (by.into_iter().flatten().collect(), groups)
    }

    /// Gives up batch `id` of a walk that does not sum out, one of whose
    /// joins went past its cap: what the batch's joins still to come would
    /// have read goes into the batch's target one at a time, by
    /// [`chain_order`], and fills the slot of the join that was to read the
    /// batch's product with the target. Where that join also read the node's other
    /// items, their product goes into the target first, so that the chain
    /// ends the node's step. The chain's last result is minimized in full
    /// (see the module documentation).
    ///
    /// The chain makes a slot and a join per operand of the batch's joins
    /// to come and one more, for which it takes room first.
    fn unbatch(&mut self, id: usize) -> Result<(), CompileError> {
        debug_assert!(self.sum_out.is_none(), "a summing walk gives up joins");
        let Batch { target, product } = self.batches[id];
        let operands: usize = self
            .joins
            .iter()
            .filter(|join| self.batch_of.get(&join.out()) == Some(&id))
            .map(Join::arity)
            .sum();
        let room = self.room(operands + 2);
        #[cfg(test)]
        {
            self.probe.refused_unbatches += usize::from(room.is_err());
        }
        room?;
        self.in_full.remove(&product);
        let (mut operands, mut outs) = (Vec::new(), Vec::new());
        let batch_of = &self.batch_of;
        self.joins.retain(|join| {
            if batch_of.get(&join.out()) != Some(&id) {
                return true;
            }
            match join {
                Join::Two(a, b, _) => operands.extend([*a, *b]),
                Join::Smallest(items, _) => operands.extend_from_slice(items),
                Join::Chain(..) => unreachable!("a chain is in no batch"),
            }
            outs.push(join.out());
            false
        });
        for out in &outs {
            self.batch_of.remove(out);
            self.shared.remove(out);
        }
        operands.retain(|slot| !outs.contains(slot));
        let of_target = self.slots[target]
            .as_deref()
            .and_then(|(_, scope)| scope.vars());
        chain_order(&mut operands, |slot| {
            let vars = self.slots[slot]
                .as_deref()
                .and_then(|(_, scope)| scope.vars())?;
            let shared = of_target.map_or(vars.len(), |t| {
                vars.iter().filter(|v| t.binary_search(v).is_ok()).count()
            });
            let pairs = self.slot_pairs[slot];
            let place = if APART_BELOW * shared < vars.len() {
                Place::Apart
            } else if SMALL_BELOW * pairs <= self.slot_pairs[target] {
                Place::Small
            } else {
                Place::Other
            };
            Some(Width {
                place,
                pairs,
                vars: vars.len(),
            })
        });
        let at = self
            .joins
            .iter()
            .position(|join| join.reads(product))
            .expect("a batch's product is read by a join planned after it");
        debug_assert!(
            self.joins[at].reads(target),
            "the join that reads a batch's product reads its target"
        );
        let mut chain = Vec::with_capacity(operands.len() + 1);
        let into = match self
            .joins
            .remove(at)
            .expect("the join reading the product is planned")
        {
            Join::Two(_, _, out) => out,
            Join::Smallest(items, out) | Join::Chain(_, items, out) => {
                let others: Vec<usize> = items
                    .into_iter()
                    .filter(|&slot| slot != target && slot != product)
                    .collect();
                #[cfg(test)]
                {
                    self.probe.ended_steps += 1;
                }
                match others[..] {
                    [] => {}
                    [other] => operands.insert(0, other),
                    [a, b] => {
                        let made = self.slot(None, 0);
                        chain.push(Join::Two(a, b, made));
                        operands.insert(0, made);
                    }
                    _ => {
                        let made = self.slot(None, 0);
                        chain.push(Join::Smallest(others, made));
                        operands.insert(0, made);
                    }
                }
                out
            }
        };
        self.in_full.insert(into, None);
        let mut acc = target;
        let count = operands.len();
        for (i, operand) in operands.into_iter().enumerate() {
            let next = if i + 1 == count {
                into
            } else {
                self.slot(None, 0)
            };
            chain.push(Join::Two(acc, operand, next));
            acc = next;
        }
        // In the node's step the other items can be made by joins planned
        // before it, which the chain then follows.
        for (i, join) in chain.into_iter().enumerate() {
            self.joins.insert(at + i, join);
        }
        #[cfg(test)]
        {
            self.probe.unbatched += 1;
        }
        Ok(())
    }

    /// Gives up the join of batch `id` that fills slot `out`, past its cap,
    /// and no other (rule J in the module documentation): `moved`, its two
    /// operands where it was stopped or its result where it was made, goes
    /// into the batch's target in a chain, smallest first; the batch's other
    /// joins go on under their caps. Where the batch has joins to come and
    /// `moved`'s floor reaches the target's pairs, the chain is at the
    /// queue's front with the made items of the join that was to read the
    /// product, and its result is the target from then on; otherwise it is
    /// that join, with the product and the join's other items. In the
    /// batch, what was to read `out` reads the other operand of its join,
    /// and a join left with one operand is gone in the same way. The caller
    /// has taken the join off the queue.
    fn give_up_join(&mut self, id: usize, out: usize, moved: &[usize]) -> Result<(), CompileError> {
        self.batch_of.remove(&out);
        self.shared.remove(&out);
        let mut product = self.batches[id].product;
        if product == out {
            self.in_full.remove(&out);
        } else {
            let at = self
                .joins
                .iter()
                .position(|join| join.reads(out))
                .expect("a batch join's result is read in the batch");
            let stands = match &mut self.joins[at] {
                Join::Two(x, y, _) => Some(if *x == out { *y } else { *x }),
                Join::Smallest(items, into) => {
                    items.retain(|&slot| slot != out);
                    match items[..] {
                        [x] => Some(x),
                        [x, y] => {
                            self.joins[at] = Join::Two(x, y, *into);
                            None
                        }
                        _ => None,
                    }
                }
                Join::Chain(..) => unreachable!("a chain is in no batch"),
            };
            if let Some(stands) = stands {
                let left = self.joins.remove(at).expect("the join found").out();
                self.batch_of.remove(&left);
                self.shared.remove(&left);
                for join in &mut self.joins {
                    join.rename(left, stands);
                }
                if left == product {
                    product = stands;
                    self.batches[id].product = stands;
                    if let Some(target) = self.in_full.remove(&left) {
                        self.in_full.insert(stands, target);
                    }
                }
            }
        }
        let target = self.batches[id].target;
        let read = if product == out { out } else { product };
        let at = self
            .joins
            .iter()
            .position(|join| join.reads(read))
            .expect("a batch's product is read by a join planned after it");
        let (operands, into) = match self.joins.remove(at).expect("the join found") {
            Join::Two(x, y, into) => {
                debug_assert!(x == target || y == target, "it reads the target");
                (vec![x, y], into)
            }
            Join::Smallest(items, into) => {
                #[cfg(test)]
                {
                    self.probe.ended_steps += 1;
                }
                (items, into)
            }
            Join::Chain(t, items, into) => {
                debug_assert_eq!(t, target, "a batch's chain is into its target");
                (items, into)
            }
        };
        let items = operands
            .into_iter()
            .filter(|&slot| slot != target && slot != out);
        let floor = self
            .defer_growth
            .saturating_mul(moved.iter().map(|&slot| self.slot_pairs[slot] as u64).sum());
        let at_once = floor >= self.plan_size(target) as u64
            && self
                .joins
                .iter()
                .any(|join| self.batch_of.get(&join.out()) == Some(&id));
        #[cfg(test)]
        {
            self.probe.unbatched_joins += 1;
        }
        if !at_once {
            let mut items: Vec<usize> = items.collect();
            items.extend_from_slice(moved);
            self.joins.insert(at, Join::Chain(target, items, into));
            return Ok(());
        }
        let (made, mut rest): (Vec<usize>, Vec<usize>) =
            items.partition(|&slot| slot != product && self.is_made(slot));
        let mut takes = moved.to_vec();
        takes.extend(made);
        self.room(2)?;
        let made = if rest.is_empty() {
            into
        } else {
            let made = self.slot(None, 0);
            rest.push(made);
            self.joins.insert(
                at,
                match rest[..] {
                    [x, y] => Join::Two(x, y, into),
                    _ => Join::Smallest(rest, into),
                },
            );
            made
        };
        for batch in &mut self.batches {
            if batch.target == target {
                batch.target = made;
            }
        }
        for of in self.in_full.values_mut() {
            if *of == Some(target) {
                *of = Some(made);
            }
        }
        self.joins.push_front(Join::Chain(target, takes, made));
        Ok(())
    }

    /// Whether slot `id` holds a result: no join planned or waiting makes it.
    fn is_made(&self, id: usize) -> bool {
        !self.waiting.contains_key(&id) && !self.joins.iter().any(|join| join.out() == id)
    }

    /// An empty slot for a join's result, built on the scope over `shared`
    /// where that is given.
    fn planned(&mut self, shared: Option<&Arc<[VarId]>>) -> usize {
        let out = self.slot(None, 0);
        if let Some(vars) = shared {
            self.shared.insert(out, Arc::clone(vars));
        }
        out
    }

    /// The variables of all of `factors`, where there are more than two of
    /// them, each holds a formula on a scope of its own, and together they
    /// hold at most [`SHARED_UP_TO`] variables. Their joins then take the
    /// scope over all of them, projected once, where joining two at a time
    /// on the union of the two projects a scope at every join. The order of
    /// the joins is the same, and so are the functions they build.
    ///
    /// None in a walk that sums out: a result on the shared scope holds
    /// each of its variables, so none of them could be summed out before
    /// the group's last join.
    fn shared_scope(&self, factors: &[usize]) -> Option<Arc<[VarId]>> {
        if factors.len() <= 2 || self.sum_out.is_some() {
            return None;
        }
        let mut vars: Vec<VarId> = Vec::new();
        for &id in factors {
            let own = self.slots[id].as_deref()?.1.vars()?;
            vars.extend_from_slice(own);
            if vars.len() > SHARED_UP_TO * factors.len() {
                return None;
            }
        }
        vars.sort_unstable();
        vars.dedup();
        (!vars.is_empty() && vars.len() <= SHARED_UP_TO).then(|| vars.into())
    }

    /// Whether `node`, below the root, passes its largest item, `main`, up
    /// and puts off the others, `rest` pairs: where its parent's step sums
    /// out every variable a step here would leave open (rule P), or where
    /// the others weigh little beside `main` (see the module doc).
    fn puts_off(&self, node: VtreeIdx, rest: usize, main: usize) -> bool {
        self.put_off
            && (self
                .open
                .get(node.idx())
                .is_some_and(|o| o.open > 0 && o.closed_above == o.open)
                || PUT_OFF_BELOW * rest < self.charged(main))
    }

    /// What the put-off test charges slot `id`: its plan pairs, and
    /// [`LEVEL_PAIRS`] per node of its scope's vtree with the variables
    /// collapses dropped from it put back (see the module documentation).
    fn charged(&self, id: usize) -> usize {
        self.plan_size(id) + LEVEL_PAIRS * self.scope_nodes(id)
    }

    /// The pairs the put-off test and a smallest-first step read of slot
    /// `id`: before the full pass for a summing join's result, as stored
    /// otherwise.
    fn plan_size(&self, id: usize) -> usize {
        self.plan_pairs
            .get(&id)
            .copied()
            .unwrap_or(self.slot_pairs[id])
    }

    /// The nodes of the vtree of slot `id`'s scope, two more for each
    /// variable collapses dropped from it, or for a waiting join's result,
    /// of the larger of its operands'.
    fn scope_nodes(&self, id: usize) -> usize {
        let of = |s: usize| {
            let dropped = self.sum_out.as_ref().map_or(0, |so| so.dropped_from(s));
            self.slots[s]
                .as_deref()
                .map_or(0, |(_, scope)| scope.vtree().num_nodes() + 2 * dropped)
        };
        match self.waiting.get(&id) {
            Some(&(a, b)) => of(a).max(of(b)),
            None => of(id),
        }
    }

    /// The waiting results among `node`'s children's that its plan reads
    /// other than as its largest item passed up or, at the root, its
    /// largest child set aside: a waiting result's size is its cap, less
    /// than the result's, and the plan must decide as it would on the
    /// result.
    fn to_join_first(&self, tree: &tididi::Vtree, node: VtreeIdx) -> Vec<usize> {
        let (l, r) = tree.children(node);
        let children: Vec<&Built> = [l, r]
            .into_iter()
            .filter_map(|c| self.built.get(&c.idx()))
            .collect();
        let waiting: Vec<usize> = children
            .iter()
            .map(|b| b.main)
            .filter(|m| self.waiting.contains_key(m))
            .collect();
        let [main] = waiting[..] else { return waiting };
        let cap = self.slot_pairs[main];
        let own = self
            .at
            .get(&node.idx())
            .into_iter()
            .flatten()
            .map(|&id| self.slot_pairs[id]);
        let others: Vec<usize> = own
            .clone()
            .chain(
                children
                    .iter()
                    .filter(|b| b.main != main)
                    .map(|b| self.slot_pairs[b.main]),
            )
            .collect();
        let put_off = children
            .iter()
            .find(|b| b.main == main)
            .map_or(0, |b| b.put_off_size);
        let kept = others.iter().all(|&z| z < cap)
            && if node == tree.root() {
                put_off == 0 || own.sum::<usize>() <= put_off
            } else {
                let rest = others.iter().sum::<usize>()
                    + children.iter().map(|b| b.put_off_size).sum::<usize>();
                self.puts_off(node, rest, main)
            };
        if kept { Vec::new() } else { waiting }
    }

    /// Runs the walk on from where it stopped: places the observations,
    /// then joins the planned conjunctions and plans each node's in turn,
    /// bottom up, until the root's result is the evidence formula, on the
    /// query phase's scopes `table`.
    ///
    /// An atom's last read ([`Self::mark_last_reads`]) that copies its
    /// stored formula drops it from `compiled` once the copy is in its
    /// slot, as the compile drops a formula after its last reader: a walk
    /// short of the last call copies every formula it reads, and diamond at 3
    /// million steps placed 3.6 GB of copies beside the formulas they
    /// copied. A walk that sums out keeps them, for the walk that may start
    /// over in its place ([`Self::walks_again`]).
    pub(super) fn run(
        &mut self,
        backend: &TddBackend,
        compiled: &mut Compiled,
        table: &RefCell<ScopeTable>,
        sizes: &mut QuerySizes,
    ) -> Result<Option<Formula>, CompileError> {
        let tree = &backend.vtree();
        while self.next_observed < self.observed.len() {
            backend.pause()?;
            self.room(1)?;
            let scopes = Scopes {
                backend,
                compiled,
                table,
            };
            if let Some(a) = self.observe_next(backend, compiled, &scopes, sizes)? {
                compiled.formulas.take(a as usize);
            }
        }
        if self.open.is_empty()
            && let Some(so) = &self.sum_out
        {
            debug_assert_eq!(self.next_node, 0, "open counts before the first plan");
            if self.spans.is_empty() {
                self.spans = crate::eval::spans(tree);
            }
            let at = self
                .at
                .iter()
                .flat_map(|(&node, ids)| ids.iter().map(move |&id| (node, so.support(id))));
            self.open = open_counts(tree, &self.spans, at);
        }
        let scopes = &Scopes {
            backend,
            compiled,
            table,
        };
        loop {
            while let Some(join) = self.joins.front() {
                backend.pause()?;
                if let Some(id) = self.give_up {
                    self.unbatch(id)?;
                    self.give_up = None;
                    continue;
                }
                let (a, b, out) = match *join {
                    Join::Two(a, b, out) => (a, b, out),
                    Join::Smallest(..) => {
                        self.room(1)?;
                        self.split_smallest();
                        continue;
                    }
                    Join::Chain(..) => {
                        self.room(1)?;
                        self.split_chain();
                        continue;
                    }
                };
                if self.pending.is_none() {
                    // A join reads every pair of its operands at least once,
                    // at about a unit each.
                    backend.pause_before((self.slot_pairs[a] + self.slot_pairs[b]) as u64)?;
                    // A join rescheduled makes a slot; a batch given up
                    // takes its own room (`EvidenceWalk::unbatch`).
                    self.room(1)?;
                    if !self.try_join(a, b, out, backend, scopes)? {
                        continue;
                    }
                }
                self.finish_join(a, b, out, backend, scopes, sizes)?;
            }
            let Some(&node) = self.nodes.get(self.next_node) else {
                let main = self
                    .built
                    .get(&tree.root().idx())
                    .expect("observations reach the root")
                    .main;
                if let Some((x, y)) = self.waiting.remove(&main) {
                    self.joins.push_back(Join::Two(x, y, main));
                    continue;
                }
                self.done = true;
                if let Some(so) = &self.sum_out {
                    sizes.summing_joins = so.summing;
                    sizes.weighted_joins = so.weighted;
                    sizes.collapsed_variables = so.collapsed;
                }
                self.built.remove(&tree.root().idx());
                return Ok(self.slots[main].take().map(|f| *f));
            };
            if !tree.node(node).is_leaf() {
                let first = self.to_join_first(tree, node);
                if !first.is_empty() {
                    for main in first {
                        let (x, y) = self.waiting.remove(&main).unwrap();
                        self.joins.push_back(Join::Two(x, y, main));
                    }
                    continue;
                }
            }
            self.room(self.plan_room(tree, node))?;
            self.next_node += 1;
            self.plan_node(tree, node, backend);
        }
    }

    /// Whether the front join is the walk's last: no join waits behind it
    /// and every node is planned.
    fn at_last_join(&self) -> bool {
        self.joins.len() == 1 && self.next_node == self.nodes.len()
    }

    /// Puts the next observation's formula in a slot of the lowest node
    /// over its scope, and the atom whose stored formula no read needs any
    /// more, where the read copied it ([`Self::run`]).
    fn observe_next(
        &mut self,
        backend: &TddBackend,
        compiled: &Compiled,
        scopes: &Scopes,
        sizes: &mut QuerySizes,
    ) -> Result<Option<AtomId>, CompileError> {
        let (a, value) = self.observed[self.next_observed];
        let mut copied = false;
        // A link tied to another reader's copies goes where the link would
        // have, and weighs what the link would: the plan below reads its items'
        // pairs, and the readers' links are one loop with the copies renamed.
        // Weighed by their own pairs, ties would be passed up where the links
        // are joined, and conjoined among themselves without the links they
        // stand on (`crate::tp::tie`).
        let (own, node, formula, pairs) = match compiled.for_queries.ties.get(&a) {
            Some(tie) => {
                debug_assert!(!value, "a clause table's link is observed false");
                let mut vars = tie.vars();
                vars.dedup();
                let own = scopes.over(&vars)?;
                let formula = tie.formula(backend, &own)?;
                let pairs = compiled.formulas[tie.reference as usize]
                    .as_ref()
                    .map_or(0, |f| backend.size(f))
                    .max(backend.size(&formula));
                (own, tie.node(backend), formula, pairs)
            }
            None => {
                // A formula taken lives on its atom's scope, which
                // [`Scopes::own`] gives an atom with a stored formula.
                let taken = self.taken.remove(&self.next_observed);
                let own = match taken {
                    Some(_) => compiled.scope_of(a).clone(),
                    None => scopes.own(a)?,
                };
                let node = backend.lowest_over(&own);
                let negations = (&mut sizes.negations, NegationSource::Evidence);
                let formula = match taken {
                    Some(f) => compiled.taken_literal_formula(backend, a, f, value, negations)?,
                    None => {
                        copied = true;
                        compiled.literal_formula(backend, &own, a, value, negations)?
                    }
                };
                let pairs = backend.size(&formula);
                (own, node, formula, pairs)
            }
        };
        if let Some(so) = &mut self.sum_out {
            so.observe(self.slots.len(), &own);
        }
        let id = self.slot(Some((formula, own)), pairs);
        self.at.entry(node.idx()).or_default().push(id);
        let last = self.last_reads[self.next_observed];
        self.next_observed += 1;
        backend.kept();
        Ok((copied && last && self.sum_out.is_none()).then_some(a))
    }

    /// Splits the front join, a chain, into the join of its target with its
    /// smallest item and the chain of their product with the other items.
    /// A waiting item is joined first, and the order taken on its size.
    fn split_chain(&mut self) {
        let Some(Join::Chain(target, mut items, out)) = self.joins.pop_front() else {
            unreachable!("the front join is a chain");
        };
        let (smallest, _) = items
            .iter()
            .enumerate()
            .min_by_key(|&(_, &id)| self.plan_size(id))
            .expect("a chain holds an item");
        let item = items.remove(smallest);
        if let Some((x, y)) = self.waiting.remove(&item) {
            items.push(item);
            self.joins.push_front(Join::Chain(target, items, out));
            self.joins.push_front(Join::Two(x, y, item));
            return;
        }
        if items.is_empty() {
            self.joins.push_front(Join::Two(target, item, out));
        } else {
            let made = self.slot(None, 0);
            self.joins.push_front(Join::Chain(made, items, out));
            self.joins.push_front(Join::Two(target, item, made));
        }
    }

    /// Splits the front join, of several slots smallest first, into the
    /// join of its two smallest and the join of their product with the
    /// rest.
    fn split_smallest(&mut self) {
        let Some(Join::Smallest(mut items, out)) = self.joins.pop_front() else {
            unreachable!("the front join is of several slots");
        };
        items.sort_by_key(|&id| self.plan_size(id));
        // A waiting result about to meet a partial product is joined first, and
        // the order taken on its size.
        if items.len() > 2
            && let Some(&wait) = items[..2].iter().find(|id| self.waiting.contains_key(id))
        {
            let (x, y) = self.waiting.remove(&wait).unwrap();
            self.joins.push_front(Join::Smallest(items, out));
            self.joins.push_front(Join::Two(x, y, wait));
            return;
        }
        let (a, b) = (items[0], items[1]);
        let into = if items.len() == 2 {
            out
        } else {
            let shared = self.shared.get(&out).cloned();
            let into = self.planned(shared.as_ref());
            if let Some(&id) = self.batch_of.get(&out) {
                self.batch_of.insert(into, id);
            }
            into
        };
        if items.len() > 2 {
            items.splice(..2, [into]);
            self.joins.push_front(Join::Smallest(items, out));
        }
        self.joins.push_front(Join::Two(a, b, into));
    }

    /// Tries the front join, of slots `a` and `b` into `out`, and whether
    /// its result is pending: where it waits instead, or was planned anew,
    /// the walk goes on with the joins in front.
    fn try_join(
        &mut self,
        a: usize,
        b: usize,
        out: usize,
        backend: &TddBackend,
        scopes: &Scopes,
    ) -> Result<bool, CompileError> {
        let last = self.at_last_join();
        if self.reschedule_waiting(a, b, out, last) {
            return Ok(false);
        }
        // A cap under the stop the attempt runs under already: on a node's last
        // join, or on a join of a batch whose target is there to take its
        // operands instead, at the larger of the floor and what a join with the
        // target is charged.
        let floor = self
            .defer_growth
            .saturating_mul((self.slot_pairs[a] + self.slot_pairs[b]) as u64);
        let batch = self
            .batch_of
            .get(&out)
            .copied()
            .filter(|&id| self.slots[self.batches[id].target].is_some());
        let floor = match batch {
            #[cfg(test)]
            Some(id) if self.probe.give_up_batches => {
                if self.sum_out.is_some() {
                    self.joins.pop_front();
                    self.give_up_join(id, out, &[a, b])?;
                } else {
                    self.unbatch(id)?;
                }
                return Ok(false);
            }
            Some(id) => floor.max(self.charged(self.batches[id].target) as u64),
            None => floor,
        };
        let cap = (!last
            && (batch.is_some()
                || self.slot_pairs[a] >= self.defer_from
                    && self.slot_pairs[b] >= self.defer_from
                    && self.last_joins.contains(&out)))
        .then(|| backend.engine.limits().armed().stop_rules())
        .filter(|outer| outer.after_pairs.is_none_or(|(pairs, _)| pairs > floor));
        let scope = self.join_scope(a, b, out, backend, scopes)?;
        if let Some(so) = &self.sum_out {
            so.check_scope(match &scope {
                JoinScope::Built(s) => s.vars(),
                JoinScope::Union(..) => Some(&self.union),
            });
        }
        // The walk keeps its operands until a result exists. `and_restoring`
        // gives them back when stopped, each on its own scope; the retry's
        // join scope is read off the slots again.
        let (fa, fb) = (
            *self.slots[a].take().unwrap(),
            *self.slots[b].take().unwrap(),
        );
        // Where only the evidence's count is wanted, the join sums out what no
        // later join reads (`SumOut`); an operand on the weighted home
        // (`SumOut::weighed`) makes a weighted join.
        let weighted = fa.0.weights().is_some() || fb.0.weights().is_some();
        let pairs = self.slot_pairs[a] + self.slot_pairs[b];
        let sums = match &mut self.sum_out {
            Some(so) => {
                if cfg!(any(test, debug_assertions)) {
                    let met = SumOut::leaf_in_region(&fa.0, &fb.0);
                    assert!(
                        met.is_none(),
                        "join {a} + {b}: {met:?}, summed out, is a leaf"
                    );
                }
                so.begin(a, b, &fa.1, &fb.1);
                so.sums(pairs)
            }
            None => None,
        };
        let mut join = |fa, fb| match (&mut self.sum_out, weighted, sums) {
            (Some(so), _, Some(_)) => so.and_marginalizing(backend, fa, fb),
            (Some(so), true, None) => so.and_restoring(backend, fa, fb),
            _ => backend.and_restoring(fa, fb),
        };
        // A join that sums out its whole scope makes a weight: the nodes it
        // emits are folded away level by level, and neither the attempt's
        // node cap nor its pair floor measures what it holds. It runs under
        // the work stop and the memory budget alone (rus_20_40's last join,
        // 3.3 G units, was cut short six times by the cap and the work stop
        // in turn and built again each time).
        let whole = sums == Some(true);
        let run = backend.engine.limits().armed().stop_rules();
        let turn_cut = backend
            .turn_end()
            .filter(|_| cap.is_none() && !whole && !last && run.after_pairs.is_none());
        let attempt = match cap {
            Some(outer) => {
                let _cap = backend.engine.limits().edit(|c| {
                    c.with_stop_rules(
                        StopRules::default()
                            .with_unconditional(outer.unconditional)
                            .with_after_pairs(Some((floor, StopAt::WorkUnits(0)))),
                    )
                });
                join(fa, fb)
            }
            None if whole => {
                let _uncapped = backend.engine.limits().edit(|c| {
                    let stop = c.stop_rules().with_after_pairs(None);
                    c.with_output_node_cap(None).with_stop_rules(stop)
                });
                join(fa, fb)
            }
            // An uncapped join runs on past the turn's end to the run's stop,
            // twice the turn, while its result stays within the floor; past
            // both, it is stopped there and done again in a later turn
            // (mastermind64_5_8's `families:0`: a root join of 5.1 M and
            // 1.4 M pairs, past its 26 M-pair floor at the turn's end, went
            // on from 1.26 G units to 2.40 G and was lost there). The walk's
            // last join runs on to the run's stop: a cut leaves the walk
            // that join to do again from the start, and nothing else.
            // noisyor240_360's `td`, under an order of a given-up batch's
            // chain that joins the fewest new variables first, its last join
            // begun at 160 M units and done alone at 282 M, was
            // cut at its turn's end at 268 M and did it again after a turn
            // each of `dynamic:minfill` and `closed`.
            None => match turn_cut {
                Some(end) => {
                    let _past = backend.engine.limits().edit(|c| {
                        let stop = c
                            .stop_rules()
                            .with_after_pairs(Some((floor, StopAt::WorkUnits(end))));
                        c.with_stop_rules(stop)
                    });
                    join(fa, fb)
                }
                None => join(fa, fb),
            },
        };
        if attempt.is_err()
            && let Some(so) = &mut self.sum_out
        {
            so.undo();
        }
        let formula = match attempt {
            Ok(formula) => formula,
            Err(refused)
                if matches!(refused.0, CompileError::Tdd(OperationError::Stopped))
                    && cap.is_some_and(|outer| !reached(outer.unconditional, backend)) =>
            {
                // Past the cap: the operands go into the batch's target, or
                // wait on the join's scope. One handed back on its own scope
                // is moved onto the join's, as a conjunction that moved it
                // hands it back: a later join of it then covers its
                // partner's variables too (rl_caesar_2000's join with its
                // batch's target built 13 more levels of 2M cells on the
                // smaller scope, 7% of the run's instructions).
                let (_, fa, fb) = *refused;
                let scope = match scope {
                    JoinScope::Built(s) => s,
                    JoinScope::Union(sa, sb) => scopes.union(&self.union, &sa, &sb)?,
                };
                self.restore_operands(a, b, fa, fb, Some(&scope), backend)?;
                backend.kept();
                if self.settle_operands(a, b, backend)? && batch.is_none() {
                    self.in_full.insert(out, None);
                    return Ok(false);
                }
                if let Some(id) = batch {
                    if self.sum_out.is_some() {
                        self.joins.pop_front();
                        self.give_up_join(id, out, &[a, b])?;
                    } else {
                        self.unbatch(id)?;
                    }
                    return Ok(false);
                }
                self.slot_pairs[out] = usize::try_from(floor).unwrap_or(usize::MAX);
                self.last_joins.remove(&out);
                self.in_full.insert(out, None);
                self.waiting.insert(out, (a, b));
                self.joins.pop_front();
                return Ok(false);
            }
            Err(refused) => {
                let (e, fa, fb) = *refused;
                // Cut at the turn's end, the join is charged what it would
                // have spent up to the run's stop, so that the trial's turns
                // and targets are those of a run that lost it there
                // (pgrid18_17: charged only to the turn's end, `families:0`'s
                // next target was a doubling short of the join, and `closed`
                // and `td` took 0.66 G units of turns before it).
                // The walk's last join stopped at the run's stop, in a turn,
                // is cut there at no charge, its size measured at the turn's
                // end as a cut there would measure it (bb_clickGraph_w8's
                // `program:fanin`: its last join, 0.73 M units at the turn's
                // end and 1.75 M at the stop against a phase of 0.09 M, was
                // otherwise too large to keep a projection and waited 2.63
                // times the instructions).
                if matches!(e, CompileError::Tdd(OperationError::Stopped))
                    && let Some(StopAt::WorkUnits(stop)) = run.unconditional
                {
                    if turn_cut.is_some() && backend.work_units() < stop {
                        backend.cut_short(stop - backend.work_units());
                    } else if last
                        && let Some(end) = backend.turn_end()
                        && cap.is_none()
                        && !whole
                        && run.after_pairs.is_none()
                    {
                        backend.stopped_past_turn(backend.work_units().saturating_sub(end));
                    }
                }
                self.restore_operands(a, b, fa, fb, None, backend)?;
                return Err(e);
            }
        };
        // A summed-out subtree leaves the scope but for the formula's own
        // leaves (`SumOut::collapse`), except on the last join, which only
        // counting reads. Nodes above a region the join made can be equal,
        // and only a full pass merges them; the library leaves that to its
        // caller. Both happen in `finish_join`, where a stop keeps the result.
        let scope = match scope {
            JoinScope::Built(s) => s,
            JoinScope::Union(sa, sb) => scopes.union_of_result(&self.union, &sa, &sb, &formula)?,
        };
        let marginal = !last && self.sum_out.is_some() && formula.has_marginal_level();
        if marginal
            && sums.is_some()
            && (backend.nodes(&formula) <= SETTLE_NODES
                || backend.size(&formula) > SETTLE_GROWTH * pairs)
            && self.in_full.insert(out, None).is_none()
        {
            self.sized_before_pass.insert(out);
        }
        self.pending = Some(PendingFormula {
            formula: (formula, scope),
            collapse: marginal,
            reduced: false,
            capped: batch.filter(|_| cap.is_some()).map(|id| (id, floor)),
        });
        self.slots[a] = None;
        self.slots[b] = None;
        backend.kept();
        Ok(true)
    }

    /// Minimizes the operands of a join stopped at its cap in full, and
    /// whether that freed a pair. Pruned operands keep twins, which multiply
    /// in the product the cap measures (uai_1qt9: a node's last join of
    /// 115 327 and 205 570 pairs, 86 382 and 14 996 minimized; with the
    /// retries the walk's largest result fell from 47.6 M pairs to 11.8 M).
    /// A batch's join is not tried again: the batch then goes on to join
    /// its own products, and they stop again on the target's charge
    /// (noisyor240_360: its chain into the target built 25 M pairs for six
    /// joins where giving the batch up at once built 4.7 M).
    fn settle_operands(
        &mut self,
        a: usize,
        b: usize,
        backend: &TddBackend,
    ) -> Result<bool, CompileError> {
        let mut freed = false;
        for id in [a, b] {
            let f = &mut self.slots[id].as_mut().expect("a stopped join's operand").0;
            let before = backend.size(f);
            backend.minimize(f, Reduce::Settled)?;
            let after = backend.size(f);
            self.slot_pairs[id] = after;
            self.plan_pairs.remove(&id);
            freed |= after < before;
        }
        backend.kept();
        Ok(freed)
    }

    fn reschedule_waiting(&mut self, a: usize, b: usize, out: usize, last: bool) -> bool {
        let Some((wait, other)) = [(a, b), (b, a)]
            .into_iter()
            .find(|(w, _)| self.waiting.contains_key(w))
        else {
            return false;
        };
        let (x, y) = self.waiting.remove(&wait).unwrap();
        let (zx, zy, zo) = (
            self.slot_pairs[x],
            self.slot_pairs[y],
            self.slot_pairs[other],
        );
        if last && !self.waiting.contains_key(&other) && zo < zx && zo < zy {
            let (larger, smaller) = if zx >= zy { (x, y) } else { (y, x) };
            let t = self.slot(None, 0);
            self.joins.pop_front();
            self.joins.push_front(Join::Two(t, smaller, out));
            self.joins.push_front(Join::Two(other, larger, t));
            #[cfg(test)]
            {
                self.probe.reassociated += 1;
            }
        } else {
            self.joins.push_front(Join::Two(x, y, wait));
        }
        true
    }

    fn join_scope(
        &mut self,
        a: usize,
        b: usize,
        out: usize,
        backend: &TddBackend,
        scopes: &Scopes,
    ) -> Result<JoinScope, CompileError> {
        let (_, sa) = self.slots[a].as_deref().unwrap();
        let (_, sb) = self.slots[b].as_deref().unwrap();
        let shared = self.shared.get(&out).filter(|_| !sa.same(sb));
        let merged = !sa.same(sb)
            && shared.is_none()
            && match (sa.vars(), sb.vars()) {
                (Some(x), Some(y)) => {
                    merge(&mut self.union, x, y);
                    true
                }
                _ => false,
            };
        Ok(JoinScope::Built(if sa.same(sb) {
            sa.clone()
        } else if let Some(vars) = shared {
            scopes.over(vars)?
        } else if merged {
            match scopes.held(&self.union, sa) {
                Some(scope) => scope,
                None => return Ok(JoinScope::Union(sa.clone(), sb.clone())),
            }
        } else {
            backend.global()
        }))
    }

    /// Puts the operands of a join that did not happen back in slots `a` and
    /// `b`, each on `onto` where given and on its own scope otherwise; the
    /// diagrams stay as they are. One on the weighted home keeps its own
    /// scope: it holds its variables for the summing walk until it meets
    /// a partner, and on the join's scope it would hold the partner's too
    /// (uai mastermind_05_08_03_0002, whose capped chain into a target of
    /// no pairs stops at once).
    fn restore_operands(
        &mut self,
        a: usize,
        b: usize,
        fa: Part,
        fb: Part,
        onto: Option<&VtreeScope>,
        backend: &TddBackend,
    ) -> Result<(), CompileError> {
        let (fa, fb) = (fa.owned(backend)?, fb.owned(backend)?);
        let placed = |(f, own): Formula| match onto {
            Some(scope) if f.weights().is_none() => (f, scope.clone()),
            _ => (f, own),
        };
        let (fa, fb) = (placed(fa), placed(fb));
        if let Some(so) = &mut self.sum_out {
            so.enter(&fa.1);
            so.enter(&fb.1);
        }
        self.slots[a] = Some(Box::new(fa));
        self.slots[b] = Some(Box::new(fb));
        Ok(())
    }

    /// Reduces the pending result of the front join, of slots `a` and `b`,
    /// and puts it in slot `out`.
    ///
    /// The walk's last join makes the evidence formula, which only counting
    /// reads, and counting needs no reduced diagram: it stays as the
    /// conjunction left it (a full reduction there can spend the rest of the
    /// round's work).
    ///
    /// The other joins' results are pruned after every join and minimized in
    /// full on the walk's own schedule (`FullSchedule`, kept here since a
    /// trial's backend does not outlive the trial): the stride widens while the
    /// full plan frees nothing at all, and it runs again at once wherever it
    /// frees a pair. The full plan after every join costs over half the
    /// conjunctions' work for a few freed pairs; the prune alone lets twins
    /// compound (dice_digitRecognition, where most joins leave some).
    ///
    /// The schedule counts joins, and the full plan's twin search costs as much
    /// as its result is large: a seventeenth join can be the walk's largest.
    /// Where the full plan last freed nothing, a result over [`FULL_GROWTH`]
    /// times the one it was last due on is pruned instead, and the schedule
    /// goes on as after a full plan that freed nothing.
    ///
    /// The last result of a given-up batch's chain, and a batch's product that
    /// holds fewer pairs than its target, are minimized in full off the
    /// schedule (see the module documentation).
    fn finish_join(
        &mut self,
        a: usize,
        b: usize,
        out: usize,
        backend: &TddBackend,
        scopes: &Scopes,
        sizes: &mut QuerySizes,
    ) -> Result<(), CompileError> {
        let last = self.at_last_join();
        let pending = self.pending.as_mut().unwrap();
        if pending.collapse {
            #[cfg(test)]
            if self.probe.stop_collapses && self.probe.stopped_at != Some(out) {
                self.probe.stopped_at = Some(out);
                self.probe.stopped_collapses += 1;
                return Err(CompileError::Tdd(OperationError::Stopped));
            }
            let so = self.sum_out.as_mut().expect("a join summed out");
            let (f, scope) = &mut pending.formula;
            *scope = so.collapse(scopes, f, scope.clone())?;
            pending.collapse = false;
        }
        // A count visits every node of every level: the result's size is
        // counted once, after its reduction, which the full plan's yield reads
        // too.
        let mut counted = None;
        let settle = match self.in_full.get(&out).copied() {
            Some(None) => true,
            Some(Some(target)) => backend.size(&pending.formula.0) < self.slot_pairs[target],
            None => false,
        };
        if !pending.reduced && !last {
            let f = &mut pending.formula.0;
            if settle {
                if self.sized_before_pass.remove(&out) {
                    self.plan_pairs.insert(out, backend.size(f));
                }
                backend.minimize(f, Reduce::Settled)?;
                counted = Some(backend.size(f));
            } else {
                match self.full.full_is_due().then(|| backend.size(f)) {
                    // Passed over, the full plan counts as one that freed
                    // nothing.
                    Some(before) if !self.full_freed && before > FULL_GROWTH * self.full_due_on => {
                        self.full_due_on = before;
                        backend.minimize(f, Reduce::Prune)?;
                        self.full.observed(0, 0);
                    }
                    Some(before) => {
                        self.full_due_on = before;
                        backend.minimize(f, Reduce::Settled)?;
                        let after = backend.size(f);
                        self.full.observed(before - after, 0);
                        self.full_freed = after < before;
                        counted = Some(after);
                    }
                    None => {
                        backend.minimize(f, Reduce::Prune)?;
                        self.full.took_partial();
                    }
                }
            }
        }
        pending.reduced = true;
        self.in_full.remove(&out);
        let size = counted.unwrap_or_else(|| backend.size(&pending.formula.0));
        if let Some(so) = &mut self.sum_out {
            so.commit(a, b, out, &pending.formula.1);
        }
        let PendingFormula {
            formula, capped, ..
        } = self.pending.take().unwrap();
        self.slots[out] = Some(Box::new(formula));
        self.slot_pairs[out] = size;
        self.shared.remove(&out);
        self.batch_of.remove(&out);
        self.joins.pop_front();
        self.completed_joins += 1;
        backend.kept();
        sizes.record(size);
        // The cap reads the pairs the conjunction stores in flight, and a
        // level held as its description stores fewer than it has: a result
        // past the cap in pairs had (pedigree40: 871 709 pairs, 129 760 of
        // them described, under a cap of 862 435) gives its batch up as a
        // stop would have, before its joins to come build on it.
        if let Some((id, floor)) = capped
            && size as u64 > floor
            && self.batches[id].product != out
        {
            if self.sum_out.is_some() {
                self.give_up_join(id, out, &[out])?;
            } else {
                self.give_up = Some(id);
            }
        }
        Ok(())
    }

    /// Plans the joins of `node`'s own factors and its children's results,
    /// or passes its largest up with the rest put off.
    fn plan_node(&mut self, tree: &tididi::Vtree, node: VtreeIdx, backend: &TddBackend) {
        let fresh = self.slots.len();
        let mut items: Vec<(usize, usize)> = self
            .at
            .remove(&node.idx())
            .unwrap_or_default()
            .into_iter()
            .map(|id| (id, self.plan_size(id)))
            .collect();
        let own = items.len();
        let mut put_off = Vec::new();
        if !tree.node(node).is_leaf() {
            let (l, r) = tree.children(node);
            for c in [l, r] {
                if let Some(b) = self.built.remove(&c.idx()) {
                    items.push((b.main, self.plan_size(b.main)));
                    put_off.push((b.put_off, b.put_off_size, b.groups));
                }
            }
        }
        let Some((largest, size)) = items
            .iter()
            .enumerate()
            .map(|(i, &(_, z))| (i, z))
            .rev()
            .max_by_key(|&(_, z)| z)
        else {
            return;
        };
        let rest = items.iter().map(|&(_, z)| z).sum::<usize>() - size
            + put_off.iter().map(|&(_, z, _)| z).sum::<usize>();
        if node != tree.root() && self.puts_off(node, rest, items[largest].0) {
            self.pass_up(node, largest, rest, items, put_off);
            return;
        }
        // Below the root, the node's own factors are conjoined with the largest
        // child's put-off factors, a batch of that child, and what the node
        // built besides the largest is joined into it once; in the balanced
        // pairing it met a partial product at every round. At the root the own
        // factors may span the whole vtree, and their product alone grows past
        // what the child constrains. So the root sets its largest child aside
        // only where the child's put-offs weigh at least the own factors, or
        // where it has none.
        let own_size: usize = items[..own].iter().map(|&(_, z)| z).sum();
        let largest_child = (own..items.len()).max_by_key(|&i| items[i].1);
        let aside = if node == tree.root() {
            largest_child.filter(|&i| own_size <= put_off[i - own].1 || put_off[i - own].1 == 0)
        } else {
            largest_child
        };
        let mut step = Vec::with_capacity(items.len());
        let mut items = items.into_iter().map(|(f, _)| f).enumerate();
        let mut mine: Vec<usize> = items.by_ref().take(own).map(|(_, f)| f).collect();
        if aside.is_none() {
            step.append(&mut mine);
        }
        let mut largest = None;
        for ((i, main), (mut factors, _, mut groups)) in items.zip(put_off) {
            if Some(i) == aside {
                // The own factors are put off into the batch of the child set
                // aside, one more group, as a node that passes its largest up
                // puts its other items off.
                largest = Some(main);
                push_group(
                    &mut groups,
                    Group {
                        len: mine.len(),
                        pairs: own_size,
                    },
                );
                factors.extend(std::mem::take(&mut mine));
                let (factors, groups) = self.by_part(node, factors, groups, backend);
                step.extend(self.conjoin_put_off(factors, &groups, main));
            } else if factors.is_empty() {
                step.push(main);
            } else {
                let mut batch = vec![main];
                let (factors, groups) = self.by_part(node, factors, groups, backend);
                batch.extend(self.conjoin_put_off(factors, &groups, main));
                step.extend(self.conjoin(batch));
            }
        }
        // The largest set aside meets what the node built besides it smallest
        // first, as their sizes come out, rather than after their product.
        if let Some(main) = largest {
            step.insert(0, main);
            if step.len() > 2 {
                let out = self.slot(None, 0);
                self.joins.push_back(Join::Smallest(step, out));
                step = vec![out];
            }
        }
        let main = self.conjoin(step);
        if let Some(main) = main
            && main >= fresh
            && node != tree.root()
        {
            self.last_joins.insert(main);
        }
        if let Some(main) = main {
            self.built.insert(
                node.idx(),
                Built {
                    main,
                    put_off: VecDeque::new(),
                    put_off_size: 0,
                    groups: Vec::new(),
                },
            );
        }
    }

    fn pass_up(
        &mut self,
        node: VtreeIdx,
        largest: usize,
        rest: usize,
        mut items: Vec<(usize, usize)>,
        put_off: Vec<(VecDeque<usize>, usize, Vec<Group>)>,
    ) {
        let (main, _) = items.remove(largest);
        let mut groups = Vec::new();
        for &group in put_off.iter().flat_map(|(_, _, groups)| groups) {
            push_group(&mut groups, group);
        }
        push_group(
            &mut groups,
            Group {
                len: items.len(),
                pairs: items.iter().map(|&(_, z)| z).sum(),
            },
        );
        let mut rest_factors = VecDeque::new();
        for (factors, _, _) in put_off {
            rest_factors = concat(rest_factors, factors);
        }
        rest_factors.extend(items.into_iter().map(|(f, _)| f));
        self.put_offs += usize::from(!rest_factors.is_empty());
        self.built.insert(
            node.idx(),
            Built {
                main,
                put_off: rest_factors,
                put_off_size: rest,
                groups,
            },
        );
    }
}

/// Whether the bound `at` has fallen.
fn reached(at: Option<StopAt>, backend: &TddBackend) -> bool {
    match at {
        Some(StopAt::WorkUnits(w)) => backend.engine.limits().work_units() >= w,
        Some(StopAt::Time(t)) => std::time::Instant::now() >= t,
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_given_up_chain_takes_its_small_operands_first_and_apart_ones_last() {
        use Place::{Apart, Other, Small};
        // Slot: (place, pairs, variables); slot 4 is on the global scope.
        let widths = [
            (Small, 496, 86),
            (Small, 100, 45),
            (Other, 9000, 20),
            (Small, 35, 18),
            (Small, 1, 0),
            (Other, 200, 90),
            (Apart, 10, 40),
            (Apart, 5, 40),
        ];
        let width = |s: usize| {
            let (place, pairs, vars) = widths[s];
            (s != 4).then_some(Width { place, pairs, vars })
        };
        let mut operands = vec![4, 6, 2, 0, 7, 1, 5, 3];
        chain_order(&mut operands, width);
        assert_eq!(operands, vec![3, 1, 0, 2, 5, 6, 7, 4]);
    }

    /// Put-off lists are joined in the order they were put off, whichever
    /// is moved into the other.
    #[test]
    fn concat_keeps_the_order_whichever_side_is_longer() {
        let d = |v: &[usize]| v.iter().copied().collect::<VecDeque<_>>();
        assert_eq!(concat(d(&[1, 2, 3]), d(&[4])), d(&[1, 2, 3, 4]));
        assert_eq!(concat(d(&[1]), d(&[2, 3, 4])), d(&[1, 2, 3, 4]));
        assert_eq!(concat(d(&[1, 2]), d(&[3, 4, 5])), d(&[1, 2, 3, 4, 5]));
        assert_eq!(concat(d(&[]), d(&[1])), d(&[1]));
        assert_eq!(concat(d(&[1]), d(&[])), d(&[1]));
    }

    /// A join's union is the ascending list of the variables of both
    /// operands, merged into one vector the walk keeps.
    #[test]
    fn a_union_is_the_variables_of_both_operands() {
        let mut union = Vec::new();
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for round in 0..300 {
            let n = 1 + round % 40;
            let pick = |bits: u64| -> Vec<VarId> {
                (1..=n)
                    .filter(|v| (bits >> (v % 64)) & 1 == 1)
                    .map(VarId)
                    .collect()
            };
            let (x, y) = (pick(next()), pick(next()));
            merge(&mut union, &x, &y);
            let mut expected: Vec<VarId> = x.iter().chain(&y).copied().collect();
            expected.sort_unstable();
            expected.dedup();
            assert_eq!(union, expected, "x {x:?} y {y:?}");
        }
    }

    /// A walk on no observations whose slots hold no formula, of `pairs`
    /// pairs each, for the tests of its queue.
    fn walk_of(pairs: &[usize]) -> EvidenceWalk {
        let mut walk = EvidenceWalk::new(Vec::new(), &tididi::Vtree::balanced(2));
        for &z in pairs {
            walk.slot(None, z);
        }
        walk
    }

    /// Plans batch `joins` of `target`, making `product`, and `reader`.
    fn plan_batch(
        walk: &mut EvidenceWalk,
        target: usize,
        product: usize,
        joins: Vec<Join>,
        reader: Join,
    ) -> usize {
        let id = walk.batches.len();
        walk.batches.push(Batch { target, product });
        for join in &joins {
            walk.batch_of.insert(join.out(), id);
        }
        walk.in_full.insert(product, Some(target));
        walk.joins.extend(joins);
        walk.joins.push_back(reader);
        id
    }

    /// Gives up the front join, as a stop at its cap does.
    fn give_up_front(walk: &mut EvidenceWalk, id: usize) {
        let Some(Join::Two(a, b, out)) = walk.joins.pop_front() else {
            panic!("a join of two at the front");
        };
        walk.give_up_join(id, out, &[a, b]).unwrap();
    }

    /// Rule P passes a node up where its parent sums out every variable it
    /// leaves open, whatever the pairs say; otherwise, without open counts
    /// (a walk that does not sum out) and where nothing is open, the pair
    /// test decides, and a walk that puts nothing off passes nothing.
    #[test]
    fn a_node_whose_open_variables_its_parent_closes_passes_up() {
        let mut walk = walk_of(&[1000]);
        let node = VtreeIdx(0);
        assert!(!walk.puts_off(node, 100, 0), "the pair test steps");
        assert!(walk.puts_off(node, 10, 0), "the pair test passes");
        walk.open = vec![
            Open {
                open: 2,
                closed_above: 2,
            };
            3
        ];
        assert!(walk.puts_off(node, 100, 0));
        walk.open[0].closed_above = 1;
        assert!(
            !walk.puts_off(node, 100, 0),
            "one variable stays open above"
        );
        walk.open[0] = Open::default();
        assert!(!walk.puts_off(node, 100, 0), "nothing open");
        walk.open[0] = Open {
            open: 2,
            closed_above: 2,
        };
        walk.put_nothing_off();
        assert!(!walk.puts_off(node, 100, 0), "a walk that puts nothing off");
    }

    /// Open counts on ((1 2) (3 (4 5))) with factors {1, 2} at (1 2),
    /// {2, 3} at the root, {3, 4} at (3 (4 5)) and {4, 5} at (4 5),
    /// counted by hand: 1 is summed at (1 2) and open only at its leaf, 2
    /// and 3 at the root, 4 at (3 (4 5)), 5 at (4 5).
    #[test]
    fn open_counts_follow_each_variable_from_its_leaf_to_its_top() {
        let leaf = |v| tididi::Vtree::leaf(VarId(v));
        let join = |a: &tididi::Vtree, b: &tididi::Vtree| tididi::Vtree::join(a, b).unwrap();
        let tree = join(
            &join(&leaf(1), &leaf(2)),
            &join(&leaf(3), &join(&leaf(4), &leaf(5))),
        );
        let l = |v| tree.leaf_of(VarId(v)).unwrap();
        let up = |n: VtreeIdx| tree.node(n).parent().unwrap();
        let (a, c) = (up(l(1)), up(l(4)));
        let (b, root) = (up(c), tree.root());
        let vars = |vs: &[u32]| vs.iter().map(|&v| VarId(v)).collect::<Vec<_>>();
        let at = [
            (a, vars(&[1, 2])),
            (root, vars(&[2, 3])),
            (b, vars(&[3, 4])),
            (c, vars(&[4, 5])),
        ];
        let spans = crate::eval::spans(&tree);
        let open = open_counts(
            &tree,
            &spans,
            at.iter().map(|(n, vs)| (n.idx(), vs.as_slice())),
        );
        let o = |open, closed_above| Open { open, closed_above };
        let expected = [
            (l(1), o(1, 1)),
            (l(2), o(1, 0)),
            (a, o(1, 1)),
            (l(3), o(1, 0)),
            (l(4), o(1, 0)),
            (l(5), o(1, 1)),
            (c, o(1, 1)),
            (b, o(1, 1)),
            (root, o(0, 0)),
        ];
        for (n, want) in expected {
            assert_eq!(open[n.idx()], want, "node {n:?}");
        }
    }

    /// Of a batch ((0 1) (2 3)) into target 4, the join (0 1) past its cap
    /// is given up alone: the product is (2 3), and the target takes it,
    /// 0 and 1 in a chain into the reader's slot, as the target holds more
    /// pairs than the join's floor. Then (2 3), now the product, is given
    /// up too, and the chain takes 2 and 3.
    #[test]
    fn a_batch_join_past_its_cap_is_given_up_alone() {
        let mut walk = walk_of(&[10, 20, 30, 40, 1000, 0, 0, 0, 0]);
        let id = plan_batch(
            &mut walk,
            4,
            7,
            vec![Join::Two(0, 1, 5), Join::Two(2, 3, 6), Join::Two(5, 6, 7)],
            Join::Two(4, 7, 8),
        );
        give_up_front(&mut walk, id);
        assert_eq!(
            Vec::from(std::mem::take(&mut walk.joins)),
            vec![Join::Two(2, 3, 6), Join::Chain(4, vec![6, 0, 1], 8)]
        );
        assert_eq!(walk.batches[id].product, 6);
        assert_eq!(walk.batch_of.keys().copied().collect::<Vec<_>>(), vec![6]);
        assert_eq!(walk.in_full.get(&6), Some(&Some(4)));
        assert_eq!((walk.probe.unbatched_joins, walk.probe.unbatched), (1, 0));
        walk.joins
            .extend([Join::Two(2, 3, 6), Join::Chain(4, vec![6, 0, 1], 8)]);
        give_up_front(&mut walk, id);
        assert_eq!(
            Vec::from(std::mem::take(&mut walk.joins)),
            vec![Join::Chain(4, vec![0, 1, 2, 3], 8)]
        );
        assert!(walk.batch_of.is_empty() && walk.in_full.is_empty());
    }

    /// A join whose floor reaches the target's pairs gives the target its
    /// operands at once, into a new slot that the reader reads in its
    /// place and the batch's caps and full plans read as the target. The
    /// product given up next, with no batch join to come, goes into a
    /// chain into that slot at the reader.
    #[test]
    fn a_join_whose_floor_reaches_the_target_gives_it_the_operands_at_once() {
        let mut walk = walk_of(&[10, 20, 30, 40, 50, 0, 0, 0, 0]);
        let id = plan_batch(
            &mut walk,
            4,
            7,
            vec![Join::Two(0, 1, 5), Join::Two(2, 3, 6), Join::Two(5, 6, 7)],
            Join::Two(4, 7, 8),
        );
        give_up_front(&mut walk, id);
        assert_eq!(
            walk.joins,
            VecDeque::from([
                Join::Chain(4, vec![0, 1], 9),
                Join::Two(2, 3, 6),
                Join::Two(6, 9, 8)
            ])
        );
        assert_eq!((walk.batches[id].target, walk.batches[id].product), (9, 6));
        assert_eq!(walk.in_full.get(&6), Some(&Some(9)));
        walk.joins.pop_front();
        give_up_front(&mut walk, id);
        assert_eq!(Vec::from(walk.joins), vec![Join::Chain(9, vec![2, 3], 8)]);
    }

    /// The join that makes the product, given up, leaves its reader the
    /// target and the join's operands.
    #[test]
    fn a_given_up_product_leaves_its_reader_a_chain_of_the_operands() {
        let mut walk = walk_of(&[10, 20, 0, 0, 1000, 0, 0, 0, 0]);
        let id = plan_batch(
            &mut walk,
            4,
            5,
            vec![Join::Two(0, 1, 5)],
            Join::Two(4, 5, 8),
        );
        give_up_front(&mut walk, id);
        assert_eq!(Vec::from(walk.joins), vec![Join::Chain(4, vec![0, 1], 8)]);
        assert!(walk.in_full.is_empty());
    }

    /// A join of several slots that reads the result given up reads the
    /// others: of three, two left make a join of two; of two (a join of
    /// several split), the one left stands for the join.
    #[test]
    fn a_join_of_several_loses_the_result_given_up() {
        let mut walk = walk_of(&[10, 20, 30, 40, 1000, 0, 0, 0, 0]);
        let id = plan_batch(
            &mut walk,
            4,
            7,
            vec![Join::Two(0, 1, 5), Join::Smallest(vec![5, 2, 3], 7)],
            Join::Two(4, 7, 8),
        );
        give_up_front(&mut walk, id);
        assert_eq!(
            Vec::from(std::mem::take(&mut walk.joins)),
            vec![Join::Two(2, 3, 7), Join::Chain(4, vec![7, 0, 1], 8)]
        );
        let mut walk = walk_of(&[10, 20, 30, 40, 1000, 0, 0, 0, 0]);
        let id = plan_batch(
            &mut walk,
            4,
            7,
            vec![Join::Two(0, 1, 5), Join::Smallest(vec![5, 2], 7)],
            Join::Two(4, 7, 8),
        );
        give_up_front(&mut walk, id);
        assert_eq!(
            Vec::from(std::mem::take(&mut walk.joins)),
            vec![Join::Chain(4, vec![2, 0, 1], 8)]
        );
        assert_eq!(walk.batches[id].product, 2);
        assert_eq!(walk.in_full.get(&2), Some(&Some(4)));
    }

    /// A result made past its cap is given up as its join would have
    /// been, the result going into the chain in place of its operands.
    #[test]
    fn a_result_made_past_its_cap_goes_into_the_chain() {
        let mut walk = walk_of(&[10, 20, 30, 40, 1000, 100, 0, 0, 0]);
        let id = plan_batch(
            &mut walk,
            4,
            7,
            vec![Join::Two(2, 3, 6), Join::Two(5, 6, 7)],
            Join::Two(4, 7, 8),
        );
        walk.batch_of.insert(5, id);
        walk.give_up_join(id, 5, &[5]).unwrap();
        assert_eq!(
            Vec::from(walk.joins),
            vec![Join::Two(2, 3, 6), Join::Chain(4, vec![6, 5], 8)]
        );
    }

    /// pedigree25's shape: the product's reader is the node's step, which
    /// holds a small item beside the target. Given up, the step is a
    /// chain of the target with that item first, then the operands.
    #[test]
    fn a_given_up_step_takes_its_small_item_first() {
        let mut walk = walk_of(&[36_986, 39_074, 339, 0, 48_503, 0, 0, 0, 0]);
        let id = plan_batch(
            &mut walk,
            4,
            5,
            vec![Join::Two(0, 1, 5)],
            Join::Smallest(vec![4, 5, 2], 8),
        );
        give_up_front(&mut walk, id);
        assert_eq!(
            Vec::from(std::mem::take(&mut walk.joins)),
            vec![Join::Chain(4, vec![2, 0, 1], 8)]
        );
        assert_eq!(walk.probe.ended_steps, 1);
        walk.joins.push_back(Join::Chain(4, vec![2, 0, 1], 8));
        walk.split_chain();
        assert_eq!(walk.joins.front(), Some(&Join::Two(4, 2, 9)));
    }

    /// A chain takes its items smallest first, and its last join fills
    /// the chain's slot.
    #[test]
    fn a_chain_takes_its_items_smallest_first() {
        let mut walk = walk_of(&[50, 10, 30, 0, 1000, 0, 0, 0, 0]);
        walk.joins.push_back(Join::Chain(4, vec![0, 1, 2], 8));
        let mut made = Vec::new();
        while let Some(Join::Chain(..)) = walk.joins.front() {
            walk.split_chain();
            made.push(walk.joins.pop_front().unwrap());
        }
        assert_eq!(
            made,
            vec![Join::Two(4, 1, 9), Join::Two(9, 2, 10), Join::Two(10, 0, 8)]
        );
        assert!(walk.joins.is_empty());
    }
}
