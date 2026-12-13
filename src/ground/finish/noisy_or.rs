//! Noisy-or tables: a table of two values over parents of two values whose
//! one value is a noisy-or of the parents, written as that noisy-or where
//! nothing reads or asks its other value.
//!
//! A Bayesian network written one annotated disjunction per row
//! (`tddlog --program` of a network) holds a table `x` of values `b` and `c` over
//! parents `y_1, ..., y_m` of two values each as one row per assignment
//! `u` to the parents. With `u*` the row in which `c` is likeliest,
//! `L = P(c | u*)` and `q_i = P(c | u* with y_i flipped) / L`, the table is
//! a noisy-or (Pearl 1988, section 4.3.2) where every row has
//!
//! ```text
//! P(c | u) = L · ∏ q_i over the parents i at which u differs from u*.
//! ```
//!
//! `x(b)` then holds exactly when one of independent causes does: a leak
//! of probability `1 - L`, and each parent at its value away from `u*`,
//! `a_i`, with probability `1 - q_i`. The table is written so,
//!
//! ```text
//! (1-L)::x(b).   (1-q_1)::x(b) :- y_1(a_1).   ...   (1-q_m)::x(b) :- y_m(a_m).
//! ```
//!
//! which gives each row its distribution, each parent being exactly one of
//! its two values in every world, and `x(c)` is not written: the rewrite
//! is taken only where nothing reads `x(c)` once the readers taken are
//! rewritten too, and no query names it, and for a table observed only
//! where its parents are taken (below). Only the tables a query or an
//! observation depends on are taken or counted as readers: the relevance
//! cut drops every other, and a program written with them is then ground
//! as one written without them. An observation of `x(c)` is one
//! of `x(b)`, negated: each world holds exactly one of the two, and a
//! diagnosis network's findings are often observed absent so. A root, a
//! table of no parents, is a leak alone, a probabilistic fact. Every
//! other atom keeps its distribution, jointly with the others.
//!
//! The rewrite is what lets the later steps see an or: the rows read each
//! parent at both values, as an exclusive set, and nothing inlines a
//! table's value read so. Rewritten, a table read at one value by one
//! reader is a view (`inline`), and a chain of such tables is one rule
//! per cause of the atom at its end. The UAI 2022 or_chain networks write
//! each finding as a chain of two-parent noisy-ors, one per cause, and
//! observe the findings present: as tables, the chains' atoms, each read
//! at both values, make the decompositions wide; as rules, each finding
//! reads its causes' facts and the program's decomposition is narrow
//! (with row classes leaving such tables alone, [`super::rows`]).
//!
//! A table observed whose parents are not all taken stays a table, and
//! its parents, read at both values, stay too. Observed as a table, `x(b)`
//! makes `x(c)` false and the body of each of its rows with it, which the
//! conditioning reads as clauses over the parents ([`super::condition`]),
//! and each parent is read at both values, through the clauses of its
//! exclusive set ([`crate::indicators`]). Observed as a noisy-or, it is an
//! or the conditioning does not read, and it reads a parent that stays a
//! table at one value: a value it was the only reader of keeps no copy,
//! and a query of that value is counted against the evidence on its own.
//! So an observed table taken over parents that stay costs more than it
//! saves (the PR set's fs_07, whose evidence then fixes far fewer atoms;
//! the MAR promedus networks, whose findings observed present are such
//! tables). A table not observed is taken over parents that stay: its
//! rules read one parent each rather than all of them together, which
//! narrows the decomposition (the PR set's mastermind networks). The
//! or_chain networks have all their tables taken either way.
//!
//! A table taken observed at its absent value goes further: the
//! observation, all of its causes off, reaches every table taken below
//! it, and each of those is taken only where its parents are, as an
//! observed table is. A diagnosis network's findings observed absent read
//! diseases, which are taken; the PR set's mastermind networks observe
//! gates absent over gates that stay, and written over them 31 of the 38
//! compiled differently, with 2.5 times the work in all.
//!
//! Taken where the program is table-shaped, its tables read from the
//! [`TableProgram`] the table path grounds ([`crate::ground::front::table_route`]), each table a
//! predicate whose head atoms are its values, and its rows sum to one up
//! to rounding as [`crate::ground::front::normalize`] reads them; the entries must match
//! the noisy-or to [`TOLERANCE`]. The rewritten program is table-shaped
//! too, and takes the table path: its shape is made from the program's
//! ([`TableProgram::rewritten`]) with each table taken written at its first
//! clause.
//!
//! **Tables of one atom.** A two-valued variable written as one atom `x`,
//! its other value `\+x`, and its table as one rule per row,
//!
//! ```text
//! p_1::x :- y_1, \+y_2.   p_2::x :- \+y_1, y_2.   ...
//! ```
//!
//! each row reading every parent once, as a literal of either sign, is no
//! table-shaped program: the grounder reads it through the generic steps,
//! and each row is a rule whose body is the row's literals and the facts
//! of its own that the normalization of `p_i::` made, read by no other
//! rule. The same noisy-or is found there, on the ground program
//! ([`rows_as_noisy_ors`]): a derived atom, in no cycle, whose two or more
//! rules read the same two or more parents and each a different
//! assignment of them, the rest of each body facts no other rule reads
//! and no query or observation names, is a table of `x` over its parents,
//! a row missing an assignment being one where `x` is false, and where
//! `x` is its noisy-or (`\+x` the absent value) its rules are written as
//! the noisy-or's, each fact a new one. `x` stays an atom, its readers,
//! queries and observations as they were, since the facts its rules read
//! were its rows' own. A table of one parent is left as it is: its
//! noisy-or has as many rules and facts as its rows.

use rustc_hash::{FxHashMap, FxHashSet};

use crate::ground::front::normalize::{SUM_TOLERANCE, whole};
use crate::ground::front::table_route::{Switched, TableProgram};
use crate::ground::{AtomId, AtomKind, GLit, GroundProgram, GroundRule, Prob};
use crate::syntax::{Annotation, Atom, Clause, HeadChoice, Literal, Program, Term};

/// How far an entry of a table may be from the noisy-or's.
const TOLERANCE: f64 = 1e-12;

/// The most parents of a table taken: one row per assignment.
const MOST_PARENTS: usize = 16;

/// A table of one atom: its parents and its rows by assignment, as
/// [`one_atom_rows`] reads them.
type AtomTable = (Vec<AtomId>, Vec<[f64; 2]>);

/// A table's noisy-or form: its absent value `c`, the row `u*` (bit `i` the
/// value of parent `i`) and `L`; each parent's `q` is read off the rows
/// ([`Form::q`]).
#[derive(Clone, Copy)]
struct Form {
    absent: usize,
    base: usize,
    leak: f64,
}

impl Form {
    /// The `q` of parent `i`, of the table's rows `dist`.
    fn q(&self, dist: &[[f64; 2]], i: usize) -> f64 {
        dist[self.base ^ 1 << i][self.absent] / self.leak
    }

    /// The active value of parent `k` (`0` or `1`) and its cause weight,
    /// or `None` when parent `k` has `q >= 1.0`.
    fn cause(&self, dist: &[[f64; 2]], k: usize) -> Option<(usize, Prob)> {
        let q = self.q(dist, k);
        if q >= 1.0 {
            return None;
        }
        let flipped = self.base ^ 1 << k;
        let w = if self.leak == 1.0 {
            Prob {
                p: dist[flipped][1 - self.absent],
                not: dist[flipped][self.absent],
            }
        } else {
            Prob { p: 1.0 - q, not: q }
        };
        Some((self.base >> k & 1 ^ 1, w))
    }
}

/// A table of two values whose rows partition its parents' values and
/// that has a noisy-or form.
struct Rows<'s> {
    /// The parents' tables, in the order the first row reads them.
    parents: &'s [usize],
    /// Where its rows start among every table's (`dists` in [`rewrite`]):
    /// per assignment (bit `i` the value of parent `i`), the probabilities
    /// of the two values.
    at: usize,
    /// Its forms, by absent value.
    forms: [Option<Form>; 2],
}

impl Rows<'_> {
    /// Its rows, of every table's `dists`.
    fn dist<'d>(&self, dists: &'d [[f64; 2]]) -> &'d [[f64; 2]] {
        &dists[self.at..self.at + (1 << self.parents.len())]
    }
}

/// A table written as a noisy-or (above): its clauses, each with the table
/// its body reads (`None` for the leak, which reads none).
pub(in crate::ground) type NoisyOrClauses = Vec<(Clause, Option<usize>)>;

/// The noisy-or tables of a program written as noisy-ors ([`rewrite`]).
pub(in crate::ground) struct NoisyOrs {
    /// Per table taken, its clauses.
    pub(in crate::ground) written: Vec<Option<NoisyOrClauses>>,
    /// How many tables were taken.
    pub(in crate::ground) count: usize,
    /// The program's evidence, an observation of the absent value of a
    /// table taken written as one of its present value, negated; `None`
    /// where no observation is of an absent value.
    pub(in crate::ground) evidence: Option<Vec<(Atom, bool)>>,
}

/// The noisy-or tables of `program`, of the tables `shape` in the
/// evaluation order `order` (each after the tables it reads), written as
/// noisy-ors; `None` where there is none to write.
pub(in crate::ground) fn rewrite(
    shape: &TableProgram,
    order: &[usize],
    program: &Program,
) -> Option<NoisyOrs> {
    let n = shape.predicates();
    // The tables a query or an observation depends on, found in `order`
    // reversed, where a table comes before those it reads; the relevance
    // cut drops the others, whatever is taken.
    let mut relevant = vec![false; n];
    for (a, _) in program.queries.iter().chain(&program.evidence) {
        if let Some(p) = shape.predicate_of(a) {
            relevant[p] = true;
        }
    }
    for &t in order.iter().rev() {
        if relevant[t] {
            for &p in shape.reads(t) {
                relevant[p] = true;
            }
        }
    }
    // The candidates: the tables of two values whose parents are
    // candidates, each with its values. A table's parents are the
    // predicates its rows read ([`TableProgram::reads`]), and a value is told by
    // its arguments among the table's two ([`value_of`]), so that no atom
    // is hashed: the detection costs little on the programs it takes
    // nothing from.
    let mut values: Vec<Option<[&Atom; 2]>> = vec![None; n];
    for &t in order {
        if relevant[t] && shape.reads(t).iter().all(|&p| values[p].is_some()) {
            values[t] = two_values(shape.clauses(t));
        }
    }
    if values.iter().all(Option::is_none) {
        return None;
    }
    // The value of the candidate `p` that its atom `atom` is.
    let value = |p: usize, atom: &Atom| value_of(values[p]?, atom);
    // The candidates whose rows partition their parents' values and fit a
    // noisy-or, their rows held together in `dists` so that no table
    // allocates its own.
    let mut dists: Vec<[f64; 2]> = Vec::new();
    let rows: Vec<Option<Rows>> = (0..n)
        .map(|t| {
            let at = dists.len();
            let r = values[t].and_then(|vs| {
                let parents = table_rows(shape.clauses(t), shape.reads(t), vs, &value, &mut dists)?;
                let forms = noisy_or_forms(&dists[at..]);
                forms
                    .iter()
                    .any(Option::is_some)
                    .then_some(Rows { parents, at, forms })
            });
            if r.is_none() {
                dists.truncate(at);
            }
            r
        })
        .collect();
    if rows.iter().all(Option::is_none) {
        return None;
    }

    let chosen = choose(shape, order, program, &value, &relevant, &rows, &dists);
    let count = chosen.iter().flatten().count();
    if count == 0 {
        return None;
    }
    let written = (0..n)
        .map(|t| {
            let f = chosen[t]?;
            let r = rows[t].as_ref().expect("a table taken has rows");
            Some(write(t, r, f, &values, &dists))
        })
        .collect();
    // An observation of a taken table's absent value, as one of its
    // present value.
    let present = |a: &Atom| {
        let p = shape.predicate_of(a)?;
        let f = chosen[p]?;
        (value(p, a)? == f.absent)
            .then(|| values[p].expect("a table taken has values")[1 - f.absent])
    };
    let evidence = program
        .evidence
        .iter()
        .any(|(a, _)| present(a).is_some())
        .then(|| {
            program
                .evidence
                .iter()
                .map(|(a, v)| match present(a) {
                    Some(b) => (b.clone(), !v),
                    None => (a.clone(), *v),
                })
                .collect()
        });
    Some(NoisyOrs {
        written,
        count,
        evidence,
    })
}

/// `gp`, ground from a program whose noisy-or tables [`rewrite`] wrote,
/// observing as `evidence`, [`NoisyOrs::evidence`], says: each
/// observation `gp` holds of an absent value moved to the present value,
/// negated, its atom numbered as `gp` numbers it.
pub(in crate::ground) fn observe(gp: &mut GroundProgram, evidence: &[(Atom, bool)]) {
    let moved: FxHashSet<&Atom> = evidence
        .iter()
        .zip(&gp.evidence)
        .filter(|((a, _), (b, _, _))| a != b)
        .map(|((a, _), _)| a)
        .collect();
    let mut id: FxHashMap<&Atom, AtomId> = FxHashMap::default();
    for (i, a) in gp.atoms().iter().enumerate() {
        if moved.contains(a) {
            id.insert(a, i as AtomId);
        }
    }
    let observed: Vec<(Atom, Option<AtomId>, bool)> = evidence
        .iter()
        .zip(&gp.evidence)
        .map(|((a, v), e)| {
            if moved.contains(a) {
                (a.clone(), id.get(a).copied(), *v)
            } else {
                e.clone()
            }
        })
        .collect();
    gp.evidence = observed;
}

/// The form each table of `rows` is taken in, `None` for a table not taken:
/// the absent value of each taken is one nothing reads or asks,
/// once the `relevant` tables not taken read every value their rows read
/// and those taken the parents' values away from `u*`; and a table
/// observed is taken only where its parents are.
fn choose(
    shape: &TableProgram,
    order: &[usize],
    program: &Program,
    value: &impl Fn(usize, &Atom) -> Option<usize>,
    relevant: &[bool],
    rows: &[Option<Rows>],
    dists: &[[f64; 2]],
) -> Vec<Option<Form>> {
    let n = shape.predicates();
    let mut needed = vec![0u8; n];
    let mut observed = vec![0u8; n];
    let asked = program.queries.iter().map(|(a, _)| (a, false));
    for (a, evidence) in asked.chain(program.evidence.iter().map(|(a, _)| (a, true))) {
        if let Some(p) = shape.predicate_of(a)
            && let Some(v) = value(p, a)
        {
            // An observation of either value is one of the value written;
            // a form whose absent value is not observed comes first.
            if evidence {
                observed[p] |= 1 << v;
            } else {
                needed[p] |= 1 << v;
            }
        }
    }
    let mut chosen: Vec<Option<Form>> = vec![None; n];
    let mut taken: Vec<bool> = rows.iter().map(Option::is_some).collect();
    let need_all = |t: usize, needed: &mut [u8]| {
        for (l, &p) in shape
            .clauses(t)
            .iter()
            .flat_map(|s| &s.clause.body)
            .zip(shape.reads(t))
        {
            if let Literal::Pos(a) = l
                && let Some(v) = value(p, a)
            {
                needed[p] |= 1 << v;
            }
        }
    };
    for t in (0..n).filter(|&t| relevant[t] && !taken[t]) {
        need_all(t, &mut needed);
    }
    // Needs only grow and tables only leave, so this ends; each table
    // taken keeps a form whose absent value nothing needs, and one
    // observed or under an observation of an absent value has its parents
    // taken (above). A table is under such an observation where a table
    // taken observed at the value its form leaves out reads it, or a
    // table taken under one does.
    let mut changed = true;
    while changed {
        changed = false;
        let mut under = vec![false; n];
        for &t in order.iter().rev() {
            if !taken[t] {
                continue;
            }
            let r = rows[t].as_ref().expect("a table taken has rows");
            let open = |f: &Form| needed[t] & (1 << f.absent) == 0;
            // How many parents a form of an observed table would leave with
            // no form open: the table would not be taken then.
            let blocked = |f: &Form| {
                let dist = r.dist(dists);
                r.parents
                    .iter()
                    .enumerate()
                    .filter(|&(i, &p)| {
                        let need = needed[p] | 1 << (f.base >> i & 1 ^ 1);
                        f.q(dist, i) < 1.0
                            && !(taken[p]
                                && rows[p].as_ref().is_some_and(|rp| {
                                    rp.forms
                                        .iter()
                                        .flatten()
                                        .any(|g| need & (1 << g.absent) == 0)
                                }))
                    })
                    .count()
            };
            let watched = observed[t] != 0 || under[t];
            let form = if !watched || r.parents.iter().all(|&p| taken[p]) {
                match chosen[t] {
                    Some(f) if open(&f) => Some(f),
                    _ => {
                        changed = true;
                        let mut forms = r.forms.iter().flatten().filter(|f| open(f));
                        if watched {
                            forms
                                .min_by_key(|f| (blocked(f), observed[t] >> f.absent & 1))
                                .copied()
                        } else {
                            forms.next().copied()
                        }
                    }
                }
            } else {
                changed = true;
                None
            };
            match form {
                Some(f) => {
                    let dist = r.dist(dists);
                    let below = under[t] || observed[t] >> f.absent & 1 == 1;
                    for (i, &p) in r.parents.iter().enumerate() {
                        if f.q(dist, i) < 1.0 {
                            needed[p] |= 1 << (f.base >> i & 1 ^ 1);
                            under[p] |= below;
                        }
                    }
                    chosen[t] = Some(f);
                }
                None => {
                    taken[t] = false;
                    chosen[t] = None;
                    need_all(t, &mut needed);
                }
            }
        }
    }
    chosen
}

/// Table `t` of the rows `r`, taken in the form `f`, as clauses: the row
/// `u*` as written gives the leak; where `c` is certain there, each
/// flipped row as written gives its cause.
fn write(
    t: usize,
    r: &Rows,
    f: Form,
    values: &[Option<[&Atom; 2]>],
    dists: &[[f64; 2]],
) -> NoisyOrClauses {
    let dist = r.dist(dists);
    let of = |p: usize| values[p].expect("a table taken and its parents are candidates");
    let present = of(t)[1 - f.absent];
    let head = |p: f64| {
        vec![HeadChoice {
            prob: (p < 1.0).then_some(Annotation::Number(p)),
            atom: present.clone(),
            negated: false,
        }]
    };
    let leak = dist[f.base][1 - f.absent];
    let mut out = Vec::with_capacity(r.parents.len() + 1);
    if leak > 0.0 {
        out.push((
            Clause {
                heads: head(leak),
                body: Vec::new(),
                group: 0,
            },
            None,
        ));
    }
    for (k, &p) in r.parents.iter().enumerate() {
        let Some((active, w)) = f.cause(dist, k) else {
            continue;
        };
        let active = of(p)[active].clone();
        out.push((
            Clause {
                heads: head(w.p),
                body: vec![Literal::Pos(active)],
                group: 0,
            },
            Some(p),
        ));
    }
    out
}

/// The two values of the table of `clauses`, its distinct head atoms in
/// the order they come; `None` unless it has two.
fn two_values<'a>(clauses: &[Switched<'a>]) -> Option<[&'a Atom; 2]> {
    let mut heads = clauses
        .iter()
        .flat_map(|s| &s.clause.heads)
        .map(|h| &h.atom);
    let first = heads.next()?;
    let second = heads.find(|a| value_of([first, first], a).is_none())?;
    heads
        .all(|a| value_of([first, second], a).is_some())
        .then_some([first, second])
}

/// Which of a table's two `values` `atom` is, told by their arguments,
/// whose names compare by address first ([`crate::syntax::same_name`]).
fn value_of(values: [&Atom; 2], atom: &Atom) -> Option<usize> {
    values.iter().position(|a| a.args == atom.args)
}

/// The parents of the table of `clauses`, which read the tables `reads`,
/// with its rows appended to `dists`, where its clauses read the same
/// parents, at each assignment once, and each clause's heads, of the
/// table's two `values`, are a full distribution ([`whole`]); `value`
/// tells a parent's value from its atom. Where they do not, it may leave
/// rows in `dists` (which [`rewrite`] cuts).
fn table_rows<'s>(
    clauses: &[Switched],
    reads: &'s [usize],
    values: [&Atom; 2],
    value: &impl Fn(usize, &Atom) -> Option<usize>,
    dists: &mut Vec<[f64; 2]>,
) -> Option<&'s [usize]> {
    let m = clauses[0].clause.body.len();
    let parents = &reads[..m];
    if (1..m).any(|i| parents[..i].contains(&parents[i]))
        || m > MOST_PARENTS
        || clauses.len() != 1 << m
    {
        return None;
    }
    let at = dists.len();
    dists.resize(at + (1 << m), [f64::NAN; 2]);
    let dist = &mut dists[at..];
    let mut reads = reads;
    for &Switched { clause, .. } in clauses {
        if clause.body.len() != m {
            return None;
        }
        let (ys, rest) = reads.split_at(m);
        reads = rest;
        // Each parent once, at one of its values: bit k of the key is the
        // value of parent k.
        let (mut key, mut seen) = (0usize, 0usize);
        for (l, &p) in clause.body.iter().zip(ys) {
            let Literal::Pos(a) = l else { return None };
            let k = parents.iter().position(|&q| q == p)?;
            if seen >> k & 1 == 1 {
                return None;
            }
            seen |= 1 << k;
            key |= value(p, a)? << k;
        }
        if !dist[key][0].is_nan() {
            return None;
        }
        let mut d = [0.0f64; 2];
        for h in &clause.heads {
            d[value_of(values, &h.atom)?] += h.mass()?;
        }
        let total = d[0] + d[1];
        if !whole(total, clause.heads.len()) {
            return None;
        }
        dist[key] = [d[0] / total, d[1] / total];
    }
    Some(parents)
}

/// The noisy-or forms of a table's rows `dist`, by absent value: one for
/// each value that can be its absent one.
fn noisy_or_forms(dist: &[[f64; 2]]) -> [Option<Form>; 2] {
    let m = dist.len().trailing_zeros() as usize;
    let mut forms = [None; 2];
    for (absent, form) in forms.iter_mut().enumerate() {
        let p = |key: usize| dist[key][absent];
        let base = (0..dist.len()).fold(0, |best, key| if p(key) > p(best) { key } else { best });
        let leak = p(base);
        if leak <= 0.0 {
            continue;
        }
        let f = Form { absent, base, leak };
        let mut q = [0.0; MOST_PARENTS];
        for (i, qi) in q[..m].iter_mut().enumerate() {
            *qi = f.q(dist, i);
        }
        let fits = (0..dist.len()).all(|key| {
            let off = key ^ base;
            let want = (0..m)
                .filter(|&i| off >> i & 1 == 1)
                .fold(leak, |acc, i| acc * q[i]);
            (p(key) - want).abs() <= TOLERANCE
        });
        if fits {
            *form = Some(f);
        }
    }
    forms
}

/// The tables of one atom of `gp` written as noisy-ors (above, "Tables of
/// one atom"): how many were. Their rows' facts are left unread, for the
/// relevance cut to take out.
pub(in crate::ground) fn rows_as_noisy_ors(gp: &mut GroundProgram) -> usize {
    let n = gp.num_atoms();
    // How many literals read each atom, a named atom counted as read
    // twice: a fact read once and named by nothing is a row's own.
    let mut reads = vec![0u8; n];
    for l in gp.rules().iter().flat_map(|r| &r.body) {
        let k = &mut reads[l.atom() as usize];
        *k = k.saturating_add(1);
    }
    for a in gp.named_atoms() {
        reads[a as usize] = 2;
    }
    let own = |l: GLit| reads[l.atom() as usize] == 1 && gp.is_fact(l.atom());
    let by_head = gp.rules_by_head();
    let mut found: Vec<(AtomId, AtomTable, Form)> = Vec::new();
    for (x, rules) in by_head.iter().enumerate() {
        if rules.len() < 2 {
            continue;
        }
        let x = x as AtomId;
        if let Some((parents, dist)) = one_atom_rows(gp, x, rules, &own)
            && let [Some(f), _] = noisy_or_forms(&dist)
        {
            found.push((x, (parents, dist), f));
        }
    }
    if found.is_empty() {
        return 0;
    }
    // A table's parents do not depend on it where it is in no cycle.
    let mut cyclic = vec![false; n];
    for c in crate::ground::deps::derived_sccs(gp, &by_head) {
        if crate::ground::deps::is_cyclic(gp, &by_head, &c) {
            for a in c {
                cyclic[a as usize] = true;
            }
        }
    }
    found.retain(|(x, ..)| !cyclic[*x as usize]);
    if found.is_empty() {
        return 0;
    }
    let mut dropped = vec![false; gp.rules().len()];
    let mut written = Vec::new();
    for (x, (parents, dist), f) in &found {
        for &ri in &by_head[*x as usize] {
            dropped[ri] = true;
        }
        let fact = |gp: &mut GroundProgram, w: Prob| {
            let k = gp.num_atoms() as i64;
            let name = &gp.atoms()[*x as usize];
            let mut args = name.args.as_slice().to_vec();
            args.push(Term::Int(k));
            gp.push_atom(
                Atom::new(format!("{}$noisy_or", name.name), args),
                AtomKind::Fact(w),
            );
            k as AtomId
        };
        // The leak, `x` where it is likeliest absent; each parent at its
        // value away from that row, as in the table path's [`write`].
        let leak = dist[f.base][1];
        if leak > 0.0 {
            let l = fact(
                gp,
                Prob {
                    p: leak,
                    not: dist[f.base][0],
                },
            );
            written.push(GroundRule::new(*x, vec![GLit::Pos(l)]));
        }
        for (k, &p) in parents.iter().enumerate() {
            let Some((active, w)) = f.cause(dist, k) else {
                continue;
            };
            let active = GLit::new(p, active == 1);
            let body = if w.not == 0.0 {
                vec![active]
            } else {
                vec![active, GLit::Pos(fact(gp, w))]
            };
            written.push(GroundRule::new(*x, body));
        }
    }
    gp.replace_rules(&dropped, FxHashMap::default(), written);
    found.len()
}

/// The parents of the rules `rules` of `x` in `gp` and their rows, by
/// assignment (bit `i` the sign of parent `i`): the probabilities of `x`
/// false and true, a row no rule has `x` false; `None` unless every rule
/// reads every parent once and a different assignment, the rest of its
/// body facts of its own (`own`) whose weights sum to one.
fn one_atom_rows(
    gp: &GroundProgram,
    x: AtomId,
    rules: &[usize],
    own: &impl Fn(GLit) -> bool,
) -> Option<AtomTable> {
    let mut parents: Vec<AtomId> = gp.rules()[rules[0]]
        .body
        .iter()
        .filter(|&&l| !own(l))
        .map(|l| l.atom())
        .collect();
    parents.sort_unstable();
    let m = parents.len();
    if !(2..=MOST_PARENTS).contains(&m)
        || rules.len() > 1 << m
        || parents.windows(2).any(|w| w[0] == w[1])
        || parents.contains(&x)
    {
        return None;
    }
    let mut dist = vec![[1.0, 0.0]; 1 << m];
    let mut taken = vec![false; 1 << m];
    for &ri in rules {
        if gp.rules()[ri].pairs {
            return None;
        }
        let (mut key, mut seen) = (0usize, 0usize);
        let mut row = Prob::TRUE;
        for &l in &gp.rules()[ri].body {
            if own(l) {
                let AtomKind::Fact(w) = gp.kinds()[l.atom() as usize] else {
                    unreachable!("a row's own atom is a fact")
                };
                row = Prob::cube([row, w.literal(l.is_positive())]);
                continue;
            }
            let k = parents.binary_search(&l.atom()).ok()?;
            if seen >> k & 1 == 1 {
                return None;
            }
            seen |= 1 << k;
            key |= usize::from(l.is_positive()) << k;
        }
        let total = row.p + row.not;
        if seen != (1 << m) - 1 || taken[key] || (total - 1.0).abs() > SUM_TOLERANCE {
            return None;
        }
        taken[key] = true;
        dist[key] = [row.not / total, row.p / total];
    }
    Some((parents, dist))
}

#[cfg(test)]
#[path = "tests/noisy_or.rs"]
mod tests;
