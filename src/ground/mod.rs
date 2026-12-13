//! Grounding: from a [`Program`] to a propositional [`GroundProgram`]
//! ([`ground`]). This module is the pipeline; the ground program and its
//! indexes are in `program`, and docs/design.md, "Grounding", gives each
//! pass's reasons. A pass's file is in its stage's directory: `front/`,
//! `finish/` (with the SAT preprocessing in `finish/sat/`) and `layout/`;
//! the grounders the front end calls are in `engine/`, and what the stages
//! share (`program`, `structure`, `tables`, `deps`, `encoding`,
//! `interned`, `shape`) is at the top. The passes in the order they run,
//! each with what it leaves for those after it:
//!
//! 1. The front end, from the program to a ground program:
//!    - `lowering` (with `library`): compound terms, lists, findalls and the
//!      library predicates the program calls lowered to Datalog with three
//!      built-in literals; `normalize::ordered_heads` then puts the heads
//!      of each distribution in one order.
//!    - `table_route`: a program each of whose clauses is one row of a table is
//!      ground from its rows, its noisy-or tables first written as
//!      noisy-ors (`noisy_or`), and goes on at `finish`. Any other program
//!      takes the next steps.
//!    - `normalize`: annotated disjunctions and probabilistic rules become
//!      *switch* facts and deterministic rules.
//!    - `relevant`: the rules and facts of the predicates that no query or
//!      observation reads dropped; `unread`: the arguments no clause reads
//!      dropped.
//!    - `chain`: doubly recursive transitive closures written linear.
//!    - The route (`ground_norm`): a program without variables is ground as
//!      it stands; one whose queries reach a test before its variables are
//!      bound is resolved top-down from its queries (`modes`,
//!      `engine::topdown`); any other is ground bottom-up by levels where
//!      its recursion has them (`engine::ground_by_levels`), else after the
//!      magic-set rewrite (`magic`), after which only what the queries and
//!      the evidence demand is ground, with the program as it stands, or
//!      top-down, where the rewrite cannot be ground.
//!    - `engine`: stratified semi-naive bottom-up evaluation with every
//!      switch assumed true, which emits every ground rule whose positive
//!      body atoms are all possible; `schedule` orders the bodies for it
//!      and for the rewrites.
//!    - `linear`: the program with its right-linear recursion evaluated
//!      from its bound end is ground too, and kept where it is smaller.
//! 2. `finish`, after the front end and after each layout rewrite:
//!    - `simplify`: no certain atom is left, equal atoms are merged, every
//!      atom is relevant to a query or an observation, facts are read as
//!      variables, and the numbering is compact.
//!    - `values`: a variable held as bits, which its readers test
//!      together, written as a table over its values, an atom per value
//!      and its rows switch chains, as annotated disjunctions are ground.
//!    - `noisy_or`: a table of one atom, written as rules that read its
//!      parents and facts of their own, written as its noisy-or where it
//!      is one.
//!    - `condition::settle`: evidence that unit propagation settles
//!      without the exclusive sets, which leaves nothing for the next
//!      passes; they are skipped then.
//!    - Otherwise `exclusive` finds the program's structure (its rules by
//!      head, components and exclusive sets), which each of these passes
//!      reads and hands on, updated or found anew where the pass changed
//!      the program: `negation` (negated atoms unfolded under their
//!      rules), `inline` (views), `aig` (equal gates merged),
//!      `contexts` (choices read through a fact per context),
//!      `rows` (the parameters a table's rows share), `cover` (atoms
//!      certain by cover) and `condition` (what the evidence implies, with
//!      `sat`'s backbones, in an acyclic program). The program
//!      keeps the structure the last one leaves.
//!    - `detach`: evidence that no query shares a fact with, dropped where
//!      a world satisfies it, in an acyclic program.
//!    - `defined`: in a CNF over facts, implied clauses dropped and the
//!      facts an independent support leaves out eliminated by resolution.
//!
//!    The program's `weight` is the factor that the conditioning,
//!    `defined` and the separator copies take out of both `P(q, e)` and
//!    `P(e)`; its `stats` report what each pass did.
//! 3. The layout rewrites, each finished again: `without_linear_recursion`
//!    (`eliminate`) for every layout, `guarded` (`guards`, `steps`) for
//!    `decision`; `fact_copies` adds the separator copies of `td`'s layout
//!    (`add_fact_copies`), and `restricted` keeps some of the queries for
//!    the query split.
//!
//! The names the passes make start with `$`, which no user predicate's
//! name holds; each is made by one pass:
//!
//! | name | made by | for |
//! | --- | --- | --- |
//! | `$fa`, `$nt`, `$none` | `lowering` | findalls, negations with variables of their own, no value |
//! | `$call` | `library` | `call/N` |
//! | `$sw`, `$query` | `normalize` | switches, a query rule's driver |
//! | `$m` | `magic` | demand predicates |
//! | `$r` | `linear` | the chains from a bound end |
//! | `$fl` | `engine::lists` | the states lists are built of |
//! | `$value` | `negation` | a read fact's alias |
//! | `$cx` | `contexts` | a choice's fact per context |
//! | `$c_` | `rows` | a row class |
//! | `$rn_t`, `$rn_w`, `$rn_s`, `$rn_bad` | `renormalize` | a renormalized row's facts and its failure |
//! | `$resolvent` | `sat::defined` | resolvents |
//! | `$via` | `eliminate` | labels |
//! | `$gd` | `guards` | guards |
//! | `$st` | `steps` | the links of a chain of steps |
//! | `$sc`, `$ct` | `fact_copies` | separator copies and their ties |
//!
//! Made outside the grounder: before it, the parser's `$choice_N`,
//! `$findall_goal`, `$aggregate` and `$set_sw`, and `$sq`, `$dq`
//! (`crate::solve`'s subqueries); after it, `$v`, `$d`, `$c`, `$b`
//! (`crate::indicators`), `$dc`, `$cj` (`crate::vtree`'s `decision` and
//! `naming`), and `$wq`, `$wr`, `$ws`, `$wf` (`crate::solve`'s windows).

pub(crate) mod deps;
mod encoding;
mod engine;
mod finish;
mod front;
mod interned;
mod layout;
mod program;
pub(crate) mod shape;
pub(crate) mod structure;
pub(crate) mod tables;

use finish::{aig, condition, contexts, detach, inline, negation, noisy_or, sat, simplify, values};
pub(crate) use finish::{cover, rows};
pub(crate) use front::lowering;
use front::{chain, linear, magic, modes, normalize, relevant, table_route, unread};
pub(crate) use layout::guards;
use layout::{eliminate, fact_copies, steps};

pub use aig::SweepStats;
pub use condition::{Backbones, Conditioned};
pub(crate) use encoding::{BITS_FROM, OWN_VALUE_FROM};
pub use encoding::{Code, Encoding, Indicator};
pub use engine::GroundError;
pub(crate) use fact_copies::{FactCopy, add_fact_copies};
pub use guards::Decisions;
pub(crate) use guards::applies as guards_apply;
pub(crate) use program::{AtomId, AtomKind, Prob, RulesByHead};
pub use program::{GLit, GroundProgram, GroundRule, GroundStats};
pub use sat::backbone::Search as BackboneSearch;
pub use sat::defined::Defined;
pub use sat::implied::ImpliedStats;
pub use sat::support::SupportStats;

use std::sync::Arc;

use crate::eval::Count;
use crate::syntax::{Name, Program};
use rustc_hash::FxHashSet;
use sat::defined;
use structure::Structure;
use tables::Tables;

/// Options controlling grounding.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundOptions {
    /// Let the rows of a table that hold one distribution and exclude each
    /// other read it through an atom of their own (`classes`). On by
    /// default.
    pub classes: bool,
    /// Drop the observations of each part of the program that no query
    /// shares a fact with, where a world satisfies them (`detach`): their
    /// count cancels from every conditional probability. On by default;
    /// off where the probability of the evidence is wanted, of which that
    /// count is a factor.
    pub detach: bool,
    /// Replace the views, derived atoms read once or of one rule over facts
    /// alone, by their bodies in their readers (`inline`). On by default;
    /// off where the program's derived atoms are wanted as written, as the
    /// tests of the compile and the layouts build them.
    pub views: bool,
    /// Write a table of two values whose one value is a noisy-or of its
    /// parents as that noisy-or, where nothing reads, asks or observes its
    /// other value (`noisy_or`). On by default; off only in the tests that
    /// check that the rewrite keeps the answers.
    pub noisy_or: bool,
    /// Let the conditioning fix the facts that every model of the clauses
    /// its propagation leaves agrees on, which a SAT solver finds, and
    /// merge the facts that the clauses of two literals the solver learns
    /// make equal (`backbone`). On by default; it applies to every program
    /// that the conditioning leaves clauses over facts, and does nothing
    /// elsewhere. Off only in the tests that check that it keeps the
    /// answers.
    pub backbones: bool,
    /// Eliminate the facts of probability one half that an independent
    /// support of the clauses over facts, which a SAT solver finds,
    /// leaves out, by resolution, after the conditioning (`defined`). On
    /// by default; it applies to a program that is a CNF over its facts
    /// with such facts, and does nothing elsewhere. Off only in the tests
    /// that check that it keeps the answers.
    pub defined: bool,
    /// Read a choice that rules read under exclusive contexts through a
    /// fact per rule (`contexts`). On by default; off only in tests: those
    /// that check that the pass keeps the answers, and those of the
    /// compile and the layouts that read the derived atoms as written, with
    /// [`GroundOptions::views`] off.
    pub contexts: bool,
    /// Renormalize each row of a table that the conditioning leaves some
    /// heads false over the heads it keeps (`renormalize`). On by default;
    /// off only in the tests that check that the renormalization keeps the
    /// answers and the probability of the evidence.
    pub renormalize: bool,
    /// Condition on the program's one query where it observes nothing, and
    /// answer the query by the probability of that evidence where the
    /// conditioning fixes or merges a fact
    /// (`GroundProgram::observed_query`). Off by default, the program
    /// ground as it asks; on in a run's options (`Options::default`), and
    /// off again where the program is printed for another reader
    /// (`--ground`, `--cnf`), which would need the factor the conditioning
    /// takes out to answer the query.
    pub observe_query: bool,
    /// Write the variables held as bits as tables over their values
    /// ([`values`]). Always on; off only in the tests of the passes after
    /// it, whose programs it would write over their values.
    #[cfg(test)]
    pub(crate) values: bool,
}

impl Default for GroundOptions {
    fn default() -> Self {
        GroundOptions {
            classes: true,
            detach: true,
            views: true,
            noisy_or: true,
            backbones: true,
            defined: true,
            contexts: true,
            renormalize: true,
            observe_query: false,
            #[cfg(test)]
            values: true,
        }
    }
}

/// Ground a program, and ground it again with its right-linear recursion
/// evaluated from the bound end (`linear`), keeping whichever ground
/// program is smaller.
pub fn ground(program: &Program, opts: &GroundOptions) -> Result<GroundProgram, GroundError> {
    Ok(ground_keeping(program, opts, usize::MAX)?.0)
}

/// [`ground`], and the program it kept as [`finish_program`] simplified it before
/// its views are inlined, where that holds at least `keep` derived atoms:
/// what [`finish_kept`] finishes under options that differ in
/// [`GroundOptions::views`] alone, as `auto`'s `decision` trial does
/// (`auto::ready`), without grounding and simplifying the
/// program again. Where the bound-end grounding is kept, the kept program
/// is its own. Both count the body literals the walks of every grounding
/// tried entered (`stats.walked`).
pub(crate) fn ground_keeping(
    program: &Program,
    opts: &GroundOptions,
    keep: usize,
) -> Result<(GroundProgram, Option<Simplified>), GroundError> {
    let before = engine::walked();
    let (mut gp, mut kept) = ground_tried(program, opts, keep)?;
    let walked = engine::walked() - before;
    gp.stats.walked = walked;
    if let Some(k) = &mut kept {
        k.gp.stats.walked = walked;
    }
    Ok((gp, kept))
}

/// [`ground_keeping`] but for the count of its walks.
fn ground_tried(
    program: &Program,
    opts: &GroundOptions,
    keep: usize,
) -> Result<(GroundProgram, Option<Simplified>), GroundError> {
    // Compound terms, list predicates and findalls are written as the
    // Datalog the rest reads, with three built-in literals ([`lowering`]).
    let (program, counted) = lowering::lower(program)?;
    // The heads of the annotated disjunctions in one order that each keeps
    // ([`normalize::ordered_heads`]), so that rows of one distribution
    // written in other orders are found alike.
    let ordered = normalize::ordered_heads(&program);
    let program: &Program = ordered.as_ref().unwrap_or(&program);
    // A table-shaped program, a Bayesian network as one annotated
    // disjunction per row, is ground as written and its grounding is known
    // without the generic steps ([`table_route`]). Its noisy-or tables are first
    // written as noisy-ors where nothing reads their other value
    // ([`noisy_or`]), which leaves the program table-shaped, its shape made
    // from the program's.
    if let Some(shape) = table_route::TableProgram::of(program)
        && let Some(order) = shape.evaluation_order()
    {
        let gp = match if opts.noisy_or {
            noisy_or::rewrite(&shape, &order, program)
        } else {
            None
        } {
            Some(rewritten) => {
                let shape = shape.rewritten(program, &rewritten.written);
                let order = shape
                    .evaluation_order()
                    .expect("tables written as noisy-ors read no more than they did");
                let mut gp = shape.ground(program, &order);
                if let Some(evidence) = &rewritten.evidence {
                    noisy_or::observe(&mut gp, evidence);
                }
                gp.stats.noisy_or = rewritten.count;
                gp
            }
            None => shape.ground(program, &order),
        };
        return Ok(finish_keeping(gp, opts, keep));
    }
    let written = written_names(program);
    let mut norm = normalize::normalize(program, counted)?;
    // The predicates no query or observation reads are not ground
    // ([`relevant`]).
    relevant::keep_relevant(&mut norm);
    // An argument no clause reads, as a derivation a fact leaves free, is
    // dropped ([`unread`]).
    let norm = unread::drop_unread(&norm).unwrap_or(norm);
    // A transitive closure written with the chain rule holds what its linear
    // form holds in every world, and the linear form is what the bound-end
    // rewrite below and the compile's elimination of linear recursion take.
    let norm = chain::linearize(&norm).unwrap_or(norm);
    let (gp, ground_size, kept) = ground_norm(&norm, opts, None, keep, &written)?;
    // A program grounded level by level, each recursive stratum a loop over
    // a rising level, is not rewritten, as [`ground_norm`] does not give it
    // the magic rewrite: the chains from its bound ends run down the levels
    // it was ground up, and the relevance cut in `finish` keeps them.
    // Grounding the rewrite as well, to compare the two, cost as much again
    // as the grounding kept.
    if gp.stats.levels > 0 {
        return Ok((gp, kept));
    }
    // The rewritten program can fail to ground where the original does not
    // (a step that binds its target only through the recursive call); the
    // original stands then. It is ground only while it stays within the
    // original's grounding before `finish`, which shrinks the two alike: on
    // the sickness programs it grew 13 to 138 times, and grounding and
    // finishing it took most of the run. Resolved top-down, its work counts
    // too ([`engine::topdown`]): diamond's loop written down from its query
    // kept no more than the original, in work quadratic in its steps.
    let Some((linear, from_bound_end)) = linear::rewrite(&norm) else {
        return Ok((gp, kept));
    };
    Ok(
        match ground_norm(&linear, opts, Some(ground_size), keep, &written) {
            Ok((mut alt, _, mut alt_kept)) if alt.size() < gp.size() => {
                if let Some(k) = &mut alt_kept {
                    k.gp.stats.from_bound_end = from_bound_end.clone();
                }
                alt.stats.from_bound_end = from_bound_end;
                (alt, alt_kept)
            }
            _ => (gp, kept),
        },
    )
}

/// The finished ground program of `norm`, its size as ground, before
/// [`finish_program`], and the program kept for [`finish_kept`] where `keep`
/// asks for it ([`ground_keeping`]); [`GroundError::OverBound`] once its
/// grounding outgrows `bound` ([`engine::ground_normalized`]).
fn ground_norm(
    norm: &normalize::NormProgram,
    opts: &GroundOptions,
    bound: Option<usize>,
    keep: usize,
    written: &Arc<FxHashSet<Name>>,
) -> Result<(GroundProgram, usize, Option<Simplified>), GroundError> {
    // The routes other than top-down evaluate a rule for every binding of
    // the literals they join, where ProbLog calls only what its queries
    // and evidence reach: `p(X) :- q(X), Y is 1/X` with `q(0)` is refused
    // there even where only `p(1)` is asked. Where such a route stops on
    // an error a binding can raise ([`GroundError::of_a_binding`]), the
    // program is resolved top-down from its queries, as ProbLog resolves
    // it, and an error of that kind stands only if that resolution reaches
    // one too (or cannot finish).
    let mut top_down = false;
    let mut gp = match route(norm, bound, &mut top_down) {
        Err(first) if !top_down && first.of_a_binding() => {
            match engine::topdown::ground(norm, bound) {
                Err(reached)
                    if std::mem::discriminant(&reached) == std::mem::discriminant(&first) =>
                {
                    return Err(reached);
                }
                Err(_) => return Err(first),
                Ok(gp) => gp,
            }
        }
        routed => routed?,
    };
    gp.written = Arc::clone(written);
    let size = gp.size();
    let (gp, kept) = finish_keeping(gp, opts, keep);
    Ok((gp, size, kept))
}

/// The ground program of `norm` on the route [`ground_norm`] chooses;
/// `top_down` is set where it resolved the program from its queries.
fn route(
    norm: &normalize::NormProgram,
    bound: Option<usize>,
    top_down: &mut bool,
) -> Result<GroundProgram, GroundError> {
    let mut resolve = || {
        *top_down = true;
        engine::topdown::ground(norm, bound)
    };
    // A program may be non-stratified, by itself or through the rewrite: a
    // recursive component with internal negation is then grounded as it is,
    // its negative literals read as unknown, and left to the compiler's
    // well-founded fixpoint. The rewritten program is preferred even then,
    // because the demand it carries can be what makes a rule safe (`X1 is
    // X-1` under a bound head) and what keeps the grounding finite. The plain
    // program is the fallback when the rewritten one cannot be grounded.
    // A program without variables grounds to itself, and the relevance cut
    // below is what the magic rewrite would give it: the rewrite would only
    // add the demand rules and a guard to every rule for the grounder to
    // evaluate. On bn_munin that was about three times the rules.
    // A program whose recursive strata all have rising levels, a loop over
    // a time index, is grounded level by level and not rewritten: its
    // demand runs down the levels (`T0 is T - 1`) and makes a chain one
    // stratum without them ([`engine::ground_by_levels`]). Where that
    // grounding fails (past the bound), the rewrite is tried.
    // The route is chosen before any of the program is ground, by whether
    // its rules are safe ([`engine::safe`]): the plain program's for the
    // levels, the rewritten program's for the rewrite, then the plain
    // program's again. A program whose demand no rewrite makes safe, a
    // call of a term with variables in it or an answer that leaves a
    // variable unbound, is resolved top-down from its queries
    // ([`engine::topdown`]), as is one whose rewrite reads a findall inside
    // a recursion that only the demand makes, and a stratified one whose
    // rewrite loses a negation that bounds a demand
    // ([`magic::Rewritten::top_down`]). So is a program whose queries
    // reach a test, a `\=` or a negation say, before a literal written
    // after it binds the test's variables, which ProbLog makes as the
    // terms stand there and the other routes on the values bound later
    // ([`modes`]). One whose queries reach an arithmetic literal or a call
    // of a goal with a variable free there is refused, as ProbLog stops
    // on it.
    Ok(if magic::is_ground(norm) {
        engine::ground_normalized(norm, bound)?
    } else if modes::tests_unbound(norm)? {
        resolve()?
    } else {
        let plain = engine::safe(norm);
        let levelled = if plain {
            match engine::ground_by_levels(norm, bound) {
                Err(e @ (GroundError::OutOfMemory | GroundError::Refused(_))) => return Err(e),
                levelled => levelled.ok().flatten(),
            }
        } else {
            None
        };
        if let Some(gp) = levelled {
            gp
        } else {
            match magic::rewrite(norm).filter(|r| engine::safe(&r.program)) {
                Some(r) if r.top_down => resolve()?,
                Some(r) => match engine::ground_normalized(&r.program, bound) {
                    Ok(gp) => gp,
                    Err(
                        e @ (GroundError::OverBound
                        | GroundError::OutOfMemory
                        | GroundError::Refused(_)),
                    ) => return Err(e),
                    // Where neither grounds, the rewritten program's error
                    // is the one to give.
                    Err(e) if plain => engine::ground_normalized(norm, bound).map_err(|_| e)?,
                    // The demand of two calls of one predicate can close a
                    // loop through a findall that the program does not
                    // have, which its resolution from the queries does not
                    // close.
                    Err(e @ GroundError::Unsupported(_)) => resolve().map_err(|_| e)?,
                    Err(e) => return Err(e),
                },
                None if plain => engine::ground_normalized(norm, bound)?,
                None => resolve()?,
            }
        }
    })
}

/// The names starting with `$` that `program` defines
/// ([`GroundProgram::written`]).
fn written_names(program: &Program) -> Arc<FxHashSet<Name>> {
    Arc::new(
        program
            .clauses
            .iter()
            .flat_map(|c| &c.heads)
            .map(|h| &h.atom.name)
            .filter(|name| name.starts_with('$'))
            .cloned()
            .collect(),
    )
}

/// `gp` finished under `opts` ([`finish_program`]), and a copy of it as simplified
/// before its views are inlined where that holds at least `keep` derived
/// atoms ([`ground_keeping`]).
fn finish_keeping(
    mut gp: GroundProgram,
    opts: &GroundOptions,
    keep: usize,
) -> (GroundProgram, Option<Simplified>) {
    // A query stated twice, or matched by two patterns, is answered once,
    // in the place of its first, as ProbLog answers it.
    let mut asked = FxHashSet::default();
    gp.queries
        .retain(|(atom, _, positive)| asked.insert((atom.clone(), *positive)));
    gp.stats.as_ground = (gp.num_atoms(), gp.rules().len());
    let simplified = simplified(gp, opts, true);
    let kept = (simplified.gp.num_derived() >= keep).then(|| simplified.clone());
    (finished(simplified, opts, opts.views), kept)
}

/// A program kept by [`ground_keeping`], finished under `opts`, which
/// differ from the options it was ground under in
/// [`GroundOptions::views`] alone: the program [`ground`] gives under
/// `opts`, but where the bound-end grounding would be kept under `opts`
/// and not under the first options, or the other way round.
pub(crate) fn finish_kept(kept: Simplified, opts: &GroundOptions) -> GroundProgram {
    debug_assert_eq!(
        GroundOptions {
            views: opts.views,
            ..kept.gp.options
        },
        *opts,
        "a kept program is finished again under options that differ in views alone"
    );
    finished(kept, opts, opts.views)
}

/// A ground program as [`finish_program`] simplified it, up to where it inlines
/// the views: what it does before is the same with the views inlined or
/// not, so that one simplification serves both ([`ground_keeping`]).
#[derive(Clone)]
pub(crate) struct Simplified {
    gp: GroundProgram,
    /// What the propagation settled of the evidence, with its factor,
    /// where it settled all of it; the program's structure, which the
    /// inlining and the conditioning read, where it did not.
    stage: Stage,
}

#[derive(Clone)]
enum Stage {
    Settled((Conditioned, Count)),
    Structured(Structure),
}

/// The grounder's output simplified, with `inline` its views inlined
/// ([`inline`]; [`GroundOptions::views`] but where the program is finished
/// again), its tables' rows read through class atoms where that pays,
/// conditioned on its evidence, its certain atoms by cover taken out,
/// with [`GroundOptions::detach`], the evidence no query depends on
/// dropped where it can hold ([`detach`]), and with
/// [`GroundOptions::defined`], where it is a CNF over its facts, the facts
/// of probability one half its clauses define eliminated ([`defined`]).
fn finish_program(gp: GroundProgram, opts: &GroundOptions, inline: bool) -> GroundProgram {
    finished(simplified(gp, opts, true), opts, inline)
}

/// [`finish_program`]'s simplifications before the views are inlined, the
/// variables held as bits written over their values where `write_values`
/// holds.
fn simplified(mut gp: GroundProgram, opts: &GroundOptions, write_values: bool) -> Simplified {
    gp.options = *opts;
    simplify::propagate_certain(&mut gp);
    simplify::merge_equal_atoms(&mut gp);
    simplify::restrict_to_relevant(&mut gp);
    simplify::alias_fact_atoms(&mut gp);
    // A variable held as bits that its readers test together is written as
    // a table over its values ([`values`]).
    #[cfg(test)]
    let write_values = write_values && opts.values;
    let written = if write_values {
        values::bits_as_values(&mut gp)
    } else {
        0
    };
    if written > 0 {
        gp.stats.values += written;
        simplify::restrict_to_relevant(&mut gp);
    }
    // A table of one atom written as rules, each row with facts of its own,
    // is written as its noisy-or where it is one ([`noisy_or`]).
    if opts.noisy_or {
        let written = noisy_or::rows_as_noisy_ors(&mut gp);
        if written > 0 {
            gp.stats.noisy_or += written;
            simplify::restrict_to_relevant(&mut gp);
        }
    }
    // Evidence that the propagation settles without the exclusive sets
    // leaves nothing for the passes that read them, which are then not
    // run.
    let stage = match condition::settle(&mut gp) {
        Some(settled) => {
            simplify::propagate_certain(&mut gp);
            condition::drop_settled_evidence(&mut gp);
            simplify::restrict_to_relevant(&mut gp);
            Stage::Settled(settled)
        }
        None => {
            let tables = Tables::of_structure(&gp, Structure::of(&gp));
            let unfolded = negation::unfold(&mut gp, &tables);
            if unfolded > 0 {
                gp.stats.unfolded += unfolded;
                simplify::restrict_to_relevant(&mut gp);
                Stage::Structured(Structure::of(&gp))
            } else {
                Stage::Structured(tables.into_structure())
            }
        }
    };
    Simplified { gp, stage }
}

/// [`finish_program`] from where [`simplified`] left the program.
fn finished(simplified: Simplified, opts: &GroundOptions, inline: bool) -> GroundProgram {
    let Simplified { mut gp, stage } = simplified;
    gp.options = *opts;
    let (conditioned, weight) = match stage {
        Stage::Settled(settled) => settled,
        Stage::Structured(structure) => conditioned_on_structure(&mut gp, structure, opts, inline),
    };
    // A program finished again keeps what its earlier conditionings took
    // out of its counts; its report is the last conditioning's.
    gp.weight = (gp.weight * weight).normalized();
    gp.stats.conditioned = conditioned;
    gp.stats.defined = None;
    if opts.detach {
        drop_detached(&mut gp);
    }
    // After the detached parts go, which leave less to search.
    if opts.defined
        && let Some(defined) = defined::eliminate_defined(&mut gp)
    {
        if defined.eliminated > 0 || defined.implied.implied > 0 {
            condition::drop_settled_evidence(&mut gp);
            simplify::restrict_to_relevant(&mut gp);
            gp.weight = gp.weight.shifted(-(defined.eliminated as i64)).normalized();
        }
        gp.stats.defined = Some(defined);
    }
    gp
}

/// In `gp`, whose structure is `structure`, the views inlined
/// ([`inline::views`]) and the atoms with an earlier atom's rules merged
/// into it ([`aig::reduce`]; not again after the guards' conditioning),
/// the choices read through a fact per context ([`contexts::choices`]),
/// the parameters the rows of its tables share ([`rows::share`]) and the
/// cover applied, and `gp` conditioned on its evidence on the exclusive
/// sets these read ([`condition::on_evidence`]); what the conditioning
/// took out and its factor, and `gp` left with its structure.
fn conditioned_on_structure(
    gp: &mut GroundProgram,
    mut structure: Structure,
    opts: &GroundOptions,
    inline: bool,
) -> (Conditioned, Count) {
    if inline {
        if inline::views(gp, &structure) > 0 {
            structure = Structure::of(gp);
        }
        // Not on a program conditioned on its guards (`guarded`): the
        // conditioning put each gate under the decisions that select it,
        // and which of two equal gates survives decides whether
        // `decision` compiles (bb_altermu2_w11: 103 gates merged there,
        // 181 M work units with g39582 kept, out of 8 GB with g12148,
        // 27 000 atoms earlier, kept). The structural merge before it
        // found none to merge on those programs.
        if gp.stats.decisions.is_none() && aig::reduce(gp, &structure) {
            structure = Structure::of(gp);
        }
    }
    // The choices, the rows' shared parameters, the cover and the
    // conditioning read the exclusive sets; each reads them anew where the
    // one before rewrote the program, and the program keeps them where the
    // cover and the conditioning left it as it was.
    let mut tables = Tables::of_structure(gp, structure);
    if opts.contexts && contexts::choices(gp, &mut tables) > 0 {
        tables = Tables::of_structure(gp, Structure::of(gp));
    }
    let tables = rows::share(
        gp,
        tables,
        rows::Target::Compile {
            classes: opts.classes,
        },
    );
    let cover = cover::Cover::of(gp, &tables);
    let (conditioned, weight) =
        condition::on_evidence(gp, &tables, &cover, opts.backbones, opts.renormalize);
    if cover.apply(gp) > 0 || conditioned.any() {
        simplify::propagate_certain(gp);
        if conditioned.any() {
            condition::drop_settled_evidence(gp);
        }
        simplify::restrict_to_relevant(gp);
    } else {
        gp.keep_structure(Arc::new(tables.into_structure()));
    }
    (conditioned, weight)
}

/// The program a weighted CNF writes ([`crate::cnf`]), from `gp` as the
/// layouts compile it ([`crate::vtree::Kind::eliminated`]): its switches
/// shared in every table whose rows exclude each other
/// ([`rows::Target::Cnf`]), where the grounder shares them only where the
/// compile gains; with its tables, which say which rules exclude each other
/// and which facts are a table's own, and their cover, which says which
/// exclusive sets are exhaustive.
pub(crate) fn shared_for_cnf(mut gp: GroundProgram) -> (GroundProgram, Tables, cover::Cover) {
    let tables = Tables::of_structure(&gp, (*gp.structure()).clone());
    let tables = rows::share(&mut gp, tables, rows::Target::Cnf);
    let cover = cover::Cover::of(&gp, &tables);
    (gp, tables, cover)
}

/// The program for the queries at `queries` of `gp.queries` alone: what
/// they and the evidence depend on, finished as the grounder finishes a
/// program, the observations no query of theirs depends on dropped where
/// `gp` was ground to drop them ([`GroundOptions::detach`]).
pub(crate) fn restricted(gp: &GroundProgram, queries: &[usize]) -> GroundProgram {
    let mut part = gp.clone();
    part.queries = queries.iter().map(|&i| gp.queries[i].clone()).collect();
    simplify::restrict_to_relevant(&mut part);
    if part.options.detach {
        drop_detached(&mut part);
    }
    part
}

/// `part`, a window of `gp` that a run cut it into (`crate::solve`'s
/// windows), under `gp`'s options and finished again as the grounder
/// finishes a program, which finds what the incoming message proves certain
/// or exclusive. A lone query of the window is not observed: its answer
/// would be the evidence probability of the windows so far, not its own.
/// Where `gp`'s lone query is observed, no window drops an observation
/// ([`drop_detached`]): its probability is a factor of the answer.
/// Its bits are not written over their values again: `gp`'s finish wrote
/// them, and the one variable a window adds, its outgoing frontier, which
/// its row queries test together, holds the whole window below it, which
/// the pass would search to its work bound for nothing (a 131k-rule window
/// of rl_ladder_300000: 1.9 s of its 2.3 s finish).
pub(crate) fn window(gp: &GroundProgram, mut part: GroundProgram) -> GroundProgram {
    part.options = GroundOptions {
        observe_query: false,
        detach: gp.options.detach && gp.observed_query.is_none(),
        ..gp.options
    };
    part.written = Arc::clone(&gp.written);
    part.stats.detached = gp.stats.detached;
    let opts = part.options;
    finished(simplified(part, &opts, false), &opts, opts.views)
}

/// The observations no query depends on dropped where they can hold
/// ([`detach`]), and the rules only they read; none where the evidence
/// answers the query ([`GroundProgram::observed_query`]), its probability
/// the answer and not a factor that cancels.
fn drop_detached(gp: &mut GroundProgram) {
    if gp.observed_query.is_some() {
        return;
    }
    let detached = detach::drop_detached(gp);
    if detached > 0 {
        simplify::restrict_to_relevant(gp);
        gp.stats.detached += detached;
    }
}

/// The program with its linear recursion written without recursion
/// (`eliminate`) and finished again, under the options it was ground
/// with: the passes that leave a cyclic program alone then apply, the
/// conditioning on the evidence among them. sickness22_40's evidence then
/// fixes 34 facts and 520 derived atoms. The views are not inlined again:
/// the elimination's atoms are labels it keeps apart on purpose
/// (`eliminate`), which inlining would multiply out.
pub(crate) fn without_linear_recursion(mut gp: GroundProgram) -> GroundProgram {
    if eliminate::linear_recursion(&mut gp) == 0 {
        return gp;
    }
    let opts = gp.options;
    finish_program(gp, &opts, false)
}

/// The program with its derived atoms conditioned on the fact literals
/// that guard their reads (`guards`) and its chains of steps written as
/// balanced trees of their compositions (`steps`), and finished again
/// under the options it was ground with and its views inlined
/// ([`GroundOptions::views`]), which propagates the evidence through what
/// these made. Both read the program best ground with its views in place
/// (`Kind::ground_options`); the program as it was where neither applies
/// and its views are inlined. The layout `decision` compiles it, laid out
/// from the decisions the conditioning recorded (`gp.stats.decisions`). It
/// is not the grounder's default: on uwcse it takes the tables' structure
/// apart, and every layout's work grows a hundredfold and more. A program
/// already conditioned, its decisions recorded, is returned as it is:
/// `auto` hands one to every trial (`auto::ready`).
pub(crate) fn guarded(gp: GroundProgram) -> GroundProgram {
    guarded_where(gp, |_| true).unwrap_or_else(|gp| *gp)
}

/// [`guarded`], where `keep` holds of the atoms the conditioning made
/// (`GroundStats::guarded`); otherwise `Err` with the program as the
/// conditioning left it, its steps not balanced and the program not
/// finished again.
pub(crate) fn guarded_where(
    mut gp: GroundProgram,
    keep: impl FnOnce(usize) -> bool,
) -> Result<GroundProgram, Box<GroundProgram>> {
    if gp.stats.decisions.is_some() {
        return Ok(gp);
    }
    let conditioned = guards::condition(&mut gp).is_some();
    if !keep(gp.stats.guarded) {
        return Err(Box::new(gp));
    }
    let stepped = steps::balance(&mut gp) > 0;
    if !conditioned && !stepped && gp.options.views {
        return Ok(gp);
    }
    let opts = GroundOptions {
        views: true,
        ..gp.options
    };
    Ok(finish_program(gp, &opts, true))
}

#[cfg(test)]
#[path = "tests/ground.rs"]
mod tests;
