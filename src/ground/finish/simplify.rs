//! Ground-program simplifications that preserve the distribution over the
//! remaining atoms.

use std::collections::VecDeque;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::ground::program::mix;
use crate::ground::shape::queried_cubes;
use crate::ground::{AtomId, AtomKind, GLit, GroundProgram, GroundRule, RulesByHead};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Status {
    Unknown,
    True,
    False,
}

/// Propagate atoms that are certainly true or certainly false in every world.
///
/// Facts with probability 1 are true and with probability 0 false. A derived
/// atom is true when one of its rules has an all-satisfied body, false when all
/// its rules are dead. Afterwards satisfied literals are removed from bodies,
/// dead rules are dropped, and a true atom keeps a single empty-body rule.
pub(crate) fn propagate_certain(gp: &mut GroundProgram) {
    let n = gp.atoms().len();
    let mut status = vec![Status::Unknown; n];
    let mut live_rules = vec![0usize; n];
    for r in gp.rules() {
        live_rules[r.head as usize] += 1;
    }
    let mut queue: VecDeque<AtomId> = VecDeque::new();
    for a in 0..n {
        match gp.kinds()[a] {
            AtomKind::Fact(p) if p.not <= 0.0 => {
                status[a] = Status::True;
                queue.push_back(a as AtomId);
            }
            AtomKind::Fact(p) if p.p <= 0.0 => {
                status[a] = Status::False;
                queue.push_back(a as AtomId);
            }
            AtomKind::Derived if live_rules[a] == 0 => {
                status[a] = Status::False;
                queue.push_back(a as AtomId);
            }
            _ => {}
        }
    }
    for r in gp.rules() {
        if r.body.is_empty() && status[r.head as usize] == Status::Unknown {
            status[r.head as usize] = Status::True;
            queue.push_back(r.head);
        }
    }
    // With nothing certain, the program is left as it is.
    if queue.is_empty() {
        return;
    }
    // What the atoms certain so far make of each rule, in one pass: a rule
    // with a literal they falsify is dead. Where that leaves every other
    // atom undecided, no rule having all its literals satisfied and no
    // atom all its rules dead, nothing propagates past them, and these are
    // the rules the propagation would find dead: the index of the rules
    // reading each atom is built only where something does. A network's
    // switches of probability one, and the atoms the cover makes certain,
    // decide nothing further.
    let mut rule_dead = vec![false; gp.rules().len()];
    let mut live = live_rules.clone();
    let mut decides = false;
    for (ri, r) in gp.rules().iter().enumerate() {
        let h = r.head as usize;
        let mut unsatisfied = 0usize;
        for l in &r.body {
            match (l, status[l.atom() as usize]) {
                (_, Status::Unknown) => unsatisfied += 1,
                (GLit::Pos(_), Status::True) | (GLit::Neg(_), Status::False) => {}
                _ => {
                    rule_dead[ri] = true;
                    break;
                }
            }
        }
        if rule_dead[ri] {
            live[h] -= 1;
            decides |= live[h] == 0 && status[h] == Status::Unknown;
        } else {
            decides |= unsatisfied == 0 && status[h] == Status::Unknown;
        }
    }
    if decides {
        rule_dead.fill(false);
        propagate(gp, &mut status, &mut rule_dead, live_rules, queue);
    }
    // Rewrite, the bodies in place.
    let old = std::mem::take(gp.rules_mut());
    let mut rules = Vec::with_capacity(old.len());
    let mut has_true_rule = vec![false; n];
    for (i, mut r) in old.into_iter().enumerate() {
        if rule_dead[i] {
            continue;
        }
        let h = r.head as usize;
        if status[h] == Status::True {
            if !has_true_rule[h] {
                has_true_rule[h] = true;
                rules.push(GroundRule::new(r.head, Vec::new()));
            }
            continue;
        }
        r.body
            .retain(|l| status[l.atom() as usize] == Status::Unknown);
        rules.push(r);
    }
    // A fact that is certain is no longer a random variable.
    for a in 0..n {
        if let AtomKind::Fact(_) = gp.kinds()[a] {
            match status[a] {
                Status::True => {
                    gp.kinds_mut()[a] = AtomKind::Derived;
                    if !has_true_rule[a] {
                        rules.push(GroundRule::new(a as AtomId, Vec::new()));
                    }
                }
                Status::False => gp.kinds_mut()[a] = AtomKind::Derived,
                Status::Unknown => {}
            }
        }
    }
    *gp.rules_mut() = rules;
}

/// The propagation of [`propagate_certain`] from the atoms in `queue`,
/// whose status is known, over the rules reading each atom: the status of
/// every atom it decides, and the rules it finds dead. `live_rules` is
/// the number of rules of each atom.
fn propagate(
    gp: &GroundProgram,
    status: &mut [Status],
    rule_dead: &mut [bool],
    mut live_rules: Vec<usize>,
    mut queue: VecDeque<AtomId>,
) {
    let readers = gp.readers(|ri, _| ri);
    let mut unsatisfied: Vec<usize> = gp.rules().iter().map(|r| r.body.len()).collect();
    while let Some(a) = queue.pop_front() {
        let st = status[a as usize];
        // A rule that reads `a` twice is listed twice, and its literals of
        // `a` are counted at its first listing.
        let mut previous = u32::MAX;
        for &ri in &readers[a as usize] {
            if ri == previous {
                continue;
            }
            previous = ri;
            let ri = ri as usize;
            if rule_dead[ri] {
                continue;
            }
            for l in &gp.rules()[ri].body {
                if l.atom() != a {
                    continue;
                }
                let satisfied = matches!(
                    (l, st),
                    (GLit::Pos(_), Status::True) | (GLit::Neg(_), Status::False)
                );
                if satisfied {
                    unsatisfied[ri] -= 1;
                    let h = gp.rules()[ri].head;
                    if unsatisfied[ri] == 0 && status[h as usize] == Status::Unknown {
                        status[h as usize] = Status::True;
                        queue.push_back(h);
                    }
                } else {
                    rule_dead[ri] = true;
                    let h = gp.rules()[ri].head;
                    live_rules[h as usize] -= 1;
                    if live_rules[h as usize] == 0 && status[h as usize] == Status::Unknown {
                        status[h as usize] = Status::False;
                        queue.push_back(h);
                    }
                    break;
                }
            }
        }
    }
}

/// Merge away the atoms the grounder introduced (a predicate name starting
/// with `$` that the source does not define, [`GroundProgram::written`])
/// and no query or evidence names whose rules have the same
/// bodies as another atom's: in every world each is true exactly when one
/// of those bodies holds, so they are one function. The rules of an atom
/// merged away are dropped and its readers read the atom it was merged
/// into; merging repeats until the classes are stable, since readers of
/// merged atoms can become equal in turn.
///
/// A right-linear closure grounded from its bound end ([`crate::ground::front::linear`])
/// is the case in point: `path(1,Y)` and the chain atom `$r_path_2(1,Y)`
/// have the same bodies wherever `Y` is not 1, and without the merge both
/// are compiled. Atoms the program writes are left to
/// [`super::aig::reduce`], once the exclusive sets are known: on
/// bn_hailfinder, merging `scnrelplfcst(b) :- truescenario(b)` into
/// `scenrel3_4(b)` would split a network variable's values across two
/// others, and the layout's largest formula grows tenfold.
///
/// The two merges differ in when they run and how they reach a fixpoint.
/// This one runs on every program before its structure is known, the
/// settle path's programs among them, and repeats over the whole program,
/// which takes the grounder's atoms in cyclic components (the closure's
/// chain atoms) and needs few rounds for them. The other needs the
/// exclusive sets and the dependency order of the structure and builds
/// the acyclic atoms once each, as an and-inverter graph, where rounds
/// would take one for each level of copied gates: 4 096 on GPA_w19, each
/// over its 213 k rules.
///
/// A program the grounder printed (`--ground`) and read back defines atoms
/// of `$` names, the row classes of its tables among them ([`super::rows`]),
/// which this merge would take for the grounder's: on bn_munin it merged
/// the classes of the tables of a left and a right nerve that read the same
/// parents, the tables of each then read the other's classes, and the
/// `families` layout's width went from 8 to 16 (out of memory at 8 GB,
/// against 0.8 s for the program as written).
pub(crate) fn merge_equal_atoms(gp: &mut GroundProgram) {
    let n = gp.atoms().len();
    // What a query or evidence names keeps its identity (a query driver's
    // `$query` atom among them), so the printed program defines it.
    let mut away: Vec<bool> = gp
        .atoms()
        .iter()
        .map(|a| a.name.starts_with('$') && !gp.written.contains(&a.name))
        .collect();
    for a in gp.named_atoms() {
        away[a as usize] = false;
    }
    loop {
        // Atoms merge only where one is merged away: where no derived atom
        // with rules is, nothing is grouped or hashed.
        let mut ruled = vec![false; n];
        for r in gp.rules() {
            ruled[r.head as usize] = true;
        }
        let merged_away = |a: usize| away[a] && gp.kinds()[a] == AtomKind::Derived && ruled[a];
        if !(0..n).any(merged_away) {
            return;
        }
        let by_head = gp.rules_by_head();
        // Only the atoms whose bodies may be those of an atom merged away,
        // by a hash of them, have their bodies compared. On a network,
        // whose atoms merged away are its certain switches, only the
        // switches and the atoms with one empty body need their bodies
        // sorted and kept.
        let hash = body_set_hashes(gp, &by_head);
        let shared: FxHashSet<u64> = (0..n)
            .filter(|&a| merged_away(a))
            .map(|a| hash[a])
            .collect();
        // Of these, keys are built only where two atoms' hashes meet: on a
        // program conditioned on its guards, whose pass made each of its
        // hundreds of thousands of atoms with bodies of its own, almost
        // nowhere.
        let candidate = |a: usize| {
            gp.kinds()[a] == AtomKind::Derived
                && !by_head[a].is_empty()
                && shared.contains(&hash[a])
        };
        let mut met: FxHashMap<u64, bool> = FxHashMap::default();
        for a in (0..n).filter(|&a| candidate(a)) {
            met.entry(hash[a])
                .and_modify(|twice| *twice = true)
                .or_insert(false);
        }
        let mut class_of: FxHashMap<Vec<Vec<GLit>>, AtomId> = FxHashMap::default();
        let mut into: Vec<AtomId> = (0..n as AtomId).collect();
        let mut merged = false;
        for a in 0..n {
            if !candidate(a) || !met[&hash[a]] {
                continue;
            }
            let key = rules_key(gp, &by_head[a]);
            match class_of.get_mut(&key) {
                None => {
                    class_of.insert(key, a as AtomId);
                }
                Some(rep) if away[a] => {
                    into[a] = *rep;
                    merged = true;
                }
                Some(rep) if away[*rep as usize] => {
                    into[*rep as usize] = a as AtomId;
                    *rep = a as AtomId;
                    merged = true;
                }
                Some(_) => {}
            }
        }
        if !merged {
            return;
        }
        // An atom merged into one later merged in turn reads the last.
        let root = |mut a: AtomId| {
            while into[a as usize] != a {
                a = into[a as usize];
            }
            a
        };
        gp.retain_rules(|r| root(r.head) == r.head);
        // Where no body reads an atom merged away, the bodies stay as they
        // are, and another round would find the atoms left with the same
        // bodies as before, of which none is merged away or one alone.
        if !gp
            .rules()
            .iter()
            .any(|r| r.body.iter().any(|l| into[l.atom() as usize] != l.atom()))
        {
            return;
        }
        for r in gp.rules_mut() {
            for l in &mut r.body {
                *l = GLit::new(root(l.atom()), l.is_positive());
            }
        }
    }
}

/// The key by which [`merge_equal_atoms`] compares atoms: the set of the
/// bodies of `rules`, each the set of its literals. Two atoms with equal
/// keys are true in the same worlds.
fn rules_key(gp: &GroundProgram, rules: &[usize]) -> Vec<Vec<GLit>> {
    let mut key: Vec<Vec<GLit>> = rules
        .iter()
        .map(|&ri| {
            let mut body = gp.rules()[ri].body.clone();
            body.sort_unstable();
            body.dedup();
            body
        })
        .collect();
    key.sort_unstable();
    key.dedup();
    key
}

/// For each derived atom with rules, a hash of the set of its rules'
/// bodies, each taken as a set of literals: atoms whose rules have the same
/// bodies have the same hash. Zero for the other atoms.
fn body_set_hashes(gp: &GroundProgram, by_head: &RulesByHead) -> Vec<u64> {
    let (mut lits, mut bodies) = (Vec::new(), Vec::new());
    let mut hashes = vec![0; gp.atoms().len()];
    for (a, rules) in by_head.iter().enumerate() {
        if gp.kinds()[a] == AtomKind::Derived && !rules.is_empty() {
            hashes[a] = rules_hash(gp, rules, &mut lits, &mut bodies);
        }
    }
    hashes
}

/// A hash of [`rules_key`]'s key, computed without building it (`lits`
/// and `bodies` are scratch): equal keys have equal hashes.
fn rules_hash(
    gp: &GroundProgram,
    rules: &[usize],
    lits: &mut Vec<GLit>,
    bodies: &mut Vec<u64>,
) -> u64 {
    bodies.clear();
    for &ri in rules {
        lits.clear();
        lits.extend_from_slice(&gp.rules()[ri].body);
        // A strictly increasing body is a set already.
        if !lits.windows(2).all(|w| w[0] < w[1]) {
            lits.sort_unstable();
            lits.dedup();
        }
        bodies.push(lits.iter().fold(0u64, |h, &l| h.wrapping_add(l.mixed())));
    }
    bodies.sort_unstable();
    bodies.dedup();
    bodies.iter().fold(0u64, |h, &b| h.wrapping_add(mix(b)))
}

/// Keep only rules whose head the queries or evidence depend on, then
/// compact. Returns the new number of each atom ([`renumber`]).
pub(crate) fn restrict_to_relevant(gp: &mut GroundProgram) -> Vec<AtomId> {
    let by_head = gp.rules_by_head();
    let mut relevant = vec![false; gp.atoms().len()];
    let mut stack: Vec<AtomId> = gp.named_atoms().collect();
    while let Some(a) = stack.pop() {
        if relevant[a as usize] {
            continue;
        }
        relevant[a as usize] = true;
        for &ri in &by_head[a as usize] {
            for l in &gp.rules()[ri].body {
                if !relevant[l.atom() as usize] {
                    stack.push(l.atom());
                }
            }
        }
    }
    gp.retain_rules(|r| relevant[r.head as usize]);
    // The atoms relevant are the ones the rules kept, the queries and the
    // evidence name, those [`compact`] would mark.
    gp.keep_used(&relevant)
}

/// A derived atom whose only rule is `a :- f` for a fact `f` becomes the
/// random variable itself, where every use of `f` is such a rule: the
/// first of those atoms takes `f`'s place, and the others, true in exactly
/// the same worlds, are read as it.
///
/// An undirected edge written as two directed ones, `conn(X,Y) :-
/// edge(X,Y). conn(X,Y) :- edge(Y,X).`, is the case in point: `conn(a,b)`
/// and `conn(b,a)` both read `edge(a,b)` alone. Kept apart, a reachability
/// component over them reads no fact directly ([`crate::vtree`]'s
/// `nothing_to_order` then misses it), and its rewrite without recursion
/// ([`crate::ground::layout::eliminate`]) builds each path label twice, once per
/// direction, over different atoms of the same function; read as one
/// atom, the two directions have the same bodies and
/// [`merge_equal_atoms`] keeps one. A fact also read otherwise (negated,
/// with other literals, or observed) is left alone, so that a network
/// variable read through `v(t) :- sw. v(f) :- \+sw.` keeps its values as
/// atoms, queried or read by a queried cube too. A query of the fact and a
/// queried cube's positive read of it ([`queried_cubes`]) are not reads of
/// the model: they ask and read the atom that takes its place. A netlist that asks each gate's fault, and
/// each pair and triple of faults, so grounds to the program it grounds
/// to without its queries; 33 of fulladder16's gates read their faults
/// through atoms of their own otherwise, and its evidence took ten to
/// fifty times the pairs, more in one order of its output's bits than in
/// the other.
pub(crate) fn alias_fact_atoms(gp: &mut GroundProgram) {
    // A pass makes facts of the atoms that read a fact alone; an atom that
    // reads one of those alone, `conn(a,b) :- edge(a,b)` over `edge(a,b) :-
    // sw`, becomes a fact in the next.
    while alias_pass(gp) {}
    gp.compact();
}

/// One pass of [`alias_fact_atoms`]: whether it made a fact of an atom.
fn alias_pass(gp: &mut GroundProgram) -> bool {
    let n = gp.atoms().len();
    let by_head = gp.rules_by_head();
    // The atoms whose only rule reads one fact, positively, by the fact,
    // each fact's in the order of their numbers.
    let mut aliases: FxHashMap<AtomId, Vec<(AtomId, usize)>> = FxHashMap::default();
    for (a, heads) in by_head.iter().enumerate() {
        if gp.kinds()[a] != AtomKind::Derived || heads.len() != 1 {
            continue;
        }
        let ri = heads[0];
        if let [GLit::Pos(f)] = gp.rules()[ri].body[..]
            && let AtomKind::Fact(_) = gp.kinds()[f as usize]
        {
            aliases.entry(f).or_default().push((a as AtomId, ri));
        }
    }
    // The uses of each atom in the model: the reads of the rules but the
    // positive ones of the queried cubes, which with the queries are
    // `asked`, and the evidence, which the fact keeps its identity for. A
    // cube's negated read of a fact is a use: the fact is a variable whose
    // other value the cube reads.
    let cube = queried_cubes(gp);
    let mut uses = vec![0usize; n];
    let mut asked = vec![false; n];
    for r in gp.rules() {
        for l in &r.body {
            if cube[r.head as usize] && l.is_positive() {
                asked[l.atom() as usize] = true;
            } else {
                uses[l.atom() as usize] += 1;
            }
        }
    }
    let mut named = vec![false; n];
    for &(_, id, _) in &gp.evidence {
        if let Some(a) = id {
            uses[a as usize] += 1;
            named[a as usize] = true;
        }
    }
    for &(_, id, _) in &gp.queries {
        if let Some(a) = id {
            asked[a as usize] = true;
            named[a as usize] = true;
        }
    }
    let mut drop_rule = vec![false; gp.rules().len()];
    let mut into: Vec<AtomId> = (0..n as AtomId).collect();
    // The facts asked whose place an atom took, and that atom.
    let mut moved: FxHashMap<AtomId, AtomId> = FxHashMap::default();
    let (mut aliased, mut renamed) = (false, false);
    for (f, atoms) in aliases {
        if atoms.len() != uses[f as usize] {
            continue;
        }
        let AtomKind::Fact(p) = gp.kinds()[f as usize] else {
            unreachable!("aliases read facts")
        };
        let (first, ri) = atoms[0];
        gp.kinds_mut()[first as usize] = AtomKind::Fact(p);
        gp.kinds_mut()[f as usize] = AtomKind::Derived; // now unreferenced
        drop_rule[ri] = true;
        aliased = true;
        if asked[f as usize] {
            into[f as usize] = first;
            moved.insert(f, first);
            renamed = true;
        }
        for &(a, ri) in &atoms[1..] {
            if named[a as usize] {
                // A query or evidence names it: it keeps a rule, `a :- first`.
                gp.rules_mut()[ri].body[0] = GLit::Pos(first);
            } else {
                drop_rule[ri] = true;
            }
            into[a as usize] = first;
            renamed = true;
        }
    }
    if !aliased {
        return false;
    }
    let mut i = 0;
    gp.retain_rules(|_| {
        let keep = !drop_rule[i];
        i += 1;
        keep
    });
    if renamed {
        for r in gp.rules_mut() {
            for l in &mut r.body {
                *l = GLit::new(into[l.atom() as usize], l.is_positive());
            }
        }
    }
    for (_, id, _) in &mut gp.queries {
        if let Some(a) = id
            && let Some(&first) = moved.get(a)
        {
            *a = first;
        }
    }
    true
}

#[cfg(test)]
#[path = "tests/simplify.rs"]
mod tests;
