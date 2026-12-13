//! The ground program, the one representation every pass after the
//! engine reads and rewrites: atoms, their kinds, rules, queries and
//! evidence, with the indexes the passes share.

use std::collections::TryReserveError;
use std::fmt;
use std::sync::{Arc, OnceLock};

use rustc_hash::FxHashSet;

use crate::by_hash::ByHash;
use crate::eval::Count;
use crate::syntax::{Atom, Name};

use super::structure::Structure;
use super::{Conditioned, Decisions, Defined, Encoding, GroundOptions};

/// Index of a ground atom in [`GroundProgram::atoms`].
pub(crate) type AtomId = u32;

/// A ground body literal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum GLit {
    Pos(AtomId),
    Neg(AtomId),
}

impl GLit {
    pub fn atom(self) -> AtomId {
        match self {
            GLit::Pos(a) | GLit::Neg(a) => a,
        }
    }
    pub fn is_positive(self) -> bool {
        matches!(self, GLit::Pos(_))
    }
    /// The literal of the other sign on the same atom.
    pub fn negated(self) -> GLit {
        match self {
            GLit::Pos(a) => GLit::Neg(a),
            GLit::Neg(a) => GLit::Pos(a),
        }
    }
    /// The literal of `atom` that is true where `atom` is `positive`.
    pub(crate) fn new(atom: AtomId, positive: bool) -> GLit {
        if positive {
            GLit::Pos(atom)
        } else {
            GLit::Neg(atom)
        }
    }
    /// The literal's bits mixed ([`mix`]), its share of a hash of a set of
    /// literals that does not depend on their order.
    pub(crate) fn mixed(self) -> u64 {
        mix(u64::from(self.atom()) << 1 | u64::from(self.is_positive()))
    }
}

/// `x`'s bits mixed (splitmix64): a hash of a set is the sum of its
/// members' mixes, which does not depend on their order.
pub(crate) fn mix(x: u64) -> u64 {
    let mut z = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// `head :- body` with all atoms ground. An empty body is a certain fact.
///
/// A rule of `pairs` stands for the rules `head :- a, b` of each pair of
/// its body's literals, `a` before `b`, ordered by `a` and then by `b`:
/// three or more positive literals, of which the rule holds where two do.
/// A link holds so where more than one of a set's copies does
/// ([`crate::indicators`]); a rule per pair was most of the rules of a
/// network read through clause tables.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GroundRule {
    pub head: AtomId,
    pub body: Vec<GLit>,
    pub pairs: bool,
}

impl GroundRule {
    /// The rule `head :- body`.
    pub(crate) fn new(head: AtomId, body: Vec<GLit>) -> Self {
        GroundRule {
            head,
            body,
            pairs: false,
        }
    }

    /// Head `head` of a chain of switches, an annotated disjunction lowered
    /// ([`super::front::normalize::chain_weights`]): true where `chain` holds, its
    /// context and the switches before false, and its own `switch` true,
    /// which joins the chain false. The last head of a chain of no mass of
    /// no head has none.
    pub(crate) fn link(head: AtomId, chain: &mut Vec<GLit>, switch: Option<AtomId>) -> Self {
        let mut body = chain.clone();
        if let Some(s) = switch {
            body.push(GLit::Pos(s));
            chain.push(GLit::Neg(s));
        }
        GroundRule::new(head, body)
    }

    /// The rules the rule stands for: itself, or one per pair.
    pub(crate) fn clauses(&self) -> usize {
        if self.pairs {
            self.body.len() * (self.body.len() - 1) / 2
        } else {
            1
        }
    }

    /// The bodies of the rules the rule stands for, in their order.
    pub(crate) fn bodies(&self) -> impl Iterator<Item = RuleBody<'_>> {
        let pairs = self.pairs.then(|| {
            self.body.iter().enumerate().flat_map(|(j, &a)| {
                self.body[j + 1..]
                    .iter()
                    .map(move |&b| RuleBody::Pair([a, b]))
            })
        });
        let whole = (!self.pairs).then_some(RuleBody::Whole(&self.body));
        pairs.into_iter().flatten().chain(whole)
    }
}

/// A body of the rules a rule stands for ([`GroundRule::bodies`]): the
/// rule's own, or one of its pairs.
pub(crate) enum RuleBody<'a> {
    Whole(&'a [GLit]),
    Pair([GLit; 2]),
}

impl std::ops::Deref for RuleBody<'_> {
    type Target = [GLit];
    fn deref(&self) -> &[GLit] {
        match self {
            RuleBody::Whole(body) => body,
            RuleBody::Pair(pair) => pair,
        }
    }
}

/// The ground rules kept so far, each once, by hash, each by its index in
/// the rules. A rule is kept without a second copy of it: a set of the
/// rules themselves cost a copy of each, ace_blockmap_22_03's 182 k
/// deterministic rows among them ([`super::front::table_route`]).
#[derive(Default)]
pub(super) struct KeptRules {
    by_hash: ByHash,
    /// Per rule kept, its index in the rules.
    kept: Vec<u32>,
}

impl KeptRules {
    /// Room for `n` rules kept.
    pub(super) fn with_capacity(n: usize) -> Self {
        KeptRules {
            by_hash: ByHash::with_capacity(n),
            kept: Vec::with_capacity(n),
        }
    }

    /// Whether `rule` is none of the rules kept, which are rules of
    /// `rules`; where it is none, it is kept as the next of `rules`, which
    /// the caller pushes it onto.
    pub(super) fn keep(&mut self, rules: &[GroundRule], rule: &GroundRule) -> bool {
        use std::hash::BuildHasher;
        let KeptRules { by_hash, kept } = self;
        let h = rustc_hash::FxBuildHasher.hash_one(rule);
        let (_, new) = by_hash.find_or_push(h, |k| rules[kept[k as usize] as usize] == *rule);
        if new {
            kept.push(rules.len() as u32);
        }
        new
    }
}

/// A fact's weights, true and false. They sum to one, and each is a number
/// of its own: the weight false is not taken as `1 - p` from the weight
/// true. A switch of an annotated disjunction is true with `p_i / S_i` and
/// false with `S_{i+1} / S_i` ([`super::front::normalize::chain_weights`]), and where the heads after
/// head `i` hold under the rounding of `p_i / S_i` against one, `1 - p_i /
/// S_i` is zero and their mass is lost.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Prob {
    /// The weight of the fact true, its probability.
    pub(crate) p: f64,
    /// The weight of the fact false.
    pub(crate) not: f64,
}

impl Prob {
    /// A fact of probability one half.
    pub(crate) const HALF: Prob = Prob { p: 0.5, not: 0.5 };
    /// A certain fact.
    pub(crate) const TRUE: Prob = Prob { p: 1.0, not: 0.0 };
    /// An impossible fact.
    pub(crate) const FALSE: Prob = Prob { p: 0.0, not: 1.0 };

    /// The weights of a fact of probability `p`: `p` and `1 - p`.
    pub(crate) fn new(p: f64) -> Prob {
        Prob { p, not: 1.0 - p }
    }

    /// The weight of the fact's literal, positive or negative.
    pub(crate) fn of(self, positive: bool) -> f64 {
        if positive { self.p } else { self.not }
    }

    /// The weights of the fact's literal: these for the fact, swapped for
    /// its negation.
    pub(crate) fn literal(self, positive: bool) -> Prob {
        if positive {
            self
        } else {
            Prob {
                p: self.not,
                not: self.p,
            }
        }
    }

    /// The weights of a conjunction of independent literals of weights
    /// `literals` (each the literal's weight and its negation's): their
    /// product, and its complement as the sum over `k` of the product of
    /// the first `k` literals' weights times the negation of literal `k + 1`,
    /// which `1 - p` would lose where `p` is near one.
    pub(crate) fn cube(literals: impl IntoIterator<Item = Prob>) -> Prob {
        let mut out = Prob::TRUE;
        for l in literals {
            out.not += out.p * l.not;
            out.p *= l.p;
        }
        out
    }

    /// The weights of a fact true where either of two independent facts of
    /// weights `self` and `other` is, as two facts of one atom make it:
    /// false where both are.
    pub(crate) fn either(self, other: Prob) -> Prob {
        Prob {
            p: self.p * (other.p + other.not) + self.not * other.p,
            not: self.not * other.not,
        }
    }

    /// The bits of both weights, a key that tells two facts apart where
    /// either weight differs.
    pub(crate) fn bits(self) -> (u64, u64) {
        (self.p.to_bits(), self.not.to_bits())
    }
}

/// What kind of ground atom an [`AtomId`] denotes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum AtomKind {
    /// A probabilistic fact (a Boolean random variable) with these weights.
    Fact(Prob),
    /// Defined by the rules whose head it is. No rules means false.
    Derived,
}

/// A propositional probabilistic logic program.
#[derive(Clone, Debug)]
pub struct GroundProgram {
    /// Ground atoms; the index is the `AtomId`. The atoms, their kinds
    /// and the rules change only through the methods below, which keep
    /// `structure` the structure of the program as it is.
    atoms: Vec<Atom>,
    kinds: Vec<AtomKind>,
    rules: Vec<GroundRule>,
    /// Queries `(atom, id, positive)`. A query on an impossible atom is
    /// recorded as `None` with its display atom, so the caller can report
    /// probability zero (or one for a negative query).
    pub(crate) queries: Vec<(Atom, Option<AtomId>, bool)>,
    /// Evidence `(atom, value)`. An impossible atom observed true is kept as
    /// `None` and makes the evidence inconsistent.
    pub evidence: Vec<(Atom, Option<AtomId>, bool)>,
    /// The query the evidence asks, `(atom, positive)`: where the program
    /// asked one query and observed nothing, and observing it fixes or
    /// merges a fact, the grounder observes the query instead, and the
    /// probability of the evidence answers it
    /// (`super::finish::condition::observe_lone_query`).
    pub(crate) observed_query: Option<(Atom, bool)>,
    /// How the program reads derived atoms through variables of their own
    /// ([`crate::indicators`]); empty for a program as grounded.
    pub encoding: Encoding,
    /// The factor of `P(e)` the program no longer counts, which `P(q, e)`
    /// lost too: the product of what each conditioning on the evidence
    /// took out (`condition`), a half for each fact `defined` eliminated,
    /// and a two for each separator copy (`fact_copies`). One where
    /// nothing was taken out.
    pub weight: Count,
    /// What the grounder's rewrites made of the program.
    pub stats: GroundStats,
    /// The options the program was ground under, which the layout
    /// rewrites finish it again with (`without_linear_recursion`,
    /// `guarded`) and the query split restricts it under (`restricted`).
    /// They are the program's rather than the solver's: a differential
    /// test grounds under options of its own and solves the program
    /// under the default ones (`solve_ground`).
    pub(super) options: GroundOptions,
    /// The names starting with `$`, as the grounder names its own atoms,
    /// that the source program defines itself, as a program the grounder
    /// printed does (`--ground`): the program's atoms, which
    /// [`super::finish::simplify::merge_equal_atoms`] leaves to the merge that
    /// knows the exclusive sets. Empty for nearly every program.
    pub(crate) written: Arc<FxHashSet<Name>>,
    /// The program's structure where it was computed or kept since the
    /// program last changed ([`GroundProgram::structure`]); every method
    /// that changes the atoms, their kinds or the rules empties it.
    structure: OnceLock<Arc<Structure>>,
}

/// What the grounder's rewrites made of a program, for `--stats`; the
/// rewrites that make atoms number them from their counts here.
#[derive(Clone, Debug, Default)]
pub struct GroundStats {
    /// The atoms and rules of the program as the grounder's front end wrote
    /// it, before `finish`'s passes simplified it.
    pub as_ground: (usize, usize),
    /// The predicates, as `name/arity`, whose right-linear recursion was
    /// grounded from its bound end (`linear`).
    pub from_bound_end: Vec<String>,
    /// How many body literals the grounder's walks entered, over every
    /// grounding it tried, kept or given up (`engine`): the work of
    /// grounding, counted as it does not hang on the machine, which a join
    /// that scans a relation for each new tuple makes grow with the square
    /// of a loop's length.
    pub walked: u64,
    /// How many tables the top-down resolution made and how many literals
    /// it resolved, where the program kept was resolved from its queries
    /// (`engine::topdown`).
    pub top_down: (usize, u64),
    /// How many keys (level, rank) the grounder completed, where it
    /// grounded the recursive strata level by level, and how many atoms
    /// it proved constant as their keys completed (`engine`).
    pub levels: usize,
    pub constants: usize,
    /// How many views the grounder replaced by their bodies in their
    /// readers (`inline`).
    pub inlined: usize,
    /// How many of the atoms inlined were of a recursive predicate, a
    /// chain (`inline`).
    pub chained: usize,
    /// How many links the bodies wider than a layout reads well were
    /// written as chains of (`vtree::chained`).
    pub links: usize,
    /// How many derived atoms the grounder merged, after the views, into an
    /// earlier atom with the same rules or proved equal in function
    /// (`aig::reduce`).
    pub merged: usize,
    /// How many derived atoms that merge took out of the program: those it
    /// merged and those its merges and constants left settled or unread.
    pub reduced: usize,
    /// What the search for gates equal in function did (`aig`).
    pub swept: super::SweepStats,
    /// How many tables the grounder wrote as noisy-ors (`noisy_or`).
    pub noisy_or: usize,
    /// How many variables held as bits the grounder wrote as tables over
    /// their values (`values`).
    pub values: usize,
    /// How many negated derived atoms the grounder unfolded under the
    /// rules that read them, rules dropped among them (`negation`).
    pub unfolded: usize,
    /// How many facts the grounder made to read choices through, one per
    /// context (`contexts`).
    pub contexts: usize,
    /// How many atoms the grounder made conditioned on the fact literals
    /// that guard their reads (`guards`).
    pub guarded: usize,
    /// How many atoms the grounder made composing chains of steps
    /// (`steps`).
    pub stepped: usize,
    /// The atoms of each linear recursive component written without
    /// recursion (`eliminate`), in the order they were eliminated: the `K`
    /// of a label `'$via'(T,H,K)` counts the first atoms of its
    /// component's order.
    pub eliminated: Vec<Vec<Atom>>,
    /// What the last conditioning on the evidence fixed and merged
    /// (`condition`).
    pub conditioned: Conditioned,
    /// Observations dropped, which no query shares a fact with and which
    /// a world was found to satisfy (`detach`). The program's `weight`
    /// leaves their probability out, so it is not the evidence's where
    /// any was dropped.
    pub detached: usize,
    /// The elimination of the facts of probability one half that the
    /// clauses define, where the program is a CNF over its facts
    /// (`defined`).
    pub defined: Option<Defined>,
    /// The vtree the guards' cubes give, where the grounder read facts as
    /// guards (`guards`), which `decision` lays out.
    pub decisions: Option<Arc<Decisions>>,
}

impl Default for GroundProgram {
    fn default() -> Self {
        GroundProgram {
            atoms: Vec::new(),
            kinds: Vec::new(),
            rules: Vec::new(),
            queries: Vec::new(),
            evidence: Vec::new(),
            observed_query: None,
            encoding: Encoding::default(),
            weight: Count::ONE,
            stats: GroundStats::default(),
            options: GroundOptions::default(),
            written: Arc::default(),
            structure: OnceLock::new(),
        }
    }
}

impl GroundProgram {
    pub fn num_atoms(&self) -> usize {
        self.atoms.len()
    }
    /// How many queries the program asks, a `query(\+a)` among them, and
    /// the one its evidence asks (`observed_query`).
    pub fn num_queries(&self) -> usize {
        self.queries.len() + usize::from(self.observed_query.is_some())
    }
    /// How many of the ground atoms are probabilistic facts.
    pub fn num_facts(&self) -> usize {
        self.kinds
            .iter()
            .filter(|k| matches!(k, AtomKind::Fact(_)))
            .count()
    }
    /// How many of the ground atoms are derived.
    pub fn num_derived(&self) -> usize {
        self.num_atoms() - self.num_facts()
    }
    pub fn is_fact(&self, a: AtomId) -> bool {
        matches!(self.kinds[a as usize], AtomKind::Fact(_))
    }
    /// The probabilistic facts with their weights.
    pub(crate) fn facts(&self) -> impl Iterator<Item = (AtomId, Prob)> + '_ {
        self.kinds.iter().enumerate().filter_map(|(i, k)| match k {
            AtomKind::Fact(p) => Some((i as AtomId, *p)),
            AtomKind::Derived => None,
        })
    }
    /// The ground rules and their body literals, counted together.
    pub(crate) fn size(&self) -> usize {
        self.rules.iter().map(|r| 1 + r.body.len()).sum()
    }
    /// The program's structure ([`Structure`]): the one it keeps, else
    /// computed anew and kept, so that `auto` and the rewrites do not
    /// compute it again. What it keeps is the structure of the program as
    /// it is: every method that changes the atoms, their kinds or the
    /// rules drops it.
    pub(crate) fn structure(&self) -> Arc<Structure> {
        let s = self.structure.get_or_init(|| Arc::new(Structure::of(self)));
        debug_assert!(s.fits(self), "a structure kept past a change");
        Arc::clone(s)
    }
    /// Keeps `structure`, which a pass computed for the program as it is
    /// now, for [`GroundProgram::structure`].
    pub(crate) fn keep_structure(&mut self, structure: Arc<Structure>) {
        debug_assert!(structure.fits(self), "the structure of another program");
        self.structure = OnceLock::from(structure);
    }
    /// A program of the atoms `atoms`, of kinds `kinds`, and the rules
    /// `rules`, with no queries or evidence yet.
    pub(crate) fn new(atoms: Vec<Atom>, kinds: Vec<AtomKind>, rules: Vec<GroundRule>) -> Self {
        assert_eq!(atoms.len(), kinds.len(), "an atom without its kind");
        GroundProgram {
            atoms,
            kinds,
            rules,
            ..GroundProgram::default()
        }
    }
    /// The ground atoms; the index is the atom's `AtomId`.
    pub fn atoms(&self) -> &[Atom] {
        &self.atoms
    }
    /// The kind of each atom.
    pub(crate) fn kinds(&self) -> &[AtomKind] {
        &self.kinds
    }
    /// The ground rules.
    pub fn rules(&self) -> &[GroundRule] {
        &self.rules
    }
    /// The rules to change, the structure kept dropped.
    pub(crate) fn rules_mut(&mut self) -> &mut Vec<GroundRule> {
        self.structure.take();
        &mut self.rules
    }
    /// The kinds to change, the structure kept dropped.
    pub(crate) fn kinds_mut(&mut self) -> &mut [AtomKind] {
        self.structure.take();
        &mut self.kinds
    }
    /// Adds the atom `atom` of kind `kind`; its number.
    pub(crate) fn push_atom(&mut self, atom: Atom, kind: AtomKind) -> AtomId {
        self.structure.take();
        self.atoms.push(atom);
        self.kinds.push(kind);
        (self.atoms.len() - 1) as AtomId
    }
    /// Room for `n` more atoms, or `Err` where the allocator refuses it.
    pub(crate) fn try_reserve_atoms(&mut self, n: usize) -> Result<(), TryReserveError> {
        self.atoms.try_reserve_exact(n)?;
        self.kinds.try_reserve_exact(n)
    }
    /// Room for `atoms` more atoms and `rules` more rules.
    pub(crate) fn reserve(&mut self, atoms: usize, rules: usize) {
        self.atoms.reserve_exact(atoms);
        self.kinds.reserve_exact(atoms);
        self.rules.reserve_exact(rules);
    }
    /// The room and the length of the atoms, their kinds and the rules.
    #[cfg(test)]
    pub(crate) fn room(&self) -> [(&'static str, usize, usize); 3] {
        [
            ("atoms", self.atoms.capacity(), self.atoms.len()),
            ("kinds", self.kinds.capacity(), self.kinds.len()),
            ("rules", self.rules.capacity(), self.rules.len()),
        ]
    }
    /// The structure kept, where there is one.
    #[cfg(test)]
    pub(crate) fn kept_structure(&self) -> Option<&Arc<Structure>> {
        self.structure.get()
    }
    /// Keeps the rules `keep` holds of, the structure kept dropped where
    /// that drops a rule.
    pub(crate) fn retain_rules(&mut self, keep: impl FnMut(&GroundRule) -> bool) {
        let n = self.rules.len();
        self.rules.retain(keep);
        if self.rules.len() < n {
            self.structure.take();
        }
    }
    /// Drops the rules `dropped` marks by index, puts the rules of
    /// `before[ri]` before rule `ri`, and adds `added` after the rest.
    pub(crate) fn replace_rules(
        &mut self,
        dropped: &[bool],
        mut before: rustc_hash::FxHashMap<usize, Vec<GroundRule>>,
        added: impl IntoIterator<Item = GroundRule>,
    ) {
        let old = std::mem::take(self.rules_mut());
        let mut rules = Vec::with_capacity(old.len());
        for (ri, r) in old.into_iter().enumerate() {
            if let Some(new) = before.remove(&ri) {
                rules.extend(new);
            }
            if !dropped[ri] {
                rules.push(r);
            }
        }
        rules.extend(added);
        self.rules = rules;
    }
    /// Renumbers the atoms so that only those that rules, queries or
    /// evidence name remain, in their order. Returns the new number of
    /// each atom ([`GroundProgram::renumber`]).
    pub(crate) fn compact(&mut self) -> Vec<AtomId> {
        let mut used = vec![false; self.atoms.len()];
        for r in &self.rules {
            used[r.head as usize] = true;
            for l in &r.body {
                used[l.atom() as usize] = true;
            }
        }
        for a in self.named_atoms().collect::<Vec<_>>() {
            used[a as usize] = true;
        }
        self.keep_used(&used)
    }
    /// Keeps the atoms `used` marks, in their order, and drops the others
    /// ([`GroundProgram::renumber`]). Returns the new number of each atom.
    pub(crate) fn keep_used(&mut self, used: &[bool]) -> Vec<AtomId> {
        let n = self.atoms.len();
        let order: Vec<AtomId> = (0..n as AtomId).filter(|&a| used[a as usize]).collect();
        // Every atom used keeps its number, and the rules are left as they
        // are rather than rewritten literal by literal to themselves.
        if order.len() == n {
            return order;
        }
        self.renumber(&order)
    }
    /// Numbers the atoms of `order` by their place in it and drops the
    /// others, which no rule, query or evidence may name. Returns the new
    /// number of each atom, `AtomId::MAX` for one dropped.
    pub(crate) fn renumber(&mut self, order: &[AtomId]) -> Vec<AtomId> {
        self.structure.take();
        let mut map = vec![u32::MAX; self.atoms.len()];
        let mut atoms = Vec::with_capacity(order.len());
        let mut kinds = Vec::with_capacity(order.len());
        for &a in order {
            map[a as usize] = atoms.len() as AtomId;
            atoms.push(std::mem::take(&mut self.atoms[a as usize]));
            kinds.push(self.kinds[a as usize]);
        }
        let m = |a: AtomId| map[a as usize];
        for r in &mut self.rules {
            r.head = m(r.head);
            for l in &mut r.body {
                *l = GLit::new(m(l.atom()), l.is_positive());
            }
        }
        for (_, id, _) in self.queries.iter_mut().chain(&mut self.evidence) {
            *id = id.map(m);
        }
        self.atoms = atoms;
        self.kinds = kinds;
        map
    }
    /// The program without its rules and the structure they have, for a
    /// rewrite that writes every rule anew ([`crate::indicators::introduce`]).
    pub(crate) fn without_rules(&self) -> GroundProgram {
        let GroundProgram {
            atoms,
            kinds,
            rules: _,
            queries,
            evidence,
            observed_query,
            encoding,
            weight,
            stats,
            options,
            written,
            structure: _,
        } = self;
        GroundProgram {
            atoms: atoms.clone(),
            kinds: kinds.clone(),
            rules: Vec::new(),
            queries: queries.clone(),
            evidence: evidence.clone(),
            observed_query: observed_query.clone(),
            encoding: encoding.clone(),
            weight: *weight,
            stats: stats.clone(),
            options: *options,
            written: Arc::clone(written),
            structure: OnceLock::new(),
        }
    }
    /// Gives back the room the program's lists hold past their lengths,
    /// which a rewrite that grew them by doubling leaves, where the
    /// compile holds the program to its end ([`crate::indicators::introduce`]).
    pub(crate) fn shrink_to_fit(&mut self) {
        self.atoms.shrink_to_fit();
        self.kinds.shrink_to_fit();
        self.rules.shrink_to_fit();
        self.queries.shrink_to_fit();
        self.evidence.shrink_to_fit();
        self.encoding.indicators.shrink_to_fit();
        self.encoding.codes.shrink_to_fit();
        self.encoding.siblings.shrink_to_fit();
        self.encoding.segments.shrink_to_fit();
    }
    /// The fact literal each atom stands for where it is a copy of a fact:
    /// an atom whose one rule reads one fact, `g :- f` or `g :- \+f`, as the
    /// conditioning on the evidence makes of facts it finds equal
    /// (`condition`). `None` for every other atom.
    pub(crate) fn copies_of_facts(&self) -> Vec<Option<GLit>> {
        let mut rules = vec![0u32; self.num_atoms()];
        let mut one_fact = vec![None; self.num_atoms()];
        for r in &self.rules {
            rules[r.head as usize] += 1;
            one_fact[r.head as usize] = match &r.body[..] {
                &[l] if self.is_fact(l.atom()) => Some(l),
                _ => None,
            };
        }
        rules
            .iter()
            .zip(one_fact)
            .map(|(&k, one)| one.filter(|_| k == 1))
            .collect()
    }
    /// Rules grouped by head: `by_head[a]` lists the indices into `rules`
    /// of `a`'s rules, in their order.
    pub(crate) fn rules_by_head(&self) -> RulesByHead {
        Lists::new(self.atoms.len(), || {
            self.rules
                .iter()
                .enumerate()
                .map(|(i, r)| (r.head as usize, i))
        })
    }

    /// The rules reading each atom, once per literal, in rule order: `f`
    /// of each rule's index and the literal ([`Lists`]).
    pub(crate) fn readers<T: Copy>(&self, f: impl Fn(u32, GLit) -> T) -> Lists<T> {
        let f = &f;
        Lists::new(self.atoms.len(), || {
            self.rules.iter().enumerate().flat_map(move |(i, r)| {
                r.body
                    .iter()
                    .map(move |&l| (l.atom() as usize, f(i as u32, l)))
            })
        })
    }

    /// The atoms the queries and the evidence name, which keep their
    /// identity: the printed program defines them.
    pub(crate) fn named_atoms(&self) -> impl Iterator<Item = AtomId> + '_ {
        self.queries
            .iter()
            .chain(&self.evidence)
            .filter_map(|&(_, id, _)| id)
    }
}

/// The rules of each atom as head, as indices into [`GroundProgram::rules`]
/// in their order ([`GroundProgram::rules_by_head`]).
pub(crate) type RulesByHead = Lists<usize>;

/// Lists of items for the keys `0..n`, held in one vector, each key's
/// items a range of it. A vector per key cost an allocation for every key
/// with items each time the lists were made: ace_blockmap_22_03's 586 k
/// in its nine groupings of the rules by head.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Lists<T> {
    /// Where each key's items start in `items`, and where they end.
    start: Vec<usize>,
    items: Vec<T>,
}

impl<T: Copy> Lists<T> {
    /// The lists of the `n` keys of the `(key, item)` pairs that `pairs`
    /// yields, each key's items in the order they come. `pairs` is called
    /// twice: once to count each key's items and once to place them.
    pub(crate) fn new<I: Iterator<Item = (usize, T)>>(n: usize, pairs: impl Fn() -> I) -> Self {
        // Each key's count at the place after its own, summed into where
        // its items start, then each item put at its key's next place,
        // which leaves each key's start where the next key's items start,
        // shifted back by one place.
        let mut start = vec![0usize; n + 1];
        pairs().for_each(|(k, _)| start[k + 1] += 1);
        for k in 0..n {
            start[k + 1] += start[k];
        }
        let Some((_, first)) = pairs().next() else {
            return Lists {
                start,
                items: Vec::new(),
            };
        };
        let mut items = vec![first; start[n]];
        pairs().for_each(|(k, t)| {
            let at = &mut start[k];
            items[*at] = t;
            *at += 1;
        });
        start.copy_within(0..n, 1);
        start[0] = 0;
        Lists { start, items }
    }

    /// Each key's items, key by key.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &[T]> + '_ {
        self.start.windows(2).map(|w| &self.items[w[0]..w[1]])
    }
}

/// No keys.
impl<T> Default for Lists<T> {
    fn default() -> Self {
        Lists {
            start: vec![0],
            items: Vec::new(),
        }
    }
}

impl<T> std::ops::Index<usize> for Lists<T> {
    type Output = [T];

    fn index(&self, k: usize) -> &[T] {
        &self.items[self.start[k]..self.start[k + 1]]
    }
}

impl fmt::Display for GroundProgram {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The order each linear recursive component was eliminated in, which
        // the labels' `K` counts in (`eliminate`), as a comment.
        for order in &self.stats.eliminated {
            f.write_str("% eliminated in this order:")?;
            for a in order {
                write!(f, " {a}")?;
            }
            writeln!(f)?;
        }
        for (a, p) in self.facts() {
            writeln!(f, "{}::{}.", p.p, self.atoms[a as usize])?;
        }
        // A rule of pairs is printed as the rules it stands for.
        for (head, body) in self
            .rules
            .iter()
            .flat_map(|r| r.bodies().map(|body| (r.head, body)))
        {
            write!(f, "{}", self.atoms[head as usize])?;
            if !body.is_empty() {
                f.write_str(" :- ")?;
                for (i, l) in body.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    match l {
                        GLit::Pos(a) => write!(f, "{}", self.atoms[*a as usize])?,
                        GLit::Neg(a) => write!(f, "\\+{}", self.atoms[*a as usize])?,
                    }
                }
            }
            writeln!(f, ".")?;
        }
        // A derived atom without rules is false, and so is an impossible
        // atom a query or the evidence names: `a :- fail.` says so, since
        // a program that asks for a predicate without clauses is refused.
        let mut defined = vec![false; self.atoms.len()];
        for r in &self.rules {
            defined[r.head as usize] = true;
        }
        for (a, kind) in self.kinds.iter().enumerate() {
            if matches!(kind, AtomKind::Derived) && !defined[a] {
                writeln!(f, "{} :- fail.", self.atoms[a])?;
            }
        }
        let mut impossible = rustc_hash::FxHashSet::default();
        for (a, id, _) in self.evidence.iter().chain(&self.queries) {
            if id.is_none() && impossible.insert(a) {
                writeln!(f, "{a} :- fail.")?;
            }
        }
        for (a, id, v) in &self.evidence {
            let a = id
                .map(|i| self.atoms[i as usize].clone())
                .unwrap_or_else(|| a.clone());
            writeln!(f, "evidence({a},{v}).")?;
        }
        // A query whose fact another atom took the place of
        // ([`super::finish::simplify::alias_fact_atoms`]) asks that atom, under its
        // own name.
        let mut asked = rustc_hash::FxHashSet::default();
        for (a, id, _) in &self.queries {
            if let Some(i) = id
                && self.atoms[*i as usize] != *a
                && asked.insert(a)
            {
                writeln!(f, "{a} :- {}.", self.atoms[*i as usize])?;
            }
        }
        for (a, id, positive) in &self.queries {
            let a = match id {
                Some(i) if !asked.contains(a) => self.atoms[*i as usize].clone(),
                _ => a.clone(),
            };
            if *positive {
                writeln!(f, "query({a}).")?;
            } else {
                writeln!(f, "query(\\+{a}).")?;
            }
        }
        Ok(())
    }
}

/// A program of facts of probabilities `facts`, atoms 0 on, and after
/// them `derived` derived atoms with the rules `rules`, the atoms of
/// `evidence` observed: the unit tests' programs.
#[cfg(test)]
pub(super) fn test_program(
    facts: &[f64],
    derived: usize,
    rules: &[(AtomId, &[GLit])],
    evidence: &[(AtomId, bool)],
) -> GroundProgram {
    let kinds: Vec<AtomKind> = facts
        .iter()
        .map(|&p| AtomKind::Fact(Prob::new(p)))
        .chain(std::iter::repeat_n(AtomKind::Derived, derived))
        .collect();
    GroundProgram {
        atoms: vec![Atom::default(); kinds.len()],
        kinds,
        rules: rules
            .iter()
            .map(|&(h, body)| GroundRule::new(h, body.to_vec()))
            .collect(),
        evidence: evidence
            .iter()
            .map(|&(a, v)| (Atom::default(), Some(a), v))
            .collect(),
        ..GroundProgram::default()
    }
}
