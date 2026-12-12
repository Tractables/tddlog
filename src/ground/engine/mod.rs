//! Stratified semi-naive bottom-up grounding.
//!
//! Every switch atom is assumed true, so the fixpoint computes the atoms that
//! are true in at least one possible world. Along the way each successful rule
//! instantiation is recorded as a ground rule. A negative literal over a lower
//! stratum is kept when its atom is possible and dropped (as true) otherwise.
//!
//! A program that no demand makes safe is resolved top-down instead
//! ([`topdown`]), and its ground rules grounded here.

use std::fmt;
use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHashSet};

use super::normalize::{Facts, NormProgram, Weights};
use super::schedule::literal_vars;
use super::{AtomId, GLit, GroundProgram, GroundRule, Prob};
use crate::syntax::{Args, Atom, Clause, Literal, Name, Term};

mod builtins;
mod compile;
mod levels;
mod lists;
mod output;
mod relation;
mod terms;
pub(super) mod topdown;
mod walk;

use builtins::callable;
use compile::{Arg, ILit, IRule, compile_rule, schedule_rule};
use levels::{ByLevel, Key, Levels, evaluate_by_levels, level_of, levels};
pub(super) use lists::not_a_list;
use output::{assemble_program, resolve_queries_and_evidence};
use relation::Relation;
use terms::{Interner, MAX_DEPTH, Terms, Val};
use walk::{FromDelta, Walk, eval_rule};

#[derive(Debug, Clone, PartialEq)]
pub enum GroundError {
    Unsupported(String),
    /// A rule is not range restricted or a negative/comparison literal has an
    /// unbound variable.
    Unsafe(String),
    /// The grounding outgrew the size it was allowed (`ground_normalized`),
    /// which only a grounding weighed against another is given.
    OverBound,
    /// The allocator refused the memory the grounding grew by.
    OutOfMemory,
    /// The grounding built a term deeper than `MAX_DEPTH`: it builds ever
    /// deeper terms, as `nat(s(X)) :- nat(X)` does, and would not end.
    Unbounded(String),
    /// A findall that the grounder cannot list as ProbLog does, whichever
    /// way the program is ground (the grounder's `terms` module).
    Refused(String),
    /// A query, an observation or a call of a predicate that has no
    /// clauses, which ProbLog refuses too (the grounder's `terms` module).
    NoClauses(String),
    /// An arithmetic function undefined at its arguments (a division by
    /// zero, an integer past 64 bits), or a term that is no arithmetic
    /// function, where ProbLog stops with an ArithmeticError.
    Arithmetic(String),
}

impl fmt::Display for GroundError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GroundError::Unsupported(s) => write!(f, "unsupported: {s}"),
            GroundError::Unsafe(s) => write!(f, "unsafe rule: {s}"),
            GroundError::OverBound => f.write_str("the grounding outgrew its bound"),
            GroundError::OutOfMemory => f.write_str("the grounding ran out of memory"),
            GroundError::Unbounded(s) => write!(
                f,
                "the grounding does not end: it builds terms deeper than {MAX_DEPTH}, as {s}"
            ),
            GroundError::Refused(s) => write!(f, "unsupported findall: {s}"),
            GroundError::NoClauses(s) => write!(f, "no clauses for {s}"),
            GroundError::Arithmetic(s) => write!(f, "arithmetic error: {s}"),
        }
    }
}

impl std::error::Error for GroundError {}

impl GroundError {
    /// Whether the error can be raised by a binding of a rule's variables,
    /// one that ProbLog stops on only where its queries call it: an
    /// arithmetic error; ProbLog's call mode error of `=..` on what is no
    /// list of an atom and arguments, and of a findall whose result is
    /// bound to no list; its type error of call/N of a number; no clauses
    /// for a goal called through call/N; a probability bound to what is no
    /// number in [0, 1], or whose heads sum past one. (These are kept in
    /// the variants that also carry what is refused whatever the binding,
    /// which a top-down resolution raises too.)
    pub(super) fn of_a_binding(&self) -> bool {
        matches!(
            self,
            GroundError::Arithmetic(_)
                | GroundError::Unsupported(_)
                | GroundError::Refused(_)
                | GroundError::NoClauses(_)
        )
    }
}

type PredId = u32;

/// What a body literal of a counted rule contributes to a derivation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    None,
    Atom(AtomId),
    Neg(AtomId),
    /// The rank of the solution of a list predicate that enumerates them.
    Rank(u32),
}

/// A derivation of an atom of a predicate a findall reads, the last step
/// of its proofs: its body as kept, its clause's group, the number of the
/// walk that found it, and its body's parts in the clause's order.
#[derive(Debug)]
struct Derivation {
    body: Vec<GLit>,
    group: u32,
    stamp: u32,
    parts: Vec<Part>,
}

struct Pred<'a> {
    name: &'a Name,
    arity: usize,
    switch: Option<Weights>,
    /// The facts of a predicate given by ground facts alone, its atoms.
    facts: Option<&'a Facts>,
    /// A magic-set control predicate: grounded, never emitted.
    control: bool,
    /// A predicate a findall reads, whose derivations are counted.
    counted: bool,
    rules: Vec<usize>,
}

struct Grounder<'a> {
    syms: Interner,
    preds: Vec<Pred<'a>>,
    /// The predicates by name and arity, the names borrowed from the
    /// program grounded, and whether each is a switch, in one lookup that
    /// copies no name: a network has a switch predicate per probabilistic
    /// head, and its rules name each switch once more for every later head
    /// of its row.
    pred_ids: FxHashMap<(&'a str, usize), (PredId, bool)>,
    rules: Vec<IRule>,
    rels: Vec<Relation>,
    /// Each atom's predicate and where its arguments are; a control
    /// predicate's tuples have no atoms ([`Grounder::atom_id`]).
    atoms: Vec<(PredId, Place)>,
    ground_rules: Vec<GroundRule>,
    kept: super::program::KeptRules,
    /// Predicates of the component being evaluated; a negative literal on one
    /// of them cannot be resolved yet.
    current_stratum: FxHashSet<PredId>,
    /// Buffers kept from one rule to the next: the predicates a body names
    /// ([`compile_rule`]), and the state of a rule's walk ([`Walk`]),
    /// rather than allocated per rule.
    known: Vec<Option<(PredId, bool)>>,
    walk: Walk,
    /// The clauses of the rules, by rule, and each rule as a semi-naive
    /// round may walk it from one of its atoms ([`from_delta`](walk::from_delta)), by rule
    /// and atom.
    clauses: &'a [Clause],
    from_delta: FxHashMap<(usize, usize), FromDelta>,
    /// The keys of the relations of predicates given by facts that the
    /// rules' bodies may join on ([`fact_keys`]), by name and arity.
    keys: FxHashMap<(&'a str, usize), Vec<usize>>,
    /// The size of `ground_rules`, a term per head and body literal, and
    /// the size past which the grounding is given up.
    size: usize,
    bound: usize,
    /// Whether the allocator refused a block the atoms or the rules grew
    /// by ([`Grounder::room`]), which gives the grounding up as the bound
    /// does.
    refused: bool,
    /// The control atoms derived, which the bound limits too: they are
    /// never emitted, and a demand that no rule's size follows can grow
    /// without end. Grounded from the bound end, `o(T1) :- step(T),
    /// T1 is T + 1, o(T)` asks `o(T+1)` of every `o(T)` it is asked,
    /// `step(T)` coming after the call.
    demands: usize,
    /// The body literals the walks entered ([`enter`](walk::enter)), the grounding's
    /// work, added to the thread's count ([`walked`]) when the grounder is
    /// dropped, whether its grounding was kept or given up.
    walked: u64,
    /// The values that grounding level by level proved, by atom
    /// ([`evaluate_by_levels`]).
    fixed: Vec<Option<bool>>,
    /// The atoms true in every world that a rule derived ([`ground_body`](walk::ground_body)).
    certain: Vec<bool>,
    /// The weights of the atoms of [`Facts`], by atom ([`load`]).
    weights: Vec<Option<Prob>>,
    /// Under a demand, the atoms of [`Facts`] no rule has read yet, by
    /// atom, those read, in the order of their first reads, and where
    /// each round of evaluation began among them
    /// ([`facts_as_read`](output::facts_as_read)).
    unread: Vec<bool>,
    read: Vec<AtomId>,
    read_rounds: Vec<usize>,
    /// The stratum being grounded level by level.
    by_level: Option<ByLevel>,
    /// The ground compound terms, and the symbols `[]` and `'[|]'` once
    /// a list is read ([`Grounder::list_syms`]).
    terms: Terms,
    lists: Option<(u32, u32)>,
    /// What gave the grounding up, but for the bound and the allocator.
    error: Option<GroundError>,
    /// The derivations of the atoms of counted predicates, by head; the
    /// number of the rule's walk ([`eval_rule`]); what each body literal
    /// of a counted rule contributes, by its place in the walk; the
    /// proofs listed ([`lists::proofs`]); and the predicate of the atoms
    /// the lists are made of, with the number of the next.
    derivations: FxHashMap<AtomId, Vec<Derivation>>,
    stamp: u32,
    parts: Vec<Part>,
    proofs: FxHashMap<AtomId, Rc<[lists::Proof]>>,
    states: Option<(PredId, i64)>,
}

/// Where the arguments of an atom are: a tuple of its predicate's relation,
/// or a placeholder there ([`Relation::placeholders`]) until the tuple is
/// derived.
#[derive(Clone, Copy, Debug)]
enum Place {
    Tuple(u32),
    Placeholder(u32),
}

thread_local! {
    static WALKED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The body literals the walks of every grounding on this thread have
/// entered, those given up included: the difference across a call is the
/// work of the groundings it made ([`super::ground_keeping`]), a measure
/// that does not hang on the machine.
pub(crate) fn walked() -> u64 {
    WALKED.with(std::cell::Cell::get)
}

impl Drop for Grounder<'_> {
    fn drop(&mut self) {
        WALKED.with(|w| w.set(w.get().saturating_add(self.walked)));
    }
}

impl<'a> Grounder<'a> {
    /// A grounder of `clauses`, room made for `preds` predicates, given up
    /// past `bound` ([`ground_normalized`]).
    fn new(clauses: &'a [Clause], preds: usize, bound: Option<usize>) -> Self {
        Grounder {
            syms: Interner::default(),
            preds: Vec::with_capacity(preds),
            pred_ids: FxHashMap::with_capacity_and_hasher(preds, Default::default()),
            rules: Vec::with_capacity(clauses.len()),
            rels: Vec::with_capacity(preds),
            atoms: Vec::new(),
            ground_rules: Vec::new(),
            kept: super::program::KeptRules::default(),
            current_stratum: FxHashSet::default(),
            known: Vec::new(),
            walk: Walk::default(),
            clauses,
            from_delta: FxHashMap::default(),
            keys: FxHashMap::default(),
            size: 0,
            bound: bound.unwrap_or(usize::MAX),
            refused: false,
            demands: 0,
            walked: 0,
            fixed: Vec::new(),
            certain: Vec::new(),
            weights: Vec::new(),
            unread: Vec::new(),
            read: Vec::new(),
            read_rounds: Vec::new(),
            by_level: None,
            terms: Terms::default(),
            lists: None,
            error: None,
            derivations: FxHashMap::default(),
            stamp: 0,
            parts: Vec::new(),
            proofs: FxHashMap::default(),
            states: None,
        }
    }

    /// Adds `rule` unless it is kept already.
    fn keep_rule(&mut self, rule: GroundRule) {
        if self.room(|g| g.ground_rules.try_reserve(1).is_ok())
            && self.kept.keep(&self.ground_rules, &rule)
        {
            self.size += 1 + rule.body.len();
            self.ground_rules.push(rule);
        }
    }

    /// Whether the rules kept so far, or the control atoms, are past the
    /// bound, or the allocator refused the grounding more memory.
    fn over(&self) -> bool {
        self.refused || self.size > self.bound || self.demands > self.bound || self.error.is_some()
    }

    /// An error where the grounding is given up ([`Grounder::over`]).
    fn check(&mut self) -> Result<(), GroundError> {
        if !self.over() {
            return Ok(());
        }
        Err(match self.error.take() {
            Some(e) => e,
            None if self.refused => GroundError::OutOfMemory,
            None => GroundError::OverBound,
        })
    }

    /// Gives the grounding up with `e`, unless it is given up already.
    fn fail(&mut self, e: GroundError) {
        self.error.get_or_insert(e);
    }

    /// Whether `reserve` made room for one more of the vectors and tables
    /// the grounding grows by, the atoms and the rules, which double as
    /// they grow; where the allocator refuses a block, the grounding is
    /// given up ([`GroundError::OutOfMemory`]) rather than aborted, as a
    /// diagram operation is refused. A taint analysis of PSouffle's grew
    /// its atoms to 2 GiB and aborted there (taint_video_game, under 12 GB).
    fn room(&mut self, reserve: impl FnOnce(&mut Self) -> bool) -> bool {
        self.refused = self.refused || !reserve(self);
        !self.refused
    }

    /// A known predicate, and whether it is a switch.
    fn pred_id(&self, name: &str, arity: usize) -> Option<(PredId, bool)> {
        self.pred_ids.get(&(name, arity)).copied()
    }

    /// The keys of the relation a positive literal reads ([`fact_keys`]).
    fn keys_of(&self, l: &'a Literal) -> &[usize] {
        match l {
            Literal::Pos(a) => self.keys.get(&(&*a.name, a.args.len())).map_or(&[], |k| k),
            _ => &[],
        }
    }

    fn pred(&mut self, name: &'a Name, arity: usize, switch: Option<Weights>) -> PredId {
        let next = self.preds.len() as PredId;
        let (id, _) = *self
            .pred_ids
            .entry((&**name, arity))
            .or_insert((next, switch.is_some()));
        if id == next {
            self.preds.push(Pred {
                name,
                arity,
                switch,
                facts: None,
                control: false,
                counted: false,
                rules: Vec::new(),
            });
            self.rels.push(Relation::new(arity));
        }
        id
    }

    /// The atom of the tuple `args` of `pred`, derived now if it is new,
    /// and whether it is. A control predicate's tuples have no atoms
    /// ([`AtomId::MAX`]): they are never emitted, and are read only to
    /// drive the grounding, where a grammar's demands number tens of
    /// millions.
    fn atom_id(&mut self, pred: PredId, args: &[Val]) -> (AtomId, bool) {
        let h = Relation::hash(args);
        if let Some(id) = self.rels[pred as usize].find(h, args) {
            return (id, false);
        }
        // Past a refused block the grounding is given up, and nothing it
        // keeps reads the id (`keep_rule`, `over`).
        if !self.room(|g| g.atoms.try_reserve(1).is_ok() && g.rels[pred as usize].reserve(1)) {
            return (AtomId::MAX, false);
        }
        let control = self.preds[pred as usize].control;
        let rel = &mut self.rels[pred as usize];
        let t = rel.len() as u32;
        let placeholder = match rel.placeholders.len() {
            0 => None,
            _ => rel.placeholders.get(args),
        };
        let id = match placeholder {
            Some(k) => {
                let id = rel.placeholder_ids[k as usize];
                self.atoms[id as usize].1 = Place::Tuple(t);
                id
            }
            None if control => AtomId::MAX,
            None => {
                self.atoms.push((pred, Place::Tuple(t)));
                (self.atoms.len() - 1) as AtomId
            }
        };
        self.rels[pred as usize].push(h, args, id);
        (id, true)
    }

    /// The id of an atom that may or may not turn out possible.
    fn placeholder_atom(&mut self, pred: PredId, args: &[Val]) -> AtomId {
        let rel = &self.rels[pred as usize];
        if let Some(id) = rel.get(args) {
            return id;
        }
        if let Some(k) = rel.placeholders.get(args) {
            return rel.placeholder_ids[k as usize];
        }
        if !self.room(|g| {
            let rel = &mut g.rels[pred as usize];
            g.atoms.try_reserve(1).is_ok()
                && rel.placeholder_ids.try_reserve(1).is_ok()
                && rel.placeholders.try_reserve(1, args.len())
        }) {
            return AtomId::MAX;
        }
        let id = self.atoms.len() as AtomId;
        let rel = &mut self.rels[pred as usize];
        let (k, _) = rel.placeholders.id(args);
        rel.placeholder_ids.push(id);
        self.atoms.push((pred, Place::Placeholder(k)));
        id
    }

    /// The predicate and the arguments of atom `id`.
    fn args_of(&self, id: AtomId) -> (PredId, &[Val]) {
        let (p, place) = self.atoms[id as usize];
        let rel = &self.rels[p as usize];
        let args = match place {
            Place::Tuple(t) => rel.tuple(t as usize),
            Place::Placeholder(k) => rel.placeholders.list(k as usize),
        };
        (p, args)
    }

    /// Whether atom `id` is derived (possible), not only a placeholder.
    fn derived(&self, id: AtomId) -> bool {
        matches!(self.atoms[id as usize].1, Place::Tuple(_))
    }

    fn lookup_atom(&self, pred: PredId, args: &[Val]) -> Option<AtomId> {
        self.rels[pred as usize].get(args)
    }

    fn fixed(&self, id: AtomId) -> Option<bool> {
        self.fixed.get(id as usize).copied().flatten()
    }

    /// Marks a round of evaluation begun among the first reads of facts
    /// under a demand ([`facts_as_read`](output::facts_as_read)).
    fn new_round(&mut self) {
        if !self.unread.is_empty() {
            self.read_rounds.push(self.read.len());
        }
    }

    /// Whether atom `id` is true in every world by a rule whose body
    /// atoms are ([`ground_body`](walk::ground_body)).
    fn certain(&self, id: AtomId) -> bool {
        self.certain.get(id as usize).copied().unwrap_or(false)
    }

    /// The key of an atom of the stratum grounded level by level.
    fn key_of(&self, id: AtomId) -> Option<Key> {
        let (p, args) = self.args_of(id);
        let r = *self.by_level.as_ref()?.rank.get(&p)?;
        Some((level_of(args.last()), r))
    }

    /// Whether the atom of `p` that `args` names under `subst` is complete
    /// in the stratum grounded level by level: its key is done.
    fn complete(&self, p: PredId, args: &[Arg], subst: &[Option<Val>]) -> bool {
        let Some(b) = &self.by_level else {
            return false;
        };
        let Some(&r) = b.rank.get(&p) else {
            return false;
        };
        let level = match args.last() {
            Some(Arg::Var(v)) => subst[*v as usize],
            Some(Arg::Val(v)) => Some(*v),
            None => None,
        };
        b.done.is_some_and(|d| (level_of(level.as_ref()), r) <= d)
    }

    fn display_atom(&mut self, id: AtomId) -> Atom {
        let (p, args) = self.args_of(id);
        let args = args.to_vec();
        Atom::new(
            self.preds[p as usize].name.clone(),
            args.into_iter().map(|v| self.term_of(v)).collect::<Args>(),
        )
    }
}

/// Whether every rule of `norm` is safe, as the grounder schedules it
/// ([`schedule_rule`]): the check that chooses a program's route before
/// any of it is ground (`super::ground_norm`). The order of the atoms,
/// which the keys of their relations change, does not change what the
/// body binds.
pub(crate) fn safe(norm: &NormProgram) -> bool {
    let switches: FxHashSet<(&str, usize)> =
        norm.switches.keys().map(|(n, k)| (&**n, *k)).collect();
    norm.rules.iter().all(|c| {
        super::magic::ground_clause(c)
            || schedule_rule(
                c,
                |i| match &c.body[i] {
                    Literal::Pos(a) | Literal::Neg(a) => switches.contains(&a.signature()),
                    _ => false,
                },
                |_| &[],
            )
            .is_ok()
    })
}

/// The keys of the relations of the predicates given by facts: the
/// argument positions at which no two of a predicate's facts agree, so
/// that an atom with a variable bound there yields at most one tuple
/// ([`schedule_keyed`](crate::ground::schedule::schedule_keyed)), as a successor relation's facts `next(T, T1)` do
/// at each argument. A position counts only where a rule reads the
/// predicate with a variable there that another of its body literals also
/// reads, the one place a join can bind it before the atom; there, its
/// values are read once, and a value seen twice ends the reading. A table's
/// columns a rule reads only once, a comment for one, are not read.
fn fact_keys(norm: &NormProgram) -> FxHashMap<(&str, usize), Vec<usize>> {
    let facts: FxHashMap<(&str, usize), &Facts> = norm
        .facts
        .iter()
        .filter(|(_, f)| f.arity >= 2)
        .map(|(_, f)| ((&*f.name, f.arity), &**f))
        .collect();
    let mut asked: FxHashMap<(&str, usize), Vec<usize>> = FxHashMap::default();
    for c in &norm.rules {
        let reads = |l: &Literal| matches!(l, Literal::Pos(a) if facts.contains_key(&(&*a.name, a.args.len())));
        if !c.body.iter().any(reads) {
            continue;
        }
        // The number of the body's literals that read each variable.
        let vars: Vec<Vec<String>> = c.body.iter().map(literal_vars).collect();
        let mut readers: FxHashMap<&str, usize> = FxHashMap::default();
        for v in vars.iter().flatten() {
            *readers.entry(v).or_default() += 1;
        }
        for l in c.body.iter().filter(|l| reads(l)) {
            let Literal::Pos(a) = l else { continue };
            let at = asked.entry((&*a.name, a.args.len())).or_default();
            for (k, t) in a.args.iter().enumerate() {
                if matches!(t, Term::Var(v) if readers[v.as_str()] > 1) && !at.contains(&k) {
                    at.push(k);
                }
            }
        }
    }
    asked
        .into_iter()
        .filter_map(|(sig, at)| {
            let f = facts[&sig];
            let keys: Vec<usize> = at
                .into_iter()
                .filter(|&k| {
                    let mut seen = FxHashSet::default();
                    f.tuples().all(|(args, _)| seen.insert(&args[k]))
                })
                .collect();
            (!keys.is_empty()).then_some((sig, keys))
        })
        .collect()
}

/// Predicate dependency graph → strata (lists of predicate ids), lowest first.
///
/// A recursive component with a negative dependency inside it is grounded
/// with its internal negative literals left in place, for the compiler's
/// well-founded treatment.
fn stratify(g: &Grounder) -> Vec<Vec<PredId>> {
    let n = g.preds.len();
    // edges: head depends on body predicate.
    let mut deps: Vec<Vec<PredId>> = vec![Vec::new(); n];
    for r in &g.rules {
        let h = r.head.0;
        for l in &r.body {
            match l {
                ILit::Pos(p, _) | ILit::Neg(p, _) => deps[h as usize].push(*p),
                ILit::Collect(c) => deps[h as usize].push(c.aux),
                _ => {}
            }
        }
    }
    // Each component as Tarjan's stack held it, taken off the top.
    let mut sccs: Vec<Vec<PredId>> = Vec::new();
    super::deps::tarjan(
        n,
        0..n,
        |v, (k, _)| {
            let w = *deps[v].get(*k)?;
            *k += 1;
            Some(w as usize)
        },
        |comp| sccs.push(comp.iter().rev().map(|&w| w as PredId).collect()),
    );
    // Tarjan emits SCCs in reverse topological order of the dependency graph
    // (a component is emitted after everything it depends on), which is the
    // evaluation order we want.
    sccs
}

/// The ground program of `norm`, or [`GroundError::OverBound`] as soon as
/// its rules outgrow `bound` terms, a term per head and body literal
/// ([`GroundProgram::size`]).
pub(crate) fn ground_normalized(
    norm: &NormProgram,
    bound: Option<usize>,
) -> Result<GroundProgram, GroundError> {
    Ok(ground_with(norm, bound, false)?.expect("grounded"))
}

/// The ground program of `norm` with each recursive stratum grounded level
/// by level ([`evaluate_by_levels`]), where every one has rising levels
/// ([`levels`]) and there is one; `None` otherwise.
pub(crate) fn ground_by_levels(
    norm: &NormProgram,
    bound: Option<usize>,
) -> Result<Option<GroundProgram>, GroundError> {
    ground_with(norm, bound, true)
}

fn ground_with(
    norm: &NormProgram,
    bound: Option<usize>,
    by_levels: bool,
) -> Result<Option<GroundProgram>, GroundError> {
    let mut g = Grounder::new(&norm.rules, norm.switches.len() + 64, bound);
    let strata = register_program(&mut g, norm)?;
    // The levels of each recursive stratum, where every one has them.
    let mut levelled: Vec<Option<Levels>> = Vec::new();
    if by_levels {
        for s in &strata {
            if !recursive(&g, s) {
                levelled.push(None);
                continue;
            }
            let Some(lv) = levels(&g, s) else {
                return Ok(None);
            };
            levelled.push(Some(lv));
        }
        if levelled.iter().all(Option::is_none) {
            return Ok(None);
        }
    }
    let mut pruner = by_levels.then(super::aig::Pruner::new);
    let mut keys = 0;
    for (k, stratum) in strata.iter().enumerate() {
        // A stratum without rules derives nothing: every switch predicate
        // is one, a hundred thousand of them on bn_barley. A predicate's
        // facts, which read nothing, are a stratum of their own.
        if let &[p] = &stratum[..]
            && let Some(f) = g.preds[p as usize].facts
        {
            load(&mut g, p, f, !norm.control.is_empty());
        } else if stratum
            .iter()
            .all(|&p| g.preds[p as usize].rules.is_empty())
        {
            continue;
        } else {
            g.current_stratum = stratum.iter().copied().collect();
            match (levelled.get_mut(k).and_then(Option::take), &mut pruner) {
                (Some(lv), Some(pruner)) => keys += evaluate_by_levels(&mut g, stratum, lv, pruner),
                _ => evaluate_stratum(&mut g, stratum),
            }
        }
        g.check()?;
    }
    g.current_stratum.clear();
    // The rules of an atom proved false go, and those of an atom proved
    // true, which keeps one empty body.
    let fixed = std::mem::take(&mut g.fixed);
    if !fixed.is_empty() {
        let value = |a: AtomId| fixed.get(a as usize).copied().flatten();
        g.ground_rules.retain(|r| value(r.head).is_none());
    }
    for (a, v) in fixed.iter().enumerate() {
        if *v == Some(true) {
            g.ground_rules
                .push(GroundRule::new(a as AtomId, Vec::new()));
        }
    }
    let (queries, evidence) = resolve_queries_and_evidence(&mut g, norm)?;
    let constants = fixed.iter().filter(|v| v.is_some()).count();
    let swept = pruner.map(|p| p.stats()).unwrap_or_default();
    assemble_program(g, norm, queries, evidence, keys, constants, swept).map(Some)
}

fn register_program<'a>(
    g: &mut Grounder<'a>,
    norm: &'a NormProgram,
) -> Result<Vec<Vec<PredId>>, GroundError> {
    // Every switch is a predicate, most of the predicates of a network.
    for (&(ref name, arity), w) in &norm.switches {
        g.pred(name, arity, Some(w.clone()));
    }
    for (name, arity) in &norm.control {
        let p = g.pred(name, *arity, None);
        g.preds[p as usize].control = true;
    }
    // The keys of the facts' relations, for every rule's schedule
    // ([`compile_rule`], [`from_delta`](walk::from_delta)) wherever the facts are written.
    g.keys = fact_keys(norm);
    // The predicates numbered as the rules and facts name them, each
    // predicate's facts where the first of them was.
    let mut facts = norm.facts.iter().peekable();
    for (i, clause) in norm.rules.iter().enumerate() {
        while let Some((_, f)) = facts.next_if(|(at, _)| *at <= i) {
            let p = g.pred(&f.name, f.arity, None);
            g.preds[p as usize].facts = Some(f);
        }
        let head = &clause.heads[0].atom;
        let counted = !norm.counted.is_empty()
            && norm.counted.contains(&(head.name.clone(), head.args.len()));
        let r = compile_rule(g, clause, counted)?;
        let h = r.head.0;
        g.preds[h as usize].rules.push(g.rules.len());
        g.rules.push(r);
    }
    for (_, f) in facts {
        let p = g.pred(&f.name, f.arity, None);
        g.preds[p as usize].facts = Some(f);
    }
    // Predicates only mentioned in queries/evidence.
    for a in norm
        .queries
        .iter()
        .map(|(a, _)| a)
        .chain(norm.evidence.iter().map(|(a, _)| a))
    {
        g.pred(&a.name, a.args.len(), None);
    }

    let strata = stratify(g);
    // A findall reads its goal's tuples once they are complete, in a lower
    // stratum. The plain program's findalls do ([`super::terms`]); the
    // magic rewrite's demand can close a loop through one, and the plain
    // program is ground then.
    if !norm.counted.is_empty() {
        let mut stratum_of = vec![0; g.preds.len()];
        for (k, s) in strata.iter().enumerate() {
            for &p in s {
                stratum_of[p as usize] = k;
            }
        }
        for r in &g.rules {
            for l in &r.body {
                if let ILit::Collect(c) = l
                    && stratum_of[c.aux as usize] == stratum_of[r.head.0 as usize]
                {
                    return Err(GroundError::Unsupported(format!(
                        "{}: its goal is read inside the recursion of its own clause",
                        c.text
                    )));
                }
            }
        }
    }
    Ok(strata)
}

/// Makes the atoms of the facts `f`, the relation of `p`: an atom per
/// tuple, in the order of the facts, a fact of its weights, or one true in
/// every world by a rule with an empty body where the tuple has none, as
/// its fact's rule would make it. A tuple given twice is true where either
/// of its facts is, as ProbLog reads two facts of one atom: the weights of
/// its falsity multiply. Under a demand (`demanded`), each atom is unread
/// until a rule reads it ([`facts_as_read`](output::facts_as_read)). An atom no rule, query or
/// evidence names is left out of the ground program ([`ground_with`]).
fn load(g: &mut Grounder, p: PredId, f: &Facts, demanded: bool) {
    // Room for every tuple at once: a table of millions doubles its
    // vectors and rehashes its keys a score of times otherwise.
    let n = f.probs.len();
    if !g.room(|g| {
        g.atoms.try_reserve(n).is_ok()
            && g.weights
                .try_reserve(g.atoms.len() + n - g.weights.len())
                .is_ok()
            && g.rels[p as usize].reserve(n)
    }) {
        return;
    }
    let control = g.preds[p as usize].control;
    let mut vals = Vec::with_capacity(f.arity);
    for (args, weights) in f.tuples() {
        vals.clear();
        vals.extend(args.iter().map(|a| g.val(a)));
        let (id, new) = g.atom_id(p, &vals);
        if g.over() {
            return;
        }
        // A demand given as a fact has no atom ([`Grounder::atom_id`]).
        if control {
            continue;
        }
        let at = id as usize;
        if demanded && new {
            if g.unread.len() <= at {
                g.unread.resize(at + 1, false);
            }
            g.unread[at] = true;
        }
        if g.certain(id) {
            continue;
        }
        if g.weights.len() <= at {
            g.weights.resize(at + 1, None);
        }
        match (weights, g.weights[at]) {
            (Some(q), Some(w)) if !new => g.weights[at] = Some(w.either(q)),
            (Some(q), _) => g.weights[at] = Some(q),
            (None, _) => {
                g.weights[at] = None;
                if g.certain.len() <= at {
                    g.certain.resize(at + 1, false);
                }
                g.certain[at] = true;
                g.keep_rule(GroundRule::new(id, Vec::new()));
            }
        }
    }
}

/// Semi-naive evaluation of one stratum (a set of mutually recursive predicates).
///
/// Round 0 grounds every rule against the relations as they are (the
/// stratum's own empty, but for its facts); then [`rounds`] over the
/// tuples each round adds, each visiting the literals that can read one
/// of them ([`Readers`]).
fn evaluate_stratum(g: &mut Grounder, stratum: &[PredId]) {
    let rule_ids = rules_of(g, stratum);
    let mut readers = Readers::of(g, &rule_ids, stratum);
    let mut from = lens(g, stratum);
    g.new_round();
    for &r in &rule_ids {
        eval_rule(g, r, None);
    }
    rounds(g, &rule_ids, stratum, &mut from, |g, s, range, due| {
        readers.due(g, stratum[s], s, range, due)
    });
}

/// The literals that read each predicate of a stratum positively, as
/// places (rule in the stratum's rules, literal), and those among them
/// that can read some of the tuples a round adds. A literal with a
/// constant argument reads only the tuples with that value there. A chain
/// written step by step, each step's rules at its number, adds a step's
/// few tuples in each of as many rounds as it has steps: its ground
/// program with the rules in another order than the steps', or a loop
/// unrolled, which the magic rewrite's demand walks down a step a round.
/// A round that visited every literal of the predicate, a few for each
/// step, made the stratum quadratic in its steps: a ladder of 8 000
/// steps, its ground program's rules shuffled, took 116 s to ground
/// against 0.26 s as printed.
struct Readers {
    /// Of each predicate, by place in the stratum: every literal that
    /// reads it, those with no constant argument, and the positions of
    /// the others' first constant argument.
    all: Vec<Vec<(usize, usize)>>,
    open: Vec<Vec<(usize, usize)>>,
    at: Vec<Vec<usize>>,
    /// The literals whose first constant argument is a value at a position
    /// of a predicate.
    by_value: FxHashMap<(usize, usize, Val), ByValue>,
    calls: u32,
}

/// The literals of [`Readers::by_value`] under one key, and the call of
/// [`Readers::due`] that last took them.
#[derive(Default)]
struct ByValue {
    taken: u32,
    lits: Vec<(usize, usize)>,
}

impl Readers {
    fn of(g: &Grounder, rule_ids: &[usize], stratum: &[PredId]) -> Self {
        let slot: FxHashMap<PredId, usize> =
            stratum.iter().enumerate().map(|(s, &p)| (p, s)).collect();
        let n = stratum.len();
        let mut readers = Readers {
            all: vec![Vec::new(); n],
            open: vec![Vec::new(); n],
            at: vec![Vec::new(); n],
            by_value: FxHashMap::default(),
            calls: 0,
        };
        for (k, &r) in rule_ids.iter().enumerate() {
            for (i, l) in g.rules[r].body.iter().enumerate() {
                let ILit::Pos(p, args) = l else { continue };
                let Some(&s) = slot.get(p) else { continue };
                readers.all[s].push((k, i));
                let constant = args.iter().enumerate().find_map(|(pos, a)| match a {
                    Arg::Val(v) => Some((pos, *v)),
                    Arg::Var(_) => None,
                });
                match constant {
                    Some((pos, v)) => {
                        if !readers.at[s].contains(&pos) {
                            readers.at[s].push(pos);
                        }
                        readers
                            .by_value
                            .entry((s, pos, v))
                            .or_default()
                            .lits
                            .push((k, i));
                    }
                    None => readers.open[s].push((k, i)),
                }
            }
        }
        readers
    }

    /// Adds to `due` the literals that can read the tuples `from..e` of
    /// `p`, the stratum's predicate `s`: those with no constant argument,
    /// and those whose first constant is a tuple's value there. Where
    /// looking the tuples up takes more steps than there are literals
    /// with a constant, it adds them all.
    fn due(
        &mut self,
        g: &Grounder,
        p: PredId,
        s: usize,
        (from, e): (usize, usize),
        due: &mut Vec<(usize, usize)>,
    ) {
        let keyed = self.all[s].len() - self.open[s].len();
        if (e - from).saturating_mul(self.at[s].len()) >= keyed {
            due.extend_from_slice(&self.all[s]);
            return;
        }
        due.extend_from_slice(&self.open[s]);
        self.calls += 1;
        let rel = &g.rels[p as usize];
        for t in from..e {
            let tuple = rel.tuple(t);
            for &pos in &self.at[s] {
                if let Some(b) = self.by_value.get_mut(&(s, pos, tuple[pos]))
                    && b.taken != self.calls
                {
                    b.taken = self.calls;
                    due.extend_from_slice(&b.lits);
                }
            }
        }
    }
}

/// The rules of the predicates of `stratum`.
fn rules_of(g: &Grounder, stratum: &[PredId]) -> Vec<usize> {
    stratum
        .iter()
        .flat_map(|p| g.preds[*p as usize].rules.iter().copied())
        .collect()
}

/// The number of tuples of each predicate of `preds`.
fn lens(g: &Grounder, preds: &[PredId]) -> Vec<usize> {
    preds.iter().map(|&p| g.rels[p as usize].len()).collect()
}

/// Rounds of semi-naive evaluation over `group` until one derives
/// nothing. Each grounds the rules again against the tuples the round
/// before added (those since `from` in the first), a rule once per
/// positive literal of `group` whose predicate gained tuples, in the order
/// of the rules and their literals. `reads(g, s, range, due)` adds the
/// rules, as places in `rule_ids`, and the literals that read `group[s]`
/// and can read its new tuples `range`: a round visits those, not every
/// rule. A chain over a time index takes a round per step where it is one
/// stratum, as the magic rewrite's demand makes it (pmc1's step, 1 400
/// rules, for each of 75 steps a few dozen rounds deep).
fn rounds(
    g: &mut Grounder,
    rule_ids: &[usize],
    group: &[PredId],
    from: &mut [usize],
    mut reads: impl FnMut(&Grounder, usize, (usize, usize), &mut Vec<(usize, usize)>),
) {
    let mut delta: Vec<(usize, usize)> = vec![(0, 0); group.len()];
    let mut lits: Vec<(usize, usize)> = Vec::new();
    let mut due: Vec<(usize, usize, usize)> = Vec::new();
    while !g.over() {
        due.clear();
        for (s, &p) in group.iter().enumerate() {
            let e = g.rels[p as usize].len();
            delta[s] = (from[s], e);
            if e > from[s] {
                lits.clear();
                reads(g, s, (from[s], e), &mut lits);
                due.extend(lits.iter().map(|&(k, i)| (k, i, s)));
            }
            from[s] = e;
        }
        if due.is_empty() {
            break;
        }
        due.sort_unstable();
        g.new_round();
        for &(k, i, s) in &due {
            eval_rule(g, rule_ids[k], Some((i, delta[s])));
        }
    }
}

/// Whether a rule of `stratum` reads a predicate of it.
fn recursive(g: &Grounder, stratum: &[PredId]) -> bool {
    stratum.iter().any(|&p| {
        g.preds[p as usize].rules.iter().any(|&r| {
            g.rules[r]
                .body
                .iter()
                .any(|l| matches!(l, ILit::Pos(q, _) | ILit::Neg(q, _) if stratum.contains(q)))
        })
    })
}
