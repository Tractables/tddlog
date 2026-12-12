//! Stratified semi-naive bottom-up grounding.
//!
//! Every switch atom is assumed true, so the fixpoint computes the atoms that
//! are true in at least one possible world. Along the way each successful rule
//! instantiation is recorded as a ground rule. A negative literal over a lower
//! stratum is kept when its atom is possible and dropped (as true) otherwise.
//!
//! A program that no demand makes safe is resolved top-down instead
//! ([`topdown`]), and its ground rules grounded here.

use std::collections::BTreeMap;
use std::fmt;
use std::hash::BuildHasher;

use rustc_hash::{FxHashMap, FxHashSet};

use std::rc::Rc;
use std::sync::{Arc, LazyLock};

use super::interned::Interned;
use super::normalize::{Facts, NormProgram, Weights, switch_weights};
use super::schedule::{Order, literal_vars, schedule_keyed};
use super::{AtomId, AtomKind, GLit, GroundProgram, GroundRule, Prob};
use crate::by_hash::ByHash;
use crate::syntax::{
    Args, Atom, Builtin, CONS, Clause, CmpOp, Compound, F64, Gather, Literal, NIL, Name, Term,
    int_float_cmp, term_cmp,
};

mod lists;
pub(super) use lists::not_a_list;
pub(super) mod topdown;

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

/// The depth of the deepest term the grounder builds.
pub(crate) const MAX_DEPTH: u32 = 10_000;

/// An interned constant: a symbol, a number, or a ground compound term of
/// [`Terms`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Val {
    Sym(u32),
    Int(i64),
    Fn(u32),
    /// A float's bits: `2.0` is not `2`.
    Float(u64),
}

/// The ground compound terms the grounder builds, each once, a value
/// ([`Val::Fn`]) whose structure is its name and its arguments' values.
#[derive(Default)]
struct Terms {
    /// Each term's name and arguments, `[Sym(name), args..]`, and its
    /// depth.
    keys: Interned<Val>,
    depths: Vec<u32>,
    /// The terms built from their keys, for printing and the standard
    /// order ([`Grounder::term_of`]): those of the atoms printed and the
    /// values compared, not every term, which a grammar's demands make by
    /// the tens of millions.
    built: FxHashMap<u32, Term>,
}

/// A number of the arithmetic.
#[derive(Clone, Copy, Debug)]
enum Num {
    I(i64),
    F(f64),
}

impl Num {
    fn val(self) -> Val {
        match self {
            Num::I(i) => Val::Int(i),
            Num::F(x) => Val::Float(x.to_bits()),
        }
    }
    /// The number as a term holds it ([`F64::rounded`]): what `is` binds.
    /// A comparison reads the number computed.
    fn rounded(self) -> Num {
        match self {
            Num::F(x) => Num::F(F64::rounded(x).0),
            i => i,
        }
    }
    fn float(self) -> f64 {
        match self {
            Num::I(i) => i as f64,
            Num::F(x) => x,
        }
    }
}

/// An arithmetic function or operator of ProbLog's, as Python computes it:
/// an operation on integers stays exact, one with a float operand is a
/// float operation, and `/` divides in floating point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ArithFn {
    Add,
    Sub,
    Mul,
    Div,
    IntDiv,
    Mod,
    Rem,
    Pow,
    Neg,
    Plus,
    Abs,
    Sign,
    Min,
    Max,
    BitAnd,
    BitOr,
    Xor,
    Shl,
    Shr,
    BitNot,
    Float,
    Floor,
    Ceiling,
    Truncate,
    FractionalPart,
    Sqrt,
    Exp,
    Log,
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Atan2,
}

/// Each function's name and arity, the name it is printed with first.
const ARITH_FNS: &[(&str, usize, ArithFn)] = {
    use ArithFn::*;
    &[
        ("+", 2, Add),
        ("-", 2, Sub),
        ("*", 2, Mul),
        ("/", 2, Div),
        ("//", 2, IntDiv),
        ("mod", 2, Mod),
        ("rem", 2, Rem),
        ("**", 2, Pow),
        ("^", 2, Pow),
        ("-", 1, Neg),
        ("+", 1, Plus),
        ("abs", 1, Abs),
        ("sign", 1, Sign),
        ("min", 2, Min),
        ("max", 2, Max),
        ("/\\", 2, BitAnd),
        ("\\/", 2, BitOr),
        ("xor", 2, Xor),
        ("<<", 2, Shl),
        (">>", 2, Shr),
        ("\\", 1, BitNot),
        ("float", 1, Float),
        ("floor", 1, Floor),
        ("ceiling", 1, Ceiling),
        ("truncate", 1, Truncate),
        ("float_fractional_part", 1, FractionalPart),
        ("sqrt", 1, Sqrt),
        ("exp", 1, Exp),
        ("log", 1, Log),
        ("sin", 1, Sin),
        ("cos", 1, Cos),
        ("tan", 1, Tan),
        ("asin", 1, Asin),
        ("acos", 1, Acos),
        ("atan", 1, Atan),
        ("atan2", 2, Atan2),
        ("atan", 2, Atan2),
    ]
};

/// Why an expression has no value.
enum NoValue {
    /// A variable is unbound: the literal fails.
    Fails,
    /// ProbLog stops on it with an ArithmeticError: the function is undefined
    /// at its arguments, or a term is no arithmetic function.
    Stops(String),
}

impl NoValue {
    /// The error ProbLog stops with, if it stops.
    fn error(self) -> Option<GroundError> {
        match self {
            NoValue::Fails => None,
            NoValue::Stops(s) => Some(GroundError::Arithmetic(s)),
        }
    }
}

impl fmt::Display for Num {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Num::I(i) => write!(f, "{i}"),
            Num::F(x) => write!(f, "{x:?}"),
        }
    }
}

/// Two numbers compared by value, an integer with a float exactly, as
/// Python compares them; `None` where one is NaN.
fn num_order(x: Num, y: Num) -> Option<std::cmp::Ordering> {
    match (x, y) {
        (Num::I(a), Num::I(b)) => Some(a.cmp(&b)),
        (Num::I(a), Num::F(b)) => int_float_cmp(a, b),
        (Num::F(a), Num::I(b)) => int_float_cmp(b, a).map(std::cmp::Ordering::reverse),
        (Num::F(a), Num::F(b)) => a.partial_cmp(&b),
    }
}

/// An integer result past i64: ProbLog's integers are Python's, unbounded,
/// and tddlog stops rather than round to a float (which `X = 2**64` would
/// not unify with) or wrap.
const OVERFLOW: &str = "an integer past 64 bits, which ProbLog computes and tddlog does not";

impl ArithFn {
    fn of(name: &str, arity: usize) -> Option<ArithFn> {
        ARITH_FNS
            .iter()
            .find(|&&(n, a, _)| n == name && a == arity)
            .map(|&(_, _, f)| f)
    }

    /// `self` applied to `args`, written as ProbLog writes the term.
    fn show(self, args: &[Num]) -> String {
        let (name, ..) = ARITH_FNS.iter().find(|&&(.., f)| f == self).expect("named");
        match args {
            [x, y] if !name.starts_with(char::is_alphabetic) => format!("{x} {name} {y}"),
            _ => {
                let args: Vec<String> = args.iter().map(Num::to_string).collect();
                format!("{name}({})", args.join(", "))
            }
        }
    }

    /// The function of `args`, or why ProbLog stops on it.
    fn value(self, args: &[Num]) -> Result<Num, NoValue> {
        self.apply(args)
            .map_err(|why| NoValue::Stops(format!("{}: {why}", self.show(args))))
    }

    /// The function of `args`, or why it is undefined there (a division by
    /// zero, an integer past 64 bits, a bit operation on a float), where
    /// Python raises an error and ProbLog stops.
    fn apply(self, args: &[Num]) -> Result<Num, &'static str> {
        use ArithFn::*;
        use Num::{F, I};
        const ZERO: &str = "division by zero";
        const DOMAIN: &str = "outside the function's domain";
        let float = |f: fn(f64) -> f64| Ok(F(f(args[0].float())));
        let int = |x: Option<i64>| x.map(I).ok_or(OVERFLOW);
        let nonzero = |y: Num| if y.float() == 0.0 { Err(ZERO) } else { Ok(()) };
        // Python's floor division and modulo, which round towards minus
        // infinity, the modulo taking the divisor's sign.
        let floor_div = |x: i64, y: i64| {
            let (q, r) = (x.checked_div(y)?, x.checked_rem(y)?);
            Some(if r != 0 && (r < 0) != (y < 0) {
                q - 1
            } else {
                q
            })
        };
        let floor_mod = |x: i64, y: i64| {
            let r = x.checked_rem(y)?;
            Some(if r != 0 && (r < 0) != (y < 0) {
                r + y
            } else {
                r
            })
        };
        let to_int = |x: f64| {
            if !x.is_finite() {
                Err("a float that is not finite, which has no integer part")
            } else if x.abs() < 9.2e18 {
                Ok(I(x as i64))
            } else {
                Err(OVERFLOW)
            }
        };
        match (self, args) {
            (Add, &[I(x), I(y)]) => int(x.checked_add(y)),
            (Sub, &[I(x), I(y)]) => int(x.checked_sub(y)),
            (Mul, &[I(x), I(y)]) => int(x.checked_mul(y)),
            (Add, &[x, y]) => Ok(F(x.float() + y.float())),
            (Sub, &[x, y]) => Ok(F(x.float() - y.float())),
            (Mul, &[x, y]) => Ok(F(x.float() * y.float())),
            (Div, &[x, y]) => nonzero(y).map(|()| F(x.float() / y.float())),
            (IntDiv | Mod | Rem, &[_, y]) if nonzero(y).is_err() => Err(ZERO),
            // Only i64::MIN // -1 overflows.
            (IntDiv, &[I(x), I(y)]) => int(floor_div(x, y)),
            (IntDiv, &[x, y]) => Ok(F((x.float() / y.float()).floor())),
            // ProbLog's `rem` is Python's `%`, as its `mod` is.
            (Mod | Rem, &[I(x), I(y)]) => int(floor_mod(x, y)),
            (Mod | Rem, &[x, y]) => {
                let (x, y) = (x.float(), y.float());
                Ok(F(x - y * (x / y).floor()))
            }
            (Pow, &[x, y]) if x.float() == 0.0 && y.float() < 0.0 => Err(ZERO),
            (Pow, &[I(x), I(y)]) if y >= 0 => {
                int(u32::try_from(y).ok().and_then(|y| x.checked_pow(y)))
            }
            (Pow, &[x, y]) => Ok(F(x.float().powf(y.float()))),
            (Neg, &[I(x)]) => int(x.checked_neg()),
            (Neg, &[F(x)]) => Ok(F(-x)),
            (Plus, &[x]) => Ok(x),
            (Abs, &[I(x)]) => int(x.checked_abs()),
            (Abs, &[F(x)]) => Ok(F(x.abs())),
            // ProbLog's `sign` is `1 if x > 0 else -1 if x < 0 else 0`: an
            // integer for a float too.
            (Sign, &[x]) => Ok(I(match num_order(x, I(0)) {
                Some(std::cmp::Ordering::Greater) => 1,
                Some(std::cmp::Ordering::Less) => -1,
                _ => 0,
            })),
            // Python's `min` and `max` return the first of equal values.
            (Min, &[x, y]) => Ok(if num_order(y, x).is_some_and(|o| o.is_lt()) {
                y
            } else {
                x
            }),
            (Max, &[x, y]) => Ok(if num_order(y, x).is_some_and(|o| o.is_gt()) {
                y
            } else {
                x
            }),
            (BitAnd, &[I(x), I(y)]) => Ok(I(x & y)),
            (BitOr, &[I(x), I(y)]) => Ok(I(x | y)),
            (Xor, &[I(x), I(y)]) => Ok(I(x ^ y)),
            (Shl | Shr, &[I(_), I(y)]) if y < 0 => Err("a negative shift count"),
            // A shift that moves a bit out, or into the sign, overflows:
            // `checked_shl` refuses only a shift of 64 or more.
            (Shl, &[I(x), I(y)]) => int(u32::try_from(y)
                .ok()
                .and_then(|y| x.checked_shl(y))
                .filter(|&r| r >> y.min(63) == x)),
            (Shr, &[I(x), I(y)]) => Ok(I(x >> y.min(63))),
            (BitNot, &[I(x)]) => Ok(I(!x)),
            (BitAnd | BitOr | Xor | Shl | Shr | BitNot, _) => Err("a bit operation on a float"),
            (Float, &[x]) => Ok(F(x.float())),
            (Floor | Ceiling | Truncate, &[I(x)]) => Ok(I(x)),
            (Floor, &[F(x)]) => to_int(x.floor()),
            (Ceiling, &[F(x)]) => to_int(x.ceil()),
            (Truncate, &[F(x)]) => to_int(x.trunc()),
            (FractionalPart, &[I(_)]) => Ok(I(0)),
            (FractionalPart, &[F(x)]) => Ok(F(x - x.trunc())),
            (Sqrt, &[x]) if x.float() < 0.0 => Err(DOMAIN),
            (Sqrt, _) => float(f64::sqrt),
            (Exp, _) => float(f64::exp),
            (Log, &[x]) if x.float() <= 0.0 => Err(DOMAIN),
            (Log, _) => float(f64::ln),
            (Sin, _) => float(f64::sin),
            (Cos, _) => float(f64::cos),
            (Tan, _) => float(f64::tan),
            (Asin, _) => float(f64::asin),
            (Acos, _) => float(f64::acos),
            (Atan, _) => float(f64::atan),
            (Atan2, &[y, x]) => Ok(F(y.float().atan2(x.float()))),
            _ => unreachable!("{self:?} of {} arguments", args.len()),
        }
    }
}

#[derive(Default)]
struct Interner {
    names: Vec<Name>,
    ids: FxHashMap<Name, u32>,
}

impl Interner {
    fn intern(&mut self, s: &Name) -> u32 {
        if let Some(&i) = self.ids.get(s) {
            return i;
        }
        let i = self.names.len() as u32;
        self.names.push(s.clone());
        self.ids.insert(s.clone(), i);
        i
    }
}

type PredId = u32;

/// A body literal in internal form. Variables are indices into the rule's
/// substitution vector.
#[derive(Clone, Debug, PartialEq)]
enum Arg {
    Var(u32),
    Val(Val),
}

#[derive(Clone, Debug)]
enum ILit {
    Pos(PredId, Vec<Arg>),
    Neg(PredId, Vec<Arg>),
    Switch(PredId, Vec<Arg>),
    NegSwitch(PredId, Vec<Arg>),
    /// A comparison; the sides of one of terms are arguments.
    Cmp(CmpOp, IExpr, IExpr),
    /// `var is expr`; the variable may already be bound (then compared).
    Is(Arg, IExpr),
    /// `V = f(A..)`: `V` taken apart where it is bound, built otherwise.
    Build(Arg, u32, Vec<Arg>),
    Builtin(Builtin, Vec<Arg>, bool),
    Collect(Box<ICollect>),
}

/// A findall in internal form ([`crate::syntax::Collect`]).
#[derive(Clone, Debug)]
struct ICollect {
    aux: PredId,
    shared: Vec<Arg>,
    result: Arg,
    gather: Gather,
    text: Arc<str>,
}

/// An arithmetic expression in internal form.
#[derive(Clone, Debug, PartialEq)]
enum IExpr {
    Arg(Arg),
    Op(ArithFn, Vec<IExpr>),
}

impl IExpr {
    fn as_arg(&self) -> Option<&Arg> {
        match self {
            IExpr::Arg(a) => Some(a),
            IExpr::Op(..) => None,
        }
    }
}

/// What a counted rule records of its derivations ([`Derivation`]): its
/// clause's group, and the places in the walk of its body literals in the
/// clause's order.
#[derive(Clone, Debug)]
struct Counted {
    group: u32,
    order: Vec<usize>,
}

impl Counted {
    fn new(group: u32, ordered: &[usize]) -> Box<Self> {
        let mut order: Vec<usize> = (0..ordered.len()).collect();
        order.sort_by_key(|&k| ordered[k]);
        Box::new(Counted { group, order })
    }
}

#[derive(Clone, Debug, Default)]
struct IRule {
    head: (PredId, Vec<Arg>),
    /// Body literals, reordered so every negative/comparison literal comes
    /// right after the positive literals that bind its variables.
    body: Vec<ILit>,
    /// The place in the clause of each literal of `body`: ProbLog reads a
    /// body in the clause's order, which says where an arithmetic error
    /// is raised ([`defer`]).
    source: Vec<usize>,
    /// The key of each positive literal of `body`, where it has one
    /// ([`IsKey`]).
    keys: Vec<Option<IsKey>>,
    num_vars: u32,
    /// Of a rule of a predicate a findall reads.
    counted: Option<Box<Counted>>,
}

/// What a join looks a positive atom's tuples up by besides its bound
/// arguments: the value of `E` in a later `V is E` whose `E` reads only
/// variables of the atom, which the walk tests once the atom binds them.
/// Where `V` is bound when the walk enters the atom, the tuples that can
/// pass the test are those whose `E` evaluates to `V`: the posting list
/// of `V`'s value in the relation's index by `E` ([`Relation::keyed`]).
/// Without it the walk tried every tuple of the atom against the test: a
/// chain grounded from its bound end, `r(S, T) :- r(S, T1), step(T),
/// T1 is T + 1`, scanned every step for each new link, and a loop of
/// 3 000 steps entered 27 million body literals where its levels take
/// 63 000.
#[derive(Clone, Debug)]
struct IsKey {
    /// `V`.
    result: Arg,
    /// `E`, each variable the place in the atom's arguments that binds it.
    expr: IExpr,
}

/// The key of each positive atom of `body` ([`IsKey`]): the first `V is E`
/// after it whose `E` reads variables of the atom alone, one at least, and
/// whose `V` the atom does not bind, with no built-in or findall between,
/// whose errors the walk raises for the tuples the test then rejects.
fn keys(body: &[ILit]) -> Vec<Option<IsKey>> {
    // `e` with each variable the place of the argument that binds it, where
    // the atom of `args` binds them all and there is one.
    fn at_places(e: &IExpr, args: &[Arg], any: &mut bool) -> Option<IExpr> {
        Some(match e {
            IExpr::Arg(Arg::Var(v)) => {
                *any = true;
                let place = args.iter().position(|a| *a == Arg::Var(*v))?;
                IExpr::Arg(Arg::Var(place as u32))
            }
            IExpr::Arg(a) => IExpr::Arg(a.clone()),
            IExpr::Op(f, xs) => IExpr::Op(
                *f,
                xs.iter()
                    .map(|x| at_places(x, args, any))
                    .collect::<Option<_>>()?,
            ),
        })
    }
    body.iter()
        .enumerate()
        .map(|(i, l)| {
            let ILit::Pos(_, args) = l else {
                return None;
            };
            let between = |l: &&ILit| !matches!(l, ILit::Builtin(..) | ILit::Collect(_));
            body[i + 1..].iter().take_while(between).find_map(|l| {
                let ILit::Is(result, e) = l else {
                    return None;
                };
                let mut any = false;
                let expr = at_places(e, args, &mut any)?;
                let binds = matches!(result, Arg::Var(_)) && args.contains(result);
                (any && !binds).then(|| IsKey {
                    result: result.clone(),
                    expr,
                })
            })
        })
        .collect()
}

/// Whether `a` is bound once a walk of `body` reaches place `k`: a value,
/// or a variable that a literal before it can bind.
fn bound_at(body: &[ILit], k: usize, a: &Arg) -> bool {
    let Arg::Var(_) = a else {
        return true;
    };
    body[..k].iter().any(|l| match l {
        ILit::Pos(_, args) | ILit::Switch(_, args) | ILit::Builtin(_, args, _) => args.contains(a),
        ILit::Is(result, _) => result == a,
        ILit::Build(target, _, args) => target == a || args.contains(a),
        ILit::Collect(c) => c.result == *a,
        _ => false,
    })
}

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

/// Possible tuples of one predicate, each once, in the order derived, with
/// a per-argument index built lazily.
struct Relation {
    /// The tuples' values, `arity` to a tuple, in the order derived: one
    /// block for all, rather than one a tuple, which a table of millions
    /// allocated and freed one by one.
    vals: Vec<Val>,
    arity: usize,
    /// The atom of each tuple; [`AtomId::MAX`] for a control predicate's,
    /// which has none ([`Grounder::atom_id`]).
    ids: Vec<AtomId>,
    /// The tuples by the hash of their values ([`Relation::hash`]), but
    /// for a relation of arity zero, whose one tuple is `ids[0]` once
    /// derived ([`Relation::get`]): every switch of a ground program is
    /// one, and needs no table allocated. A table of tuples by their values
    /// held a copy of each: a gigabyte for TPC-H's six million line items.
    by_hash: ByHash,
    /// Atoms named by a negative literal inside their own recursive
    /// component before it is known whether they are possible, and their
    /// atoms. Derived, a tuple keeps its placeholder's atom; otherwise it
    /// ends up a derived atom without rules, which the simplifier treats as
    /// false.
    placeholders: Interned<Val>,
    placeholder_ids: Vec<AtomId>,
    /// `index[pos][val]` = tuple indices with that value at `pos`, for each
    /// position a join has bound, built when it is first bound: a join
    /// binds few of a wide table's positions (TPC-H's line items have 13).
    index: Vec<FxHashMap<Val, Vec<usize>>>,
    /// Number of tuples already indexed, by position.
    indexed: Vec<usize>,
    /// For each expression over a tuple's arguments that a join has looked
    /// tuples up by ([`IsKey`]), the tuple indices by the value it evaluates
    /// to, and the number of tuples indexed: built when a join first looks
    /// up by it, as `index` is ([`keyed`]).
    /// `None` in place of the lists where the expression is undefined
    /// over some tuple: the test raises ProbLog's error for that tuple, if
    /// the walk reaches it, and a key would pass the tuple over.
    keyed: Vec<(IExpr, Option<Postings>, usize)>,
}

/// Tuple indices by a value.
type Postings = FxHashMap<Val, Vec<usize>>;

impl Relation {
    fn new(arity: usize) -> Relation {
        Relation {
            vals: Vec::new(),
            arity,
            ids: Vec::new(),
            by_hash: ByHash::default(),
            placeholders: Interned::default(),
            placeholder_ids: Vec::new(),
            index: Vec::new(),
            indexed: Vec::new(),
            keyed: Vec::new(),
        }
    }

    /// The hash under which a tuple of `args` is kept.
    fn hash(args: &[Val]) -> u64 {
        rustc_hash::FxBuildHasher.hash_one(args)
    }

    /// The number of tuples.
    fn len(&self) -> usize {
        self.ids.len()
    }

    /// Tuple `t`.
    fn tuple(&self, t: usize) -> &[Val] {
        &self.vals[t * self.arity..(t + 1) * self.arity]
    }

    /// The atom of a derived tuple.
    fn get(&self, args: &[Val]) -> Option<AtomId> {
        self.find(Self::hash(args), args)
    }

    /// The place of a derived tuple in the order derived.
    fn place(&self, args: &[Val]) -> Option<usize> {
        if args.is_empty() {
            return (!self.ids.is_empty()).then_some(0);
        }
        let t = self
            .by_hash
            .find(Self::hash(args), |t| self.tuple(t as usize) == args)?;
        Some(t as usize)
    }

    /// The atom of a derived tuple whose hash is `h`.
    fn find(&self, h: u64, args: &[Val]) -> Option<AtomId> {
        if args.is_empty() {
            return self.ids.first().copied();
        }
        let t = self.by_hash.find(h, |t| self.tuple(t as usize) == args)?;
        Some(self.ids[t as usize])
    }

    /// Room for `n` more tuples.
    fn reserve(&mut self, n: usize) -> bool {
        self.vals.try_reserve(n * self.arity).is_ok()
            && self.ids.try_reserve(n).is_ok()
            && (self.arity == 0 || self.by_hash.try_reserve(n))
    }

    /// Adds the tuple `args`, whose hash is `h`, as atom `id`.
    fn push(&mut self, h: u64, args: &[Val], id: AtomId) {
        debug_assert_eq!(args.len(), self.arity, "a tuple of the relation's arity");
        if self.arity > 0 {
            let t = self.by_hash.push(h);
            debug_assert_eq!(t as usize, self.len(), "a tuple numbered in order");
        }
        self.vals.extend_from_slice(args);
        self.ids.push(id);
    }

    /// Indexes the tuples not yet indexed at position `pos`.
    fn ensure_index(&mut self, pos: usize) {
        if self.index.is_empty() {
            self.index = vec![FxHashMap::default(); self.arity];
            self.indexed = vec![0; self.arity];
        }
        for t in self.indexed[pos]..self.len() {
            self.index[pos]
                .entry(self.vals[t * self.arity + pos])
                .or_default()
                .push(t);
        }
        self.indexed[pos] = self.len();
    }

    /// The tuples among `s..e` that may have value `v` at each position
    /// `pos` of `bound`, and whose expression `keyed[k]` evaluates to `x`
    /// where `key` is `(k, x)`, in tuple order: those of the shortest
    /// posting list, or all of `s..e` where nothing is bound. The caller
    /// checks the other positions, and the test the key stands for. A
    /// posting list is in tuple order, so the range is a slice of it.
    fn candidates(
        &mut self,
        bound: &[(usize, Val)],
        key: Option<(usize, Val)>,
        (s, e): (usize, usize),
    ) -> Vec<usize> {
        if bound.is_empty() && key.is_none() {
            return (s..e).collect();
        }
        for &(pos, _) in bound {
            self.ensure_index(pos);
        }
        fn slice(list: Option<&Vec<usize>>, (s, e): (usize, usize)) -> &[usize] {
            let list = list.map_or(&[][..], |l| &l[..]);
            &list[list.partition_point(|&t| t < s)..list.partition_point(|&t| t < e)]
        }
        let (index, keyed) = (&self.index, &self.keyed);
        bound
            .iter()
            .map(|(pos, v)| slice(index[*pos].get(v), (s, e)))
            .chain(key.and_then(|(k, x)| Some(slice(keyed[k].1.as_ref()?.get(&x), (s, e)))))
            .min_by_key(|l| l.len())
            .map_or_else(|| (s..e).collect(), <[usize]>::to_vec)
    }
}

/// The place of `expr` in `p`'s [`Relation::keyed`], every tuple indexed
/// there by the value `expr` evaluates to over its arguments, as `V is E`
/// evaluates it, unless it is undefined over some tuple: the test that
/// raises the error for that tuple then reads every tuple.
fn keyed(g: &mut Grounder, p: PredId, expr: &IExpr) -> usize {
    let rel = &mut g.rels[p as usize];
    let k = match rel.keyed.iter().position(|(e, ..)| e == expr) {
        Some(k) => k,
        None => {
            rel.keyed
                .push((expr.clone(), Some(FxHashMap::default()), 0));
            rel.keyed.len() - 1
        }
    };
    let rel = &g.rels[p as usize];
    if rel.keyed[k].2 == rel.len() {
        return k;
    }
    let mut args = vec![None; rel.arity];
    // Every argument is bound: an expression without a value is undefined.
    let values: Option<Vec<(Val, usize)>> = (rel.keyed[k].2..rel.len())
        .map(|t| {
            for (a, v) in args.iter_mut().zip(rel.tuple(t)) {
                *a = Some(*v);
            }
            let n = eval_num(g, expr, &args).ok()?;
            Some((n.rounded().val(), t))
        })
        .collect();
    let n = rel.len();
    let (_, lists, indexed) = &mut g.rels[p as usize].keyed[k];
    match (lists.as_mut(), values) {
        (Some(by_value), Some(values)) => {
            for (x, t) in values {
                by_value.entry(x).or_default().push(t);
            }
        }
        _ => *lists = None,
    }
    *indexed = n;
    k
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
    /// round may walk it from one of its atoms ([`from_delta`]), by rule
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
    /// The body literals the walks entered ([`enter`]), the grounding's
    /// work, added to the thread's count ([`walked`]) when the grounder is
    /// dropped, whether its grounding was kept or given up.
    walked: u64,
    /// The values that grounding level by level proved, by atom
    /// ([`evaluate_by_levels`]).
    fixed: Vec<Option<bool>>,
    /// The atoms true in every world that a rule derived ([`ground_body`]).
    certain: Vec<bool>,
    /// The weights of the atoms of [`Facts`], by atom ([`load`]).
    weights: Vec<Option<Prob>>,
    /// Under a demand, the atoms of [`Facts`] no rule has read yet, by
    /// atom, those read, in the order of their first reads, and where
    /// each round of evaluation began among them
    /// ([`facts_as_read`]).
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

/// A level and a rank within it: the place of an atom of a stratum
/// grounded level by level.
type Key = (i64, u32);

/// A rule instance: its head's predicate and arguments, and its body.
type Instance = (PredId, Vec<Val>, Vec<GLit>);

/// The state of a stratum grounded level by level.
struct ByLevel {
    rank: FxHashMap<PredId, u32>,
    /// The last key completed, and the key being grounded.
    done: Option<Key>,
    current: Key,
    /// The rule instances whose heads are at later keys.
    deferred: BTreeMap<Key, Vec<Instance>>,
}

/// The level of an atom whose last argument is `v`: an integer, the
/// lowest level for any other value.
fn level_of(v: Option<&Val>) -> i64 {
    match v {
        Some(Val::Int(i)) => *i,
        _ => i64::MIN,
    }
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

    /// The value of the ground term `t`, its compound terms interned from
    /// the inside out, a list's spine in a loop.
    fn val(&mut self, t: &Term) -> Val {
        match t {
            Term::Const(s) => Val::Sym(self.syms.intern(s)),
            Term::Int(i) => Val::Int(*i),
            Term::Float(x) => Val::Float(x.0.to_bits()),
            Term::Var(_) => unreachable!("variables are not values"),
            Term::Compound(_) => {
                let mut work: Vec<(&Term, bool)> = vec![(t, false)];
                let mut vals: Vec<Val> = Vec::new();
                while let Some((t, done)) = work.pop() {
                    match t {
                        Term::Compound(c) if !done => {
                            work.push((t, true));
                            work.extend(c.args.iter().rev().map(|a| (a, false)));
                        }
                        Term::Compound(c) => {
                            let at = vals.len() - c.args.len();
                            let name = self.syms.intern(&c.name);
                            let v = self.intern_fn(name, &vals[at..], false);
                            vals.truncate(at);
                            vals.push(v);
                        }
                        other => vals.push(self.val(other)),
                    }
                }
                vals[0]
            }
        }
    }

    /// The term of a value, its compound terms built from their keys once,
    /// from the inside out, a list's spine in a loop.
    fn term_of(&mut self, v: Val) -> Term {
        let Val::Fn(id) = v else {
            return self.leaf_term(v);
        };
        let mut work: Vec<(u32, bool)> = vec![(id, false)];
        while let Some((id, ready)) = work.pop() {
            if self.terms.built.contains_key(&id) {
                continue;
            }
            let key = self.terms.keys.list(id as usize);
            if !ready {
                work.push((id, true));
                work.extend(key[1..].iter().rev().filter_map(|a| match a {
                    Val::Fn(a) => Some((*a, false)),
                    _ => None,
                }));
                continue;
            }
            let Val::Sym(name) = key[0] else {
                unreachable!("a term's key starts with its name")
            };
            let args = key[1..]
                .iter()
                .map(|&a| match a {
                    Val::Fn(a) => self.terms.built[&a].clone(),
                    a => self.leaf_term(a),
                })
                .collect();
            let t = Compound::term(self.syms.names[name as usize].clone(), args);
            self.terms.built.insert(id, t);
        }
        self.terms.built[&id].clone()
    }

    /// The term of a value that is no compound term.
    fn leaf_term(&self, v: Val) -> Term {
        match v {
            Val::Sym(s) => Term::Const(self.syms.names[s as usize].clone()),
            Val::Int(i) => Term::Int(i),
            Val::Float(b) => Term::Float(F64(f64::from_bits(b))),
            Val::Fn(_) => unreachable!("a compound term is built from its key"),
        }
    }

    /// The compound term `name(args)`, interned. A term a rule builds
    /// (`built`) is one deeper than the deepest built term among its
    /// arguments, and one deeper than [`MAX_DEPTH`] gives the grounding
    /// up: a recursion that builds ever deeper terms does not end. Where
    /// the allocator refuses the terms room, the grounding is given up
    /// ([`Grounder::room`]) and the value returned is read no more: the
    /// terms of a grammar's demands grow by blocks of gigabytes.
    fn intern_fn(&mut self, name: u32, args: &[Val], built: bool) -> Val {
        const ON_STACK: usize = 8;
        let mut on_stack = [Val::Int(0); ON_STACK + 1];
        let heap: Vec<Val>;
        let key: &[Val] = if args.len() <= ON_STACK {
            on_stack[0] = Val::Sym(name);
            on_stack[1..=args.len()].copy_from_slice(args);
            &on_stack[..=args.len()]
        } else {
            heap = std::iter::once(Val::Sym(name))
                .chain(args.iter().copied())
                .collect();
            &heap
        };
        if !self.room(|g| {
            g.terms.keys.try_reserve(1, key.len()) && g.terms.depths.try_reserve(1).is_ok()
        }) {
            return Val::Sym(name);
        }
        let (id, new) = self.terms.keys.id(key);
        if !new {
            return Val::Fn(id);
        }
        let depth = if built {
            1 + args
                .iter()
                .map(|a| match a {
                    Val::Fn(i) => self.terms.depths[*i as usize],
                    _ => 0,
                })
                .max()
                .unwrap_or(0)
        } else {
            0
        };
        if depth > MAX_DEPTH {
            let name = &self.syms.names[name as usize];
            self.fail(GroundError::Unbounded(format!(
                "a rule nests {name}/{} without end",
                args.len()
            )));
        }
        self.terms.depths.push(depth);
        Val::Fn(id)
    }

    /// The symbols `[]` and `'[|]'`.
    fn list_syms(&mut self) -> (u32, u32) {
        *self.lists.get_or_insert_with(|| {
            (
                self.syms.intern(&Name::from(NIL)),
                self.syms.intern(&Name::from(CONS)),
            )
        })
    }

    /// The items of the list `v`, and its tail after each number of items:
    /// `tails[k]` follows the first `k`, and the last is `[]` where the
    /// list is proper.
    fn spine(&self, v: Val, cons: u32) -> (Vec<Val>, Vec<Val>) {
        let (mut items, mut tails) = (Vec::new(), vec![v]);
        let mut v = v;
        while let Val::Fn(id) = v {
            let key = self.terms.keys.list(id as usize);
            if key.len() != 3 || key[0] != Val::Sym(cons) {
                break;
            }
            items.push(key[1]);
            v = key[2];
            tails.push(v);
        }
        (items, tails)
    }

    /// The items of the proper list `v`; `None` where it is none.
    fn items(&mut self, v: Val) -> Option<Vec<Val>> {
        let (nil, cons) = self.list_syms();
        let (items, tails) = self.spine(v, cons);
        (tails.last() == Some(&Val::Sym(nil))).then_some(items)
    }

    /// The list of `items` followed by `tail`.
    fn make_list(&mut self, items: &[Val], tail: Val) -> Val {
        let (_, cons) = self.list_syms();
        items
            .iter()
            .rev()
            .fold(tail, |acc, &x| self.intern_fn(cons, &[x, acc], false))
    }

    /// The number a value evaluates to: a number, or a compound term of
    /// arithmetic functions over numbers, evaluated from the inside out.
    /// ProbLog stops on any other term, as on a function undefined at its
    /// arguments.
    fn num(&self, v: Val) -> Result<Num, NoValue> {
        enum Step {
            Visit(Val),
            Apply(ArithFn, usize),
        }
        let leaf = |v: Val| match v {
            Val::Int(i) => Ok(Num::I(i)),
            Val::Float(b) => Ok(Num::F(f64::from_bits(b))),
            Val::Sym(name) => Err(NoValue::Stops(format!(
                "{}/0 is not an arithmetic function",
                self.syms.names[name as usize]
            ))),
            Val::Fn(_) => unreachable!("visited"),
        };
        if !matches!(v, Val::Fn(_)) {
            return leaf(v);
        }
        let mut work = vec![Step::Visit(v)];
        let mut nums: Vec<Num> = Vec::new();
        while let Some(step) = work.pop() {
            match step {
                Step::Visit(Val::Fn(id)) => {
                    let key = self.terms.keys.list(id as usize);
                    let Val::Sym(name) = key[0] else {
                        unreachable!("a term's key starts with its name")
                    };
                    let name = &self.syms.names[name as usize];
                    let arity = key.len() - 1;
                    let f = ArithFn::of(name, arity).ok_or_else(|| {
                        NoValue::Stops(format!("{name}/{arity} is not an arithmetic function"))
                    })?;
                    work.push(Step::Apply(f, arity));
                    work.extend(key[1..].iter().rev().map(|&a| Step::Visit(a)));
                }
                Step::Visit(v) => nums.push(leaf(v)?),
                Step::Apply(f, n) => {
                    let at = nums.len() - n;
                    let r = f.value(&nums[at..])?;
                    nums.truncate(at);
                    nums.push(r);
                }
            }
        }
        Ok(nums.pop().expect("one value"))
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
    /// under a demand ([`facts_as_read`]).
    fn new_round(&mut self) {
        if !self.unread.is_empty() {
            self.read_rounds.push(self.read.len());
        }
    }

    /// Whether atom `id` is true in every world by a rule whose body
    /// atoms are ([`ground_body`]).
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

/// Compile the clauses to internal form, checking safety; a `counted`
/// rule records its derivations ([`Derivation`]).
fn compile_rule<'a>(
    g: &mut Grounder<'a>,
    clause: &'a Clause,
    counted: bool,
) -> Result<IRule, GroundError> {
    let mut vars: FxHashMap<String, u32> = FxHashMap::default();
    let var_of = |t: &Term, vars: &mut FxHashMap<String, u32>, g: &mut Grounder<'a>| -> Arg {
        match t {
            Term::Var(v) => {
                let n = vars.len() as u32;
                Arg::Var(*vars.entry(v.clone()).or_insert(n))
            }
            other => Arg::Val(g.val(other)),
        }
    };
    let head_atom = &clause.heads[0].atom;
    let head_pred = g.pred(&head_atom.name, head_atom.args.len(), None);
    if g.preds[head_pred as usize].switch.is_some() {
        return Err(GroundError::Unsupported(format!(
            "rule head {} is a probabilistic switch predicate",
            head_atom
        )));
    }

    // Order the body so every literal has its variables bound (shared with
    // the magic-set rewrite), then compile in that order. Each atom's
    // predicate is looked up once, here: a predicate not known yet is no
    // switch, and is registered below in the order of the schedule.
    let mut known = std::mem::take(&mut g.known);
    known.clear();
    known.extend(clause.body.iter().map(|l| match l {
        Literal::Pos(a) | Literal::Neg(a) => g.pred_id(&a.name, a.args.len()),
        _ => None,
    }));
    let ordered = schedule_rule(
        clause,
        |i| known[i].is_some_and(|(_, switch)| switch),
        |i| g.keys_of(&clause.body[i]),
    )?;
    let mut body: Vec<ILit> = Vec::with_capacity(ordered.len());
    for &i in &ordered {
        match &clause.body[i] {
            Literal::Pos(a) | Literal::Neg(a) => {
                // A predicate not yet known is no switch: every switch is
                // registered before the rules are compiled.
                let (p, switch) =
                    known[i].unwrap_or_else(|| (g.pred(&a.name, a.args.len(), None), false));
                let args: Vec<Arg> = a.args.iter().map(|t| var_of(t, &mut vars, g)).collect();
                body.push(match (matches!(&clause.body[i], Literal::Pos(_)), switch) {
                    (true, true) => ILit::Switch(p, args),
                    (true, false) => ILit::Pos(p, args),
                    (false, true) => ILit::NegSwitch(p, args),
                    (false, false) => ILit::Neg(p, args),
                });
            }
            // `V = f(A..)`, its arguments flat ([`super::terms`]).
            Literal::Cmp(CmpOp::Eq, x, y)
                if x.is_var() && !y.is_ground() && y.as_compound().is_some()
                    || y.is_var() && !x.is_ground() && x.as_compound().is_some() =>
            {
                let (v, t) = if x.is_var() { (x, y) } else { (y, x) };
                let (name, args) = t.as_compound().expect("a compound side");
                let target = var_of(v, &mut vars, g);
                let name = g.syms.intern(name);
                let args = args.iter().map(|a| var_of(a, &mut vars, g)).collect();
                body.push(ILit::Build(target, name, args));
            }
            Literal::Cmp(op, a, b) if op.arithmetic() => {
                let a = compile_expr(a, &mut vars, g, &var_of)?;
                let b = compile_expr(b, &mut vars, g, &var_of)?;
                body.push(ILit::Cmp(*op, a, b));
            }
            Literal::Cmp(op, a, b) => {
                let a = IExpr::Arg(var_of(a, &mut vars, g));
                let b = IExpr::Arg(var_of(b, &mut vars, g));
                body.push(ILit::Cmp(*op, a, b));
            }
            Literal::Is(v, e) => {
                if !v.is_ground() && !v.is_var() {
                    return Err(GroundError::Unsupported(format!(
                        "{clause}: the left side of is/2 is a compound term"
                    )));
                }
                let v = var_of(v, &mut vars, g);
                let e = compile_expr(e, &mut vars, g, &var_of)?;
                body.push(ILit::Is(v, e));
            }
            Literal::Builtin(b, args, negated) => {
                let args = args.iter().map(|a| var_of(a, &mut vars, g)).collect();
                body.push(ILit::Builtin(*b, args, *negated));
            }
            Literal::Collect(c) => {
                let aux = g.pred(&c.aux, c.arity, None);
                let shared = c.shared.iter().map(|a| var_of(a, &mut vars, g)).collect();
                let result = var_of(&c.result, &mut vars, g);
                body.push(ILit::Collect(Box::new(ICollect {
                    aux,
                    shared,
                    result,
                    gather: c.gather,
                    text: c.text.clone(),
                })));
            }
            Literal::Findall(_) => {
                return Err(GroundError::Unsupported(format!(
                    "{clause}: a findall reached the grounder unlowered"
                )));
            }
        }
    }
    let head_args: Vec<Arg> = head_atom
        .args
        .iter()
        .map(|t| var_of(t, &mut vars, g))
        .collect();
    g.known = known;
    let counted = counted.then(|| {
        g.preds[head_pred as usize].counted = true;
        Counted::new(clause.group, &ordered)
    });
    Ok(IRule {
        head: (head_pred, head_args),
        keys: keys(&body),
        body,
        source: ordered,
        num_vars: vars.len() as u32,
        counted,
    })
}

/// The arithmetic expression `t`: its compound terms are functions.
fn compile_expr<'a>(
    t: &Term,
    vars: &mut FxHashMap<String, u32>,
    g: &mut Grounder<'a>,
    var_of: &impl Fn(&Term, &mut FxHashMap<String, u32>, &mut Grounder<'a>) -> Arg,
) -> Result<IExpr, GroundError> {
    let Some((name, args)) = t.as_compound() else {
        return Ok(IExpr::Arg(var_of(t, vars, g)));
    };
    let f = ArithFn::of(name, args.len()).ok_or_else(|| {
        GroundError::Unsupported(format!(
            "{name}/{} is not an arithmetic function, in {t}",
            args.len()
        ))
    })?;
    let args = args
        .iter()
        .map(|a| compile_expr(a, vars, g, var_of))
        .collect::<Result<_, _>>()?;
    Ok(IExpr::Op(f, args))
}

/// The value of `a` under `subst`; `None` where it is an unbound variable.
fn arg_val(a: &Arg, subst: &[Option<Val>]) -> Option<Val> {
    match a {
        Arg::Var(v) => subst[*v as usize],
        Arg::Val(v) => Some(*v),
    }
}

/// The value of `a` under `subst`, or [`NoValue::Fails`] where it is an
/// unbound variable.
fn bound_val(a: &Arg, subst: &[Option<Val>]) -> Result<Val, NoValue> {
    arg_val(a, subst).ok_or(NoValue::Fails)
}

/// The number `e` evaluates to under `subst`, or why it has none.
fn eval_num(g: &Grounder, e: &IExpr, subst: &[Option<Val>]) -> Result<Num, NoValue> {
    match e {
        IExpr::Arg(a) => g.num(bound_val(a, subst)?),
        IExpr::Op(f, args) => {
            let mut xs = [Num::I(0); 2];
            for (x, a) in xs.iter_mut().zip(args) {
                *x = eval_num(g, a, subst)?;
            }
            f.value(&xs[..args.len()])
        }
    }
}

/// A side of a comparison: a term, or the number it evaluates to where the
/// comparison is arithmetic and it is a compound term or an expression.
fn side(g: &Grounder, e: &IExpr, subst: &[Option<Val>], arithmetic: bool) -> Result<Val, NoValue> {
    match e {
        IExpr::Arg(a) => {
            let v = bound_val(a, subst)?;
            if arithmetic && matches!(v, Val::Fn(_)) {
                g.num(v).map(Num::val)
            } else {
                Ok(v)
            }
        }
        IExpr::Op(..) => eval_num(g, e, subst).map(Num::val),
    }
}

/// Whether `x op y` holds of two values. Two terms are equal where their
/// values are, every ground term being interned once.
fn compare(g: &mut Grounder, op: CmpOp, x: Val, y: Val) -> bool {
    match op {
        CmpOp::Eq | CmpOp::Identical => x == y,
        CmpOp::Ne | CmpOp::NotIdentical => x != y,
        _ => {
            let (a, b) = (g.term_of(x), g.term_of(y));
            op.holds(&a, &b)
        }
    }
}

/// Binds the unbound variables of `args` to `vals`, recording them in
/// `bound`; false where a bound one, or a constant, differs.
fn unify_args(args: &[Arg], vals: &[Val], subst: &mut [Option<Val>], bound: &mut Vec<u32>) -> bool {
    for (a, &v) in args.iter().zip(vals) {
        match a {
            Arg::Val(c) if *c != v => return false,
            Arg::Val(_) => {}
            Arg::Var(x) => match subst[*x as usize] {
                None => {
                    subst[*x as usize] = Some(v);
                    bound.push(*x);
                }
                Some(b) if b != v => return false,
                Some(_) => {}
            },
        }
    }
    true
}

/// The flattenings of `v`, as `flatten/2`'s clauses give them: `[]` is no
/// item, a list cell the flattenings of its head followed by those of its
/// tail, and anything else, a cell of a list that is not proper among
/// them, itself.
fn flattened(g: &mut Grounder, v: Val, nil: Val, cons: u32) -> Vec<Vec<Val>> {
    if v == nil {
        return vec![Vec::new()];
    }
    let (items, tails) = g.spine(v, cons);
    let mut out = Vec::new();
    if let (Some(&head), Some(&tail)) = (items.first(), tails.get(1)) {
        let tails = flattened(g, tail, nil, cons);
        for h in flattened(g, head, nil, cons) {
            for t in &tails {
                out.push(h.iter().chain(t).copied().collect());
            }
        }
    }
    if g.items(v).is_none() {
        out.push(vec![v]);
    }
    out
}

/// The argument tuples of the solutions of a built-in under the values
/// bound of its arguments, in the order ProbLog's library enumerates them;
/// the caller unifies each with the arguments. `between/3` enumerating its
/// range is the caller's ([`ground_body`]).
fn solutions(g: &mut Grounder, b: Builtin, vals: &[Option<Val>]) -> Vec<Vec<Val>> {
    let (nil, cons) = g.list_syms();
    let nil = Val::Sym(nil);
    let one = |sol: Vec<Val>| vec![sol];
    match b {
        Builtin::Member => {
            let l = vals[1].expect("mode");
            let (items, _) = g.spine(l, cons);
            items.into_iter().map(|x| vec![x, l]).collect()
        }
        Builtin::Memberchk => {
            let l = vals[1].expect("mode");
            let (items, _) = g.spine(l, cons);
            let first = match vals[0] {
                Some(x) => items.into_iter().find(|&y| y == x),
                None => items.first().copied(),
            };
            first.map_or_else(Vec::new, |x| one(vec![x, l]))
        }
        Builtin::Append => append_solutions(g, vals, nil, cons),
        Builtin::Length => {
            let l = vals[0].expect("mode");
            g.items(l)
                .map_or_else(Vec::new, |items| one(vec![l, Val::Int(items.len() as i64)]))
        }
        Builtin::Last => {
            let l = vals[0].expect("mode");
            match g.items(l).and_then(|items| items.last().copied()) {
                Some(x) => one(vec![l, x]),
                None => Vec::new(),
            }
        }
        Builtin::Select
        | Builtin::Nth0
        | Builtin::Nth1
        | Builtin::Reverse
        | Builtin::SumList
        | Builtin::Sort
        | Builtin::AppendLists
        | Builtin::Flatten => list_builtin_solutions(g, b, vals, nil, cons),
        // The element itself, the later of equal ones: `M > X` keeps `M`
        // and `M =< X` takes `X`.
        Builtin::MaxList | Builtin::MinList => extremum_list(g, b, vals[0].expect("mode")),
        // The pairs `(G, V)` of a list by their groups `G`, in the order of
        // each group's first pair, a group with its values in order, as
        // ProbLog's library(lists) groups them.
        Builtin::EnumGroups => enum_groups(g, vals[0].expect("mode"), nil),
        Builtin::Between => match (vals[0], vals[1], vals[2]) {
            (Some(Val::Int(lo)), Some(Val::Int(hi)), Some(x)) => match x {
                Val::Int(x) if lo <= x && x <= hi => {
                    one(vec![Val::Int(lo), Val::Int(hi), Val::Int(x)])
                }
                _ => Vec::new(),
            },
            _ => Vec::new(),
        },
        // The set predicates and delete/3 over the items of a proper list,
        // each tested against the second argument: the items of a list, as
        // memberchk/2 reads them, or a term.
        Builtin::Subset
        | Builtin::Intersection
        | Builtin::Union
        | Builtin::Subtract
        | Builtin::Delete => set_solutions(g, b, vals, nil, cons),
        // Integers only, as ProbLog's plus/3: the third from the first two,
        // or one of those from the other and the third.
        Builtin::Plus => plus_solutions(vals),
        // The order of the two terms in the standard order: `<`, `=` or `>`.
        Builtin::Compare => {
            let (a, b) = (vals[1].expect("mode"), vals[2].expect("mode"));
            let (x, y) = (g.term_of(a), g.term_of(b));
            let order = match term_cmp(&x, &y) {
                std::cmp::Ordering::Less => "<",
                std::cmp::Ordering::Equal => "=",
                std::cmp::Ordering::Greater => ">",
            };
            let order = Val::Sym(g.syms.intern(&Name::from(order)));
            one(vec![order, a, b])
        }
        Builtin::IsList => {
            let l = vals[0].expect("mode");
            g.items(l).map_or_else(Vec::new, |_| one(vec![l]))
        }
        // A value is never a variable.
        Builtin::Var => Vec::new(),
        Builtin::Nonvar => one(vec![vals[0].expect("mode")]),
        // `T =.. L`: the list of a term's name and arguments, `[T]` for an
        // atom or a number; or the term of such a list.
        Builtin::Univ => univ_solutions(g, vals, nil),
        // The test before a call of a goal that is a variable.
        Builtin::Callable => callable_solutions(g, vals),
    }
}

fn list_builtin_solutions(
    g: &mut Grounder,
    b: Builtin,
    vals: &[Option<Val>],
    nil: Val,
    cons: u32,
) -> Vec<Vec<Val>> {
    let one = |sol: Vec<Val>| vec![sol];
    match b {
        // Each item with the list without it, from the first.
        Builtin::Select => {
            let l = vals[1].expect("mode");
            let (items, tails) = g.spine(l, cons);
            let end = tails[items.len()];
            (0..items.len())
                .map(|k| {
                    let rest: Vec<Val> =
                        items[..k].iter().chain(&items[k + 1..]).copied().collect();
                    vec![items[k], l, g.make_list(&rest, end)]
                })
                .collect()
        }
        Builtin::Nth0 | Builtin::Nth1 => {
            let base = i64::from(b == Builtin::Nth1);
            let l = vals[1].expect("mode");
            let (items, _) = g.spine(l, cons);
            match vals[0] {
                Some(Val::Int(i)) => usize::try_from(i - base)
                    .ok()
                    .and_then(|k| items.get(k))
                    .map_or_else(Vec::new, |&x| one(vec![Val::Int(i), l, x])),
                Some(_) => Vec::new(),
                None => items
                    .into_iter()
                    .enumerate()
                    .map(|(k, x)| vec![Val::Int(k as i64 + base), l, x])
                    .collect(),
            }
        }
        Builtin::Reverse => {
            let l = vals[0].expect("mode");
            g.items(l).map_or_else(Vec::new, |mut items| {
                items.reverse();
                let r = g.make_list(&items, nil);
                one(vec![l, r])
            })
        }
        // `B is A + X` from `A = 0`, left to right.
        Builtin::SumList => {
            let l = vals[0].expect("mode");
            let sum = g.items(l).map(|items| {
                items.iter().try_fold(Num::I(0), |acc, &x| {
                    Ok::<_, NoValue>(ArithFn::Add.value(&[acc, g.num(x)?])?.rounded())
                })
            });
            match sum {
                Some(Ok(s)) => one(vec![l, s.val()]),
                Some(Err(why)) => {
                    if let Some(e) = why.error() {
                        g.fail(e);
                    }
                    Vec::new()
                }
                None => Vec::new(),
            }
        }
        // The items in the standard order of terms, equal ones once.
        Builtin::Sort => {
            let l = vals[0].expect("mode");
            let (mut items, _) = g.spine(l, cons);
            items.sort_by(|&x, &y| term_cmp(&g.term_of(x), &g.term_of(y)));
            items.dedup();
            let s = g.make_list(&items, nil);
            one(vec![l, s])
        }
        // The lists concatenated, the last as the tail, as `append/2`'s
        // clauses concatenate them.
        Builtin::AppendLists => {
            let lists = g.items(vals[0].expect("mode"));
            let Some((&last, init)) = lists.as_deref().and_then(<[Val]>::split_last) else {
                return match lists {
                    Some(_) => one(vec![vals[0].expect("mode"), nil]),
                    None => Vec::new(),
                };
            };
            let mut items = Vec::new();
            for &l in init {
                match g.items(l) {
                    Some(xs) => items.extend(xs),
                    None => return Vec::new(),
                }
            }
            let joined = g.make_list(&items, last);
            one(vec![vals[0].expect("mode"), joined])
        }
        Builtin::Flatten => {
            let l = vals[0].expect("mode");
            flattened(g, l, nil, cons)
                .into_iter()
                .map(|items| vec![l, g.make_list(&items, nil)])
                .collect()
        }
        _ => unreachable!(),
    }
}

fn plus_solutions(vals: &[Option<Val>]) -> Vec<Vec<Val>> {
    let int = |v: Option<Val>| match v {
        Some(Val::Int(i)) => Some(Some(i)),
        None => Some(None),
        Some(_) => None,
    };
    let sol = match (int(vals[0]), int(vals[1]), int(vals[2])) {
        (Some(Some(x)), Some(Some(y)), Some(_)) => x.checked_add(y).map(|z| [x, y, z]),
        (Some(Some(x)), Some(None), Some(Some(z))) => z.checked_sub(x).map(|y| [x, y, z]),
        (Some(None), Some(Some(y)), Some(Some(z))) => z.checked_sub(y).map(|x| [x, y, z]),
        _ => None,
    };
    sol.map_or_else(Vec::new, |s| vec![s.map(Val::Int).to_vec()])
}

fn univ_solutions(g: &mut Grounder, vals: &[Option<Val>], nil: Val) -> Vec<Vec<Val>> {
    match vals {
        [Some(t), _] => {
            let parts = match *t {
                Val::Fn(id) => g.terms.keys.list(id as usize).to_vec(),
                v => vec![v],
            };
            let l = g.make_list(&parts, nil);
            vec![vec![*t, l]]
        }
        [None, Some(l)] => match univ(g, *l) {
            Ok(t) => vec![vec![t, *l]],
            Err(e) => {
                g.fail(e);
                Vec::new()
            }
        },
        _ => unreachable!("mode"),
    }
}

fn append_solutions(g: &mut Grounder, vals: &[Option<Val>], nil: Val, cons: u32) -> Vec<Vec<Val>> {
    match (vals[0], vals[1], vals[2]) {
        (Some(a), Some(b), _) => match g.items(a) {
            Some(items) => vec![vec![a, b, g.make_list(&items, b)]],
            None => Vec::new(),
        },
        (a, b, Some(c)) => {
            let (items, tails) = g.spine(c, cons);
            // The splits a bound prefix or suffix names, or all of them.
            let splits: Vec<usize> = match (a, b) {
                (Some(a), _) => match g.items(a) {
                    Some(p) if items.starts_with(&p) => vec![p.len()],
                    _ => Vec::new(),
                },
                (None, Some(b)) => tails.iter().position(|&t| t == b).into_iter().collect(),
                (None, None) => (0..tails.len()).collect(),
            };
            splits
                .into_iter()
                .map(|k| vec![g.make_list(&items[..k], nil), tails[k], c])
                .collect()
        }
        _ => unreachable!("append/3's mode"),
    }
}

fn extremum_list(g: &mut Grounder, b: Builtin, l: Val) -> Vec<Vec<Val>> {
    let keeps = if b == Builtin::MaxList {
        std::cmp::Ordering::Greater
    } else {
        std::cmp::Ordering::Less
    };
    let best = g.items(l).and_then(|items| {
        let (&first, rest) = items.split_first()?;
        rest.iter().try_fold(first, |m, &x| {
            let ord = num_order(g.num(m).ok()?, g.num(x).ok()?)?;
            Some(if ord == keeps { m } else { x })
        })
    });
    best.map_or_else(Vec::new, |m| vec![vec![l, m]])
}

fn enum_groups(g: &mut Grounder, l: Val, nil: Val) -> Vec<Vec<Val>> {
    let Some(pairs) = g.items(l) else {
        return Vec::new();
    };
    let mut groups: Vec<(Val, Vec<Val>)> = Vec::new();
    let mut index: FxHashMap<Val, usize> = FxHashMap::default();
    for p in pairs {
        let Val::Fn(id) = p else {
            return Vec::new();
        };
        let &[_, k, v, ..] = g.terms.keys.list(id as usize) else {
            return Vec::new();
        };
        let at = *index.entry(k).or_insert_with(|| {
            groups.push((k, Vec::new()));
            groups.len() - 1
        });
        groups[at].1.push(v);
    }
    groups
        .into_iter()
        .map(|(k, vs)| vec![l, k, g.make_list(&vs, nil)])
        .collect()
}

fn set_solutions(
    g: &mut Grounder,
    b: Builtin,
    vals: &[Option<Val>],
    nil: Val,
    cons: u32,
) -> Vec<Vec<Val>> {
    let (l, other) = (vals[0].expect("mode"), vals[1].expect("mode"));
    let Some(items) = g.items(l) else {
        return Vec::new();
    };
    let set = match b {
        Builtin::Delete => vec![other],
        _ => g.spine(other, cons).0,
    };
    let kept = |keep_members: bool| -> Vec<Val> {
        items
            .iter()
            .copied()
            .filter(|x| set.contains(x) == keep_members)
            .collect()
    };
    match b {
        Builtin::Subset if items.iter().all(|x| set.contains(x)) => vec![vec![l, other]],
        Builtin::Subset => Vec::new(),
        Builtin::Intersection => vec![vec![l, other, g.make_list(&kept(true), nil)]],
        // `union(Xs, Ys, R)`: the items not in `Ys`, then `Ys`.
        Builtin::Union => vec![vec![l, other, g.make_list(&kept(false), other)]],
        _ => vec![vec![l, other, g.make_list(&kept(false), nil)]],
    }
}

fn callable_solutions(g: &mut Grounder, vals: &[Option<Val>]) -> Vec<Vec<Val>> {
    let vals: Vec<Val> = vals.iter().map(|v| v.expect("mode")).collect();
    let goal = match vals[0] {
        Val::Sym(name) => Some((name, 0)),
        Val::Fn(id) => match g.terms.keys.list(id as usize) {
            [Val::Sym(name), args @ ..] => Some((*name, args.len())),
            _ => unreachable!("a term's key starts with its name"),
        },
        Val::Int(_) | Val::Float(_) => None,
    };
    let outcome = match goal {
        Some((name, k)) => callable(g, name, k, &vals[1..]),
        None => Err(GroundError::Unsupported(format!(
            "call/N of {}, which is no goal (ProbLog's type error)",
            g.term_of(vals[0])
        ))),
    };
    match outcome {
        Ok(true) => vec![vals],
        Ok(false) => Vec::new(),
        Err(e) => {
            g.fail(e);
            Vec::new()
        }
    }
}

/// Whether `call/(n + 1)` calls the goal of the name `name` and `k`
/// arguments that `'$callable'(G, n, Callable, Unknown)` tests
/// ([`Builtin::Callable`]), whose arguments after the goal are `test`:
/// where an item `name/k` of the list `Callable` says that the program
/// defines it. ProbLog stops on another goal, with its `UnknownClause`
/// where no clause defines it, unless `Unknown` is `fail`
/// (`:- unknown(fail).`), where it fails. tddlog calls a built-in only
/// where it is written, not through a variable, and refuses it.
fn callable(g: &mut Grounder, name: u32, k: usize, test: &[Val]) -> Result<bool, GroundError> {
    let &[Val::Int(n), list, Val::Sym(unknown)] = test else {
        unreachable!("the library writes the test")
    };
    let items = g.items(list).expect("the library writes a list");
    let listed = items.iter().any(|&item| match item {
        Val::Fn(id) => {
            let key = g.terms.keys.list(id as usize);
            key[1] == Val::Sym(name) && key[2] == Val::Int(k as i64)
        }
        _ => false,
    });
    if listed {
        return Ok(true);
    }
    let pred = g.syms.names[name as usize].clone();
    let arity = k + n as usize;
    // ProbLog's call/N finds no clauses for a conjunction or a
    // disjunction.
    let builtin = super::terms::problog_builtin(&pred, arity) && !matches!(&*pred, "," | ";");
    if !builtin && &*g.syms.names[unknown as usize] == "fail" {
        return Ok(false);
    }
    let through = format!("called through call/{}", n + 1);
    Err(if builtin {
        GroundError::Unsupported(format!(
            "{pred}/{arity}, a built-in {through}, which tddlog calls only where the program \
             writes its name"
        ))
    } else {
        GroundError::NoClauses(format!("{pred}/{arity}, {through}"))
    })
}

/// The term `T` of `T =.. l` for a ground `l`: its only item, or the
/// compound of its first item, an atom, over the others. ProbLog's call
/// mode error otherwise.
fn univ(g: &mut Grounder, l: Val) -> Result<Val, GroundError> {
    let error = |g: &mut Grounder, why: &str| {
        GroundError::Unsupported(format!(
            "_ =.. {}: {why} (ProbLog's call mode error)",
            g.term_of(l)
        ))
    };
    match g.items(l).as_deref() {
        Some([t]) => Ok(*t),
        Some([Val::Sym(name), args @ ..]) if !args.is_empty() => Ok(g.intern_fn(*name, args, true)),
        Some([]) => Err(error(g, "an empty list")),
        Some(_) => Err(error(g, "its first item is no atom")),
        None => Err(error(g, "no list")),
    }
}

/// The lists of the template values of the solutions of a findall's goal
/// whose shared variables have the values `shared`, each with the literal
/// of the worlds where it is the list ([`lists::collect`]); `None` where the
/// grounding is given up.
fn collect(g: &mut Grounder, c: &ICollect, shared: &[Val]) -> Option<Vec<lists::Listed>> {
    let k = shared.len();
    let bound: Vec<(usize, Val)> = shared.iter().copied().enumerate().collect();
    let candidates = {
        let rel = &mut g.rels[c.aux as usize];
        let all = (0, rel.len());
        rel.candidates(&bound, None, all)
    };
    let rel = &g.rels[c.aux as usize];
    let answers: Vec<(Val, u32)> = candidates
        .into_iter()
        .filter(|&t| rel.tuple(t)[..k] == *shared)
        .map(|t| (rel.tuple(t)[k], rel.ids[t]))
        .collect();
    match lists::collect(g, &answers, c.gather, &c.text) {
        Ok(l) => Some(l),
        Err(e) => {
            g.fail(e);
            None
        }
    }
}

/// The atoms of a findall's proofs: a switch is a leaf but where it is
/// certain or impossible, an atom of a counted predicate is derived by its
/// derivations, and the atoms of its lists by the rules they were given.
impl lists::Source for Grounder<'_> {
    fn node(&mut self, a: u32) -> lists::Node {
        if let Some(t) = self.truth(a) {
            return if t {
                lists::Node::True
            } else {
                lists::Node::False
            };
        }
        let pred = &self.preds[self.atoms[a as usize].0 as usize];
        if pred.switch.is_some() {
            return lists::Node::Leaf;
        }
        let derivations = self.derivations.remove(&a).unwrap_or_default();
        lists::Node::Derived(
            derivations
                .into_iter()
                .map(|d| {
                    let steps = d
                        .parts
                        .iter()
                        .filter_map(|p| match *p {
                            Part::Atom(b) => Some(lists::Step::Pos(b)),
                            Part::Neg(b) => Some(lists::Step::Neg(b)),
                            Part::Rank(r) => Some(lists::Step::Rank(r)),
                            Part::None => None,
                        })
                        .collect();
                    (d.group, steps)
                })
                .collect(),
        )
    }

    fn truth(&mut self, a: u32) -> Option<bool> {
        let pred = &self.preds[self.atoms[a as usize].0 as usize];
        match &pred.switch {
            Some(Weights::Fixed(q)) if *q == Prob::TRUE => Some(true),
            Some(Weights::Fixed(q)) if *q == Prob::FALSE => Some(false),
            Some(_) => None,
            None => self.fixed(a).or(self.certain(a).then_some(true)),
        }
    }

    fn known(&mut self) -> &mut FxHashMap<u32, Rc<[lists::Proof]>> {
        &mut self.proofs
    }

    fn list(&mut self, items: &[Val]) -> Val {
        let (nil, _) = self.list_syms();
        self.make_list(items, Val::Sym(nil))
    }

    fn show(&mut self, a: u32) -> String {
        self.display_atom(a).to_string()
    }

    fn fresh(&mut self) -> Result<u32, GroundError> {
        static STATES: LazyLock<Name> = LazyLock::new(|| Name::from(lists::LISTS));
        let (p, n) = match self.states {
            Some(s) => s,
            None => (self.pred(&STATES, 1, None), 0),
        };
        self.states = Some((p, n + 1));
        match self.atom_id(p, &[Val::Int(n)]) {
            (AtomId::MAX, _) => Err(GroundError::OutOfMemory),
            (id, _) => Ok(id),
        }
    }

    fn rule(&mut self, head: u32, body: &[lists::Lit]) -> Result<(), GroundError> {
        let lits: Vec<GLit> = body
            .iter()
            .map(|&(pos, a)| if pos { GLit::Pos(a) } else { GLit::Neg(a) })
            .collect();
        let parts = body
            .iter()
            .map(|&(pos, a)| if pos { Part::Atom(a) } else { Part::Neg(a) })
            .collect();
        self.derivations.entry(head).or_default().push(Derivation {
            body: lits.clone(),
            group: 0,
            stamp: self.stamp,
            parts,
        });
        let mut lits = lits;
        lits.sort_unstable();
        lits.dedup();
        self.keep_rule(GroundRule::new(head, lits));
        self.check()
    }
}

/// The weights of the switch atom `id` of head `index` of `clause`, whose
/// probabilities are flexible: the atom's last `heads` arguments are the
/// heads' probabilities in this instance of the clause
/// ([`Weights::Flexible`]). A probability that is not a number in [0, 1],
/// or that passes one with the others, is an error, as in ProbLog.
fn flexible_weights(
    g: &Grounder,
    id: AtomId,
    index: usize,
    heads: usize,
    clause: &str,
) -> Result<Prob, GroundError> {
    let (_, args) = g.args_of(id);
    let mut masses = Vec::with_capacity(heads);
    for &v in &args[args.len() - heads..] {
        let p = g.num(v).ok().map(Num::float).ok_or_else(|| {
            GroundError::Unsupported(format!(
                "a probability that is not a number, in an instance of {clause}"
            ))
        })?;
        if !(0.0..=1.0 + 1e-12).contains(&p) {
            return Err(GroundError::Unsupported(format!(
                "probability {p} out of range, in an instance of {clause}"
            )));
        }
        masses.push(p);
    }
    let mut qs = Vec::with_capacity(heads);
    switch_weights(&masses, &mut qs).map_err(|total| {
        GroundError::Unsupported(format!(
            "annotated disjunction probabilities sum to {total} > 1, in an instance of {clause}"
        ))
    })?;
    Ok(qs[index])
}

/// The order in which `clause`'s body is ground, every literal with the
/// variables it needs bound by those before it ([`schedule_keyed`]),
/// `switch` saying which of its atoms are switches and `keys` the keys of
/// the relation each reads; an unsafe rule's error where a literal or a
/// head variable is left unbound.
fn schedule_rule<'k>(
    clause: &Clause,
    switch: impl Fn(usize) -> bool,
    keys: impl Fn(usize) -> &'k [usize],
) -> Result<Vec<usize>, GroundError> {
    let mut bound: FxHashSet<String> = FxHashSet::default();
    let ordered =
        schedule_keyed(&clause.body, &mut bound, switch, keys, Order::Join).map_err(|stuck| {
            GroundError::Unsafe(format!(
                "{clause}: literal {} has variables not bound by a positive body atom",
                clause.body[stuck]
            ))
        })?;
    if clause.heads[0]
        .atom
        .vars()
        .iter()
        .any(|v| !bound.contains(v))
    {
        return Err(GroundError::Unsafe(format!(
            "{clause}: head variable not bound by a positive body atom"
        )));
    }
    Ok(ordered)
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
/// ([`schedule_keyed`]), as a successor relation's facts `next(T, T1)` do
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
    // ([`compile_rule`], [`from_delta`]) wherever the facts are written.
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

type GroundAtomEntry = (Atom, Option<AtomId>, bool);

fn resolve_queries_and_evidence(
    g: &mut Grounder,
    norm: &NormProgram,
) -> Result<(Vec<GroundAtomEntry>, Vec<GroundAtomEntry>), GroundError> {
    // The queries and the evidence, as the grounding numbered their atoms.
    let mut queries = Vec::new();
    for (q, positive) in &norm.queries {
        for (atom, id) in resolve_atom_pattern(g, q) {
            queries.push((atom, id, *positive));
        }
    }
    let mut evidence = Vec::new();
    for (e, v) in &norm.evidence {
        for (atom, id) in resolve_atom_pattern(g, e) {
            evidence.push((atom, id, *v));
        }
    }
    for d in &norm.drivers {
        // Every true instance of the driver binds the pattern's variables.
        for (instance, _) in resolve_atom_pattern(g, &d.atom) {
            let binding: FxHashMap<&Term, &Term> = d.atom.args.iter().zip(&instance.args).collect();
            let q = Atom::new(
                d.pattern.name.clone(),
                d.pattern
                    .args
                    .iter()
                    .map(|t| t.substituted(&binding))
                    .collect::<Args>(),
            );
            let asked = if d.evidence {
                &mut evidence
            } else {
                &mut queries
            };
            for (atom, id) in resolve_atom_pattern(g, &q) {
                asked.push((atom, id, d.positive));
            }
        }
    }
    if g.refused {
        return Err(GroundError::OutOfMemory);
    }
    // The driver atoms themselves are not part of the output program.
    let drivers: FxHashSet<&str> = norm.drivers.iter().map(|d| &*d.atom.name).collect();
    if !drivers.is_empty() {
        let name = |a: AtomId| &**g.preds[g.atoms[a as usize].0 as usize].name;
        g.ground_rules.retain(|r| !drivers.contains(name(r.head)));
    }
    Ok((queries, evidence))
}

fn assemble_program(
    mut g: Grounder,
    norm: &NormProgram,
    queries: Vec<GroundAtomEntry>,
    evidence: Vec<GroundAtomEntry>,
    keys: usize,
    constants: usize,
    swept: super::aig::SweepStats,
) -> Result<GroundProgram, GroundError> {
    // Assemble the output: the atoms in the order made, those of facts
    // under a demand as it read them ([`facts_as_read`]). Of a fact's
    // atoms, only those a rule, a query or the evidence names: no other
    // reads them, and a database's are mostly read by none (a query of
    // TPC-H reads a fiftieth of its six million line items).
    let n = g.atoms.len();
    let mut named: Vec<bool> = g
        .atoms
        .iter()
        .map(|(p, _)| g.preds[*p as usize].facts.is_none())
        .collect();
    for r in &g.ground_rules {
        named[r.head as usize] = true;
        for l in &r.body {
            named[l.atom() as usize] = true;
        }
    }
    for (_, id, _) in queries.iter().chain(&evidence) {
        if let Some(a) = id {
            named[*a as usize] = true;
        }
    }
    let order: Vec<AtomId> = match norm.control.is_empty() {
        true => (0..n as AtomId).collect(),
        false => facts_as_read(&g),
    };
    let order: Vec<AtomId> = order.into_iter().filter(|&a| named[a as usize]).collect();
    let mut gp = GroundProgram::default();
    let m = order.len();
    if gp.atoms.try_reserve_exact(m).is_err() || gp.kinds.try_reserve_exact(m).is_err() {
        return Err(GroundError::OutOfMemory);
    }
    for &id in &order {
        gp.atoms.push(g.display_atom(id));
        let (p, _) = &g.atoms[id as usize];
        // A fact's weights, those of its own or its switch predicate's.
        let weights = match (
            g.weights.get(id as usize).copied().flatten(),
            &g.preds[*p as usize].switch,
        ) {
            (Some(q), _) => Some(q),
            (None, Some(Weights::Fixed(q))) => Some(*q),
            (
                None,
                Some(Weights::Flexible {
                    index,
                    heads,
                    clause,
                }),
            ) => Some(flexible_weights(&g, id, *index, *heads, clause)?),
            (None, None) => None,
        };
        gp.kinds.push(match weights {
            Some(q) => AtomKind::Fact(q),
            None => AtomKind::Derived,
        });
    }
    gp.rules = std::mem::take(&mut g.ground_rules);
    gp.queries = queries;
    gp.evidence = evidence;
    gp.stats.levels = keys;
    gp.stats.constants = constants;
    gp.stats.swept.add(swept);
    if m < n || order.iter().enumerate().any(|(i, &a)| a as usize != i) {
        let mut new = vec![AtomId::MAX; n];
        for (i, &a) in order.iter().enumerate() {
            new[a as usize] = i as AtomId;
        }
        let new = |a: AtomId| new[a as usize];
        let sorted = order.is_sorted();
        for r in &mut gp.rules {
            r.head = new(r.head);
            for l in &mut r.body {
                *l = GLit::new(new(l.atom()), l.is_positive());
            }
            // Bodies in the order of their atoms, as the grounder writes
            // them.
            if !sorted {
                r.body.sort_unstable();
            }
        }
        for (_, id, _) in gp.queries.iter_mut().chain(&mut gp.evidence) {
            *id = id.map(new);
        }
    }
    Ok(gp)
}

/// The atoms of a program under a demand ([`super::magic`]) in the order
/// of the ground program: in the order made, but those of [`Facts`] as the
/// demand reaches them, by the round of evaluation that first read them
/// ([`ground_body`]), those one round reads in the order of their facts,
/// in the places their loading took, and those no rule reads after. A
/// predicate of facts is loaded whole, in the order of its facts, where a
/// demand made the atoms of the facts it reached in a round, in their
/// order, round after round: a search from the queries. The vtree
/// heuristics read the numbering, and a random graph of 80 edges written
/// by their sources compiled four times slower in the facts' order.
fn facts_as_read(g: &Grounder) -> Vec<AtomId> {
    let n = g.atoms.len();
    let of_facts = |a: usize| g.preds[g.atoms[a].0 as usize].facts.is_some();
    let places: Vec<AtomId> = (0..n)
        .filter(|&a| of_facts(a))
        .map(|a| a as AtomId)
        .collect();
    let mut read = g.read.clone();
    let ends = g.read_rounds.iter().skip(1).copied().chain([read.len()]);
    for (&start, end) in g.read_rounds.iter().zip(ends) {
        read[start..end].sort_unstable();
    }
    let unread = |a: &&AtomId| g.unread.get(**a as usize).is_some_and(|&u| u);
    read.extend(places.iter().filter(unread));
    let mut order: Vec<AtomId> = (0..n as AtomId).collect();
    for (&place, &a) in places.iter().zip(&read) {
        order[place as usize] = a;
    }
    order
}

/// Ground instances of a possibly non-ground query/evidence atom among the
/// possible atoms. A ground atom that is impossible resolves to `None`. A
/// ground atom of a switch predicate is one of its independent variables
/// whether or not a rule read it (`0.5::f(_). query(f(a)).` asks for 0.5).
fn resolve_atom_pattern(g: &mut Grounder, a: &Atom) -> Vec<(Atom, Option<AtomId>)> {
    // A predicate the program does not mention has no atoms.
    let Some((p, switch)) = g.pred_id(&a.name, a.args.len()) else {
        return if a.is_ground() {
            vec![(a.clone(), None)]
        } else {
            Vec::new()
        };
    };
    if a.is_ground() {
        let args: Vec<Val> = a.args.iter().map(|t| g.val(t)).collect();
        let id = match switch {
            true => Some(g.atom_id(p, &args).0),
            false => g.lookup_atom(p, &args),
        };
        return vec![(a.clone(), id)];
    }
    let rel = &g.rels[p as usize];
    let found: Vec<AtomId> = (0..rel.len())
        .filter(|&t| {
            let mut binding: FxHashMap<&str, Val> = FxHashMap::default();
            a.args
                .iter()
                .zip(rel.tuple(t))
                .all(|(pat, &v)| matches(g, pat, v, &mut binding))
        })
        .map(|t| rel.ids[t])
        .collect();
    let mut out: Vec<(Atom, Option<AtomId>)> = found
        .into_iter()
        .map(|id| (g.display_atom(id), Some(id)))
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Whether the value `v` is an instance of the pattern `pat` under
/// `binding`, which it extends.
fn matches<'t>(g: &Grounder, pat: &'t Term, v: Val, binding: &mut FxHashMap<&'t str, Val>) -> bool {
    match pat {
        Term::Var(x) => *binding.entry(x).or_insert(v) == v,
        Term::Const(s) => g.syms.ids.get(s).is_some_and(|&i| v == Val::Sym(i)),
        Term::Int(i) => v == Val::Int(*i),
        Term::Float(x) => v == Val::Float(x.0.to_bits()),
        Term::Compound(c) => {
            let Val::Fn(id) = v else {
                return false;
            };
            let key = g.terms.keys.list(id as usize);
            key.len() == 1 + c.args.len()
                && g.syms
                    .ids
                    .get(&c.name)
                    .is_some_and(|&n| key[0] == Val::Sym(n))
                && c.args
                    .iter()
                    .zip(&key[1..])
                    .all(|(p, &a)| matches(g, p, a, binding))
        }
    }
}

/// Makes the atoms of the facts `f`, the relation of `p`: an atom per
/// tuple, in the order of the facts, a fact of its weights, or one true in
/// every world by a rule with an empty body where the tuple has none, as
/// its fact's rule would make it. A tuple given twice is true where either
/// of its facts is, as ProbLog reads two facts of one atom: the weights of
/// its falsity multiply. Under a demand (`demanded`), each atom is unread
/// until a rule reads it ([`facts_as_read`]). An atom no rule, query or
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

/// The levels of a recursive stratum, an XY-stratification (Zaniolo, Arni
/// and Ong, DOOD 1993): the last argument of each of its predicates is a
/// level that no rule lowers. Each literal of the stratum is read at its
/// head's level (the same variable, or constant levels h >= b) or below it
/// (`H is B + c`, c >= 1), and some literal below it. Within a level the
/// components of the graph of the literals read at their head's level rank
/// the predicates, the lower ranks read by the higher. Grounded in the
/// order of their keys (level, rank), a key's atoms are complete when it
/// is done: no later key derives one.
struct Levels {
    rank: FxHashMap<PredId, u32>,
    /// Each rank's predicates, and whether they read each other at their
    /// own level.
    groups: Vec<Vec<PredId>>,
    cyclic: Vec<bool>,
    /// How far below its head's level each literal of the stratum is read,
    /// by rule and literal.
    offset: FxHashMap<(usize, usize), i64>,
}

fn levels(g: &Grounder, stratum: &[PredId]) -> Option<Levels> {
    let local: FxHashMap<PredId, usize> =
        stratum.iter().enumerate().map(|(s, &p)| (p, s)).collect();
    if stratum
        .iter()
        .any(|&p| g.preds[p as usize].arity == 0 || g.preds[p as usize].control)
    {
        return None;
    }
    let mut deps: Vec<Vec<usize>> = vec![Vec::new(); stratum.len()];
    let mut self_loop = vec![false; stratum.len()];
    let mut offset = FxHashMap::default();
    for &p in stratum {
        let h = local[&p];
        for &r in &g.preds[p as usize].rules {
            let rule = &g.rules[r];
            for (i, l) in rule.body.iter().enumerate() {
                let (ILit::Pos(q, args) | ILit::Neg(q, args)) = l else {
                    continue;
                };
                let Some(&b) = local.get(q) else { continue };
                let off = match (rule.head.1.last(), args.last()) {
                    (Some(Arg::Var(vh)), Some(Arg::Var(vb))) if vh == vb => 0,
                    (Some(Arg::Var(vh)), Some(Arg::Var(vb))) => {
                        step_of(g, &local, &rule.body, *vh, *vb)?
                    }
                    (Some(Arg::Val(Val::Int(h))), Some(Arg::Val(Val::Int(b)))) if h >= b => h - b,
                    _ => return None,
                };
                offset.insert((r, i), off);
                if off == 0 {
                    deps[h].push(b);
                    self_loop[h] |= h == b;
                }
            }
        }
    }
    if !offset.values().any(|&o| o > 0) {
        return None;
    }
    let (mut rank, mut groups, mut cyclic) = (FxHashMap::default(), Vec::new(), Vec::new());
    super::deps::tarjan(
        stratum.len(),
        0..stratum.len(),
        |v, (k, _)| {
            let w = *deps[v].get(*k)?;
            *k += 1;
            Some(w)
        },
        |comp| {
            for &s in comp {
                rank.insert(stratum[s], groups.len() as u32);
            }
            cyclic.push(comp.len() > 1 || self_loop[comp[0]]);
            groups.push(comp.iter().map(|&s| stratum[s]).collect::<Vec<_>>());
        },
    );
    Some(Levels {
        rank,
        groups,
        cyclic,
        offset,
    })
}

/// c >= 1 where `body` sets `vh` c or more above `vb`: `vh is vb + c` or
/// `vh is c + vb`, or a literal of a predicate outside the stratum (in
/// `local`) whose clauses all rise by c or more from `vb`'s argument to
/// `vh`'s, a successor relation given by its facts, as `next(T, T1)` in
/// the event calculus's `holds(F, T1) :- next(T, T1), holds(F, T), ...`.
fn step_of(
    g: &Grounder,
    local: &FxHashMap<PredId, usize>,
    body: &[ILit],
    vh: u32,
    vb: u32,
) -> Option<i64> {
    let rises = |q: PredId, args: &[Arg]| {
        let at = |v| {
            args.iter()
                .position(|a| matches!(a, Arg::Var(x) if *x == v))
        };
        let (b, h) = (at(vb)?, at(vh)?);
        // The least step over the predicate's facts or its rules' heads.
        let least = |steps: &mut dyn Iterator<Item = (Option<i64>, Option<i64>)>| {
            steps
                .map(|step| match step {
                    (Some(b), Some(h)) if h - b >= 1 => Some(h - b),
                    _ => None,
                })
                .try_fold(i64::MAX, |m, c| Some(m.min(c?)))
                .filter(|&c| c < i64::MAX)
        };
        let int = |a: &Arg| match a {
            Arg::Val(Val::Int(i)) => Some(*i),
            _ => None,
        };
        let term = |t: &Term| match t {
            Term::Int(i) => Some(*i),
            _ => None,
        };
        let pred = &g.preds[q as usize];
        match pred.facts {
            Some(f) => least(&mut f.tuples().map(|(args, _)| (term(&args[b]), term(&args[h])))),
            None => least(&mut pred.rules.iter().map(|&r| {
                let head = &g.rules[r].head.1;
                (int(&head[b]), int(&head[h]))
            })),
        }
    };
    body.iter().find_map(|l| match l {
        ILit::Pos(q, args) if !local.contains_key(q) => rises(*q, args),
        ILit::Is(Arg::Var(v), IExpr::Op(ArithFn::Add, ab)) if *v == vh => match (&ab[0], &ab[1]) {
            (IExpr::Arg(Arg::Var(x)), IExpr::Arg(Arg::Val(Val::Int(c))))
            | (IExpr::Arg(Arg::Val(Val::Int(c))), IExpr::Arg(Arg::Var(x)))
                if *x == vb && *c >= 1 =>
            {
                Some(*c)
            }
            _ => None,
        },
        _ => None,
    })
}

/// The literals that read each predicate positively, at a constant level
/// or at any, as places (rule, literal).
type Reads = FxHashMap<(PredId, Option<i64>), Vec<(usize, usize)>>;

/// The literals of `reads` that read `p` at `level`: those at any level
/// and those at that constant level.
fn read_at(reads: &Reads, p: PredId, level: i64) -> impl Iterator<Item = (usize, usize)> + '_ {
    [None, Some(level)]
        .into_iter()
        .flat_map(move |at| reads.get(&(p, at)).into_iter().flatten().copied())
}

/// Grounds a stratum with levels key by key, in their order. A rule
/// instance whose head is at a later key waits for it in
/// [`ByLevel::deferred`], and a cyclic group reads its own key's atoms in
/// [`rounds`], so that a key's atoms are complete before a rule reads them
/// at a later key. As each acyclic key completes, `pruner` builds its
/// atoms' gates over those of the keys before, in one and-inverter graph,
/// and its sweep proves some of them constant: the readers grounded after
/// pass over an atom proved false and drop one proved true from their
/// bodies, which on a loop over a time index leaves the steps' dead
/// branches ungrounded. A cyclic key's atoms are inputs of the graph.
/// Returns the number of keys.
fn evaluate_by_levels(
    g: &mut Grounder,
    stratum: &[PredId],
    lv: Levels,
    pruner: &mut super::aig::Pruner,
) -> usize {
    let rule_ids = rules_of(g, stratum);
    // The rules, as places in `rule_ids`, and the literals that read each
    // predicate positively: within, at their heads' keys, and later, at
    // later keys.
    let (mut within, mut later) = (Reads::default(), Reads::default());
    for (k, &r) in rule_ids.iter().enumerate() {
        let hr = lv.rank[&g.rules[r].head.0];
        for (i, l) in g.rules[r].body.iter().enumerate() {
            if let ILit::Pos(q, args) = l
                && let Some(&qr) = lv.rank.get(q)
            {
                let at = match args.last() {
                    Some(Arg::Val(Val::Int(c))) => Some(*c),
                    _ => None,
                };
                let reads = if lv.offset[&(r, i)] == 0 && qr == hr {
                    &mut within
                } else {
                    &mut later
                };
                reads.entry((*q, at)).or_default().push((k, i));
            }
        }
    }
    g.by_level = Some(ByLevel {
        rank: lv.rank,
        done: None,
        current: (i64::MIN, u32::MAX),
        deferred: BTreeMap::new(),
    });
    // Round 0 defers every head to its key.
    for &r in &rule_ids {
        eval_rule(g, r, None);
    }
    let mut keys = 0;
    while !g.over() {
        let b = g.by_level.as_mut().expect("grounding by levels");
        let Some((key, instances)) = b.deferred.pop_first() else {
            break;
        };
        b.current = key;
        keys += 1;
        let (group, cyclic) = (&lv.groups[key.1 as usize], lv.cyclic[key.1 as usize]);
        let start = lens(g, group);
        let r0 = g.ground_rules.len();
        for (p, args, body) in instances {
            emit(g, key, p, args, body);
        }
        if cyclic {
            let mut from = start.clone();
            rounds(g, &rule_ids, group, &mut from, |_, s, _, due| {
                due.extend(read_at(&within, group[s], key.0))
            });
        }
        g.by_level.as_mut().expect("grounding by levels").done = Some(key);
        prune_key(g, pruner, key.0, group, &start, r0, cyclic);
        for (s, &p) in group.iter().enumerate() {
            let e = g.rels[p as usize].len();
            if e > start[s] {
                for (k, i) in read_at(&later, p, key.0).collect::<Vec<_>>() {
                    eval_rule(g, rule_ids[k], Some((i, (start[s], e))));
                }
            }
        }
    }
    g.by_level = None;
    keys
}

fn prune_key(
    g: &mut Grounder,
    pruner: &mut super::aig::Pruner,
    level: i64,
    group: &[PredId],
    start: &[usize],
    r0: usize,
    cyclic: bool,
) {
    let atoms: Vec<AtomId> = group
        .iter()
        .zip(start)
        .flat_map(|(&p, &s)| g.rels[p as usize].ids[s..].to_vec())
        .collect();
    pruner.level(level);
    if cyclic {
        for a in atoms {
            pruner.input(a);
        }
        return;
    }
    let mut bodies: FxHashMap<AtomId, Vec<&[GLit]>> = FxHashMap::default();
    for r in &g.ground_rules[r0..] {
        bodies.entry(r.head).or_default().push(&r.body);
    }
    // An atom true in every world, a deterministic fact or derived from
    // them alone, is true; an atom of the stratum read but never derived
    // is false: its key is done. A loop's count read as a fact,
    // `step(T1) :- step(T), steps(N), T1 is T + 1, T1 < N`, left its steps
    // inputs of the graph, which kept the sweep from proving the steps'
    // dead branches at the loop's end (pmc1 at 150 steps grounded 46 903
    // atoms where its count written as a number grounds 32 845).
    let known = |x: AtomId| {
        if g.certain(x) {
            Some(true)
        } else if g.key_of(x).is_some() && !g.derived(x) {
            Some(false)
        } else {
            None
        }
    };
    let values: Vec<(AtomId, bool)> = atoms
        .iter()
        .filter_map(|&a| {
            let b = bodies.get(&a).map_or(&[][..], |b| &b[..]);
            pruner.gate(a, b, &known).map(|v| (a, v))
        })
        .collect();
    for (a, v) in values {
        if g.fixed.len() <= a as usize {
            g.fixed.resize(a as usize + 1, None);
        }
        g.fixed[a as usize] = Some(v);
    }
}

/// The rule instance `p(args) :- body` deferred to `key`, now grounded: a
/// negated atom of a key before, read before its key was done, is
/// resolved.
fn emit(g: &mut Grounder, key: Key, p: PredId, args: Vec<Val>, body: Vec<GLit>) {
    let mut lits = Vec::with_capacity(body.len());
    for l in body {
        if let GLit::Neg(x) = l
            && g.key_of(x).is_some_and(|k| k < key)
        {
            match (g.derived(x), g.fixed(x)) {
                (false, _) | (true, Some(false)) => continue,
                (true, Some(true)) => return,
                (true, None) => {}
            }
        }
        lits.push(l);
    }
    let (head, _) = g.atom_id(p, &args);
    lits.sort_unstable();
    lits.dedup();
    g.keep_rule(GroundRule::new(head, lits));
}

/// Evaluate rule `r`. With `delta = Some((i, range))`, body literal `i` ranges
/// only over tuples in `range` of its relation, and the walk joins the rest
/// of the body to them where that pays ([`from_delta`], [`from_pays`]).
fn eval_rule(g: &mut Grounder, r: usize, delta: Option<(usize, (usize, usize))>) {
    // A rule without variables, every rule of a ground program, is walked
    // in its own order: each of its atoms is a lookup, so the walk from the
    // round's atom reaches no fewer, and the one case [`from_pays`] takes it
    // (the atom first of the rule's atoms, the next one's relation empty)
    // orders the body as the rule's own order does. Building that order for
    // each of a million rules and rounds cost more than their walks.
    if let Some((i, range)) = delta
        && i > 0
        && g.rules[r].num_vars > 0
    {
        let variant = match g.from_delta.remove(&(r, i)) {
            Some(variant) => variant,
            None => from_delta(g, r, i),
        };
        let pays = from_pays(g, &variant, range);
        if pays {
            walk_rule(g, &variant.rule, Some((variant.at, range)));
        }
        g.from_delta.insert((r, i), variant);
        if pays {
            return;
        }
    }
    // Grounding a rule adds atoms and ground rules but never rules, so the
    // rule is lent out for the walk and put back.
    let rule = std::mem::take(&mut g.rules[r]);
    walk_rule(g, &rule, delta);
    g.rules[r] = rule;
}

/// Grounds `rule`, its body walked in order, literal `i` of `delta` over
/// the tuples in its range.
fn walk_rule(g: &mut Grounder, rule: &IRule, delta: Option<(usize, (usize, usize))>) {
    if rule.counted.is_some() {
        g.stamp += 1;
        g.parts.clear();
        g.parts.resize(rule.body.len(), Part::None);
    }
    let mut w = std::mem::take(&mut g.walk);
    w.subst.clear();
    w.subst.resize(rule.num_vars as usize, None);
    w.body_atoms.clear();
    w.trail.clear();
    w.choices.clear();
    w.deferred.clear();
    ground_body(g, rule, delta, &mut w);
    g.walk = w;
}

/// A rule as a semi-naive round walks it from one of its atoms
/// ([`from_delta`]).
struct FromDelta {
    rule: IRule,
    /// The place of the atom in the body.
    at: usize,
    /// The positive atoms the rule's own order joins before the atom, and
    /// their arguments bound there.
    before: Vec<(PredId, Vec<usize>)>,
    /// The positive atom joined after it, its arguments bound there, and
    /// the expression of its key ([`IsKey`]) where the value the key's test
    /// compares with is bound there too.
    next: Option<(PredId, Vec<usize>, Option<IExpr>)>,
}

/// Rule `r` with its body ordered from literal `i`, a positive atom: that
/// atom first, the others joined to it ([`Order::From`]). A semi-naive
/// round walks it with the round's new tuples in that atom, so that the
/// walk starts from them. In the rule's own order the round would walk
/// every binding of the atoms before it to find the few that meet a new
/// tuple: pcfg's `state(W, [s|S])` comes after its demand
/// `'$m_state_bb'(W, [o, m|S])`, and each of pcfg24's 43 rounds walked its
/// 368 518 demands. The atoms and rules are those of the rule's own order;
/// the order in which the walk makes them is another.
fn from_delta(g: &Grounder, r: usize, i: usize) -> FromDelta {
    let clause = &g.clauses[r];
    let switch = |j: usize| match &clause.body[j] {
        Literal::Pos(a) | Literal::Neg(a) => g
            .pred_id(&a.name, a.args.len())
            .is_some_and(|(_, switch)| switch),
        _ => false,
    };
    let schedule = |order| {
        let keys = |j: usize| g.keys_of(&clause.body[j]);
        schedule_keyed(&clause.body, &mut FxHashSet::default(), switch, keys, order)
            .expect("a compiled rule's body is scheduled from any of its atoms")
    };
    // The rule's body is compiled in this order ([`compile_rule`]).
    let own = schedule(Order::Join);
    let ordered = schedule(Order::From(own[i]));
    let rule = &g.rules[r];
    let mut place = vec![0; own.len()];
    for (k, &c) in own.iter().enumerate() {
        place[c] = k;
    }
    let body: Vec<ILit> = ordered
        .iter()
        .map(|&c| rule.body[place[c]].clone())
        .collect();
    let counted = rule
        .counted
        .as_ref()
        .map(|c| Counted::new(c.group, &ordered));
    let at = ordered
        .iter()
        .position(|&c| c == own[i])
        .expect("the atom is in the body");
    // The positive atom at place `k` of `lits`, in the order `order` of
    // the clause's literals, and its arguments bound by the literals before.
    let atom_at = |lits: &[ILit], order: &[usize], k: usize| {
        let ILit::Pos(p, _) = &lits[k] else {
            return None;
        };
        let Literal::Pos(a) = &clause.body[order[k]] else {
            unreachable!("a positive atom of the rule is one of the clause")
        };
        let bound: FxHashSet<String> = order[..k]
            .iter()
            .flat_map(|&c| literal_vars(&clause.body[c]))
            .collect();
        let at_bound = (0..a.args.len())
            .filter(|&pos| match &a.args[pos] {
                Term::Var(v) => bound.contains(v),
                _ => true,
            })
            .collect();
        Some((*p, at_bound))
    };
    let before = (0..i)
        .filter_map(|k| atom_at(&rule.body, &own, k))
        .collect();
    let keys = keys(&body);
    let next = (at + 1..body.len()).find_map(|k| {
        let (p, bound) = atom_at(&body, &ordered, k)?;
        let key = keys[k]
            .as_ref()
            .filter(|key| bound_at(&body, k, &key.result))
            .map(|key| key.expr.clone());
        Some((p, bound, key))
    });
    FromDelta {
        rule: IRule {
            head: rule.head.clone(),
            keys,
            body,
            source: ordered,
            num_vars: rule.num_vars,
            counted,
        },
        at,
        before,
        next,
    }
}

/// Whether a round with the new tuples `range` in the atom `v` starts
/// from walks `v` rather than rule `r` in its own order: where the new
/// tuples, times the tuples the atom joined next is expected to match for
/// each, are fewer than the bindings the own order is expected to walk to
/// reach the atom, the product of the tuples each atom before it is
/// expected to match. A relation is expected to hold as many tuples for a
/// value of an argument as it holds for each of the values there, the
/// fewest over the arguments bound, or as many as it holds for each value
/// of the atom's key where the key's test is bound ([`IsKey`]): a loop
/// written from its end, `s(T) :- T > 0, J is T - 1, s(J), route(J)`,
/// reaches its demand `s(T)` from each new `s(J)` through `J is T - 1`
/// alone, and in its own order walked every demand each round. The walk
/// from the new tuples pays
/// where it reaches the next atom by a value that few of its tuples share,
/// pcfg's demand by its whole state, and where the own order reaches the
/// atom only after a join, as PSouffle's side-channel analyses do after
/// the demand `'$m_rand_f'`, which binds nothing, through each of
/// `xor_assign_left(TO, FROM1)`'s tuples. The own order pays where the
/// walk from the new tuples can reach the next atom by none of its values,
/// or by one that all share: the label of DeepProbLog's handwritten
/// formulas, the same in each demand of `parse(Symbols, Label)`, as each
/// demand of `parse([N1, *, N2|T], R)` meets the new tuple
/// `parse([N3|T], R)` only through `N3 is N1 * N2`.
fn from_pays(g: &mut Grounder, v: &FromDelta, (s, e): (usize, usize)) -> bool {
    let expected = |g: &mut Grounder, p: PredId, bound: &[usize]| {
        let rel = &mut g.rels[p as usize];
        let n = rel.len();
        if bound.is_empty() || n == 0 {
            return n;
        }
        // Every argument bound: a lookup, which matches one tuple at most
        // and needs no index. An index built only to tell it would hold a
        // key per tuple: pcfg's demand of a state, bound whole, from each
        // of its tens of millions of demands.
        if bound.len() == rel.arity {
            return 1;
        }
        for &pos in bound {
            rel.ensure_index(pos);
        }
        bound
            .iter()
            .map(|&pos| n.div_ceil(rel.index[pos].len().max(1)))
            .min()
            .unwrap_or(n)
    };
    let from = match &v.next {
        Some((q, bound, key)) => {
            let mut each = expected(g, *q, bound);
            // A key's list holds as many tuples as each of its values.
            if let Some(expr) = key {
                let k = keyed(g, *q, expr);
                let rel = &g.rels[*q as usize];
                let values = rel.keyed[k].1.as_ref().map_or(1, |l| l.len());
                each = each.min(rel.len().div_ceil(values.max(1)));
            }
            (e - s).saturating_mul(each)
        }
        None => e - s,
    };
    let mut own = 1usize;
    for (p, bound) in &v.before {
        own = own.saturating_mul(expected(g, *p, bound));
    }
    from < own
}

fn resolve(args: &[Arg], subst: &[Option<Val>]) -> Vec<Val> {
    args.iter()
        .map(|a| match a {
            Arg::Var(v) => subst[*v as usize].expect("variable bound by schedule"),
            Arg::Val(v) => *v,
        })
        .collect()
}

/// `f` of the values of `args`, resolved on the stack where they fit, for a
/// lookup that keeps no key.
fn with_resolved<R>(args: &[Arg], subst: &[Option<Val>], f: impl FnOnce(&[Val]) -> R) -> R {
    const ON_STACK: usize = 8;
    if args.len() > ON_STACK {
        return f(&resolve(args, subst));
    }
    let mut vals = [Val::Int(0); ON_STACK];
    for (slot, a) in vals.iter_mut().zip(args) {
        *slot = match a {
            Arg::Var(v) => subst[*v as usize].expect("variable bound by schedule"),
            Arg::Val(v) => *v,
        };
    }
    f(&vals[..args.len()])
}

/// Records what body literal `i` of a counted rule contributes to the
/// derivation being walked ([`Part`]).
fn part(g: &mut Grounder, rule: &IRule, i: usize, p: Part) {
    if rule.counted.is_some() {
        g.parts[i] = p;
    }
}

/// Records body literal `i`'s ground literal (if any) in both [`part`] and
/// `body_atoms`.
fn push_body_lit(
    g: &mut Grounder,
    rule: &IRule,
    i: usize,
    lit: Option<GLit>,
    body_atoms: &mut Vec<GLit>,
) {
    let p = match lit {
        None => Part::None,
        Some(GLit::Pos(a)) => Part::Atom(a),
        Some(GLit::Neg(a)) => Part::Neg(a),
    };
    part(g, rule, i, p);
    body_atoms.extend(lit);
}

/// Records the derivation of `head :- body` by a counted rule: another
/// clause's derivation of a ground rule, or another substitution's in the
/// same walk, is another proof; the same clause's in a later walk is the
/// same proof walked again.
fn derive(g: &mut Grounder, head: AtomId, body: &[GLit], c: &Counted) {
    let stamp = g.stamp;
    let derivations = g.derivations.entry(head).or_default();
    if derivations
        .iter()
        .any(|d| d.body == body && d.group == c.group && d.stamp != stamp)
    {
        return;
    }
    let parts: Vec<Part> = c
        .order
        .iter()
        .map(|&k| g.parts[k])
        .filter(|&p| p != Part::None)
        .collect();
    derivations.push(Derivation {
        body: body.to_vec(),
        group: c.group,
        stamp,
        parts,
    });
}

/// A rule's walk ([`ground_body`]): the substitution, the body literals
/// kept so far, the variables bound in the order they were (the trail), and
/// a choice for each body literal entered.
#[derive(Default)]
struct Walk {
    subst: Vec<Option<Val>>,
    body_atoms: Vec<GLit>,
    trail: Vec<u32>,
    choices: Vec<Choice>,
    /// The arithmetic errors taken back ([`defer`]), innermost last.
    deferred: Vec<Deferred>,
}

/// An arithmetic error that a literal raised before the walk read every
/// literal written before it, which ProbLog reads first: the walk goes on
/// over those literals alone, and raises the error where they all hold.
struct Deferred {
    /// The number of choices made when it was raised: backtracking to an
    /// earlier one drops it.
    choices: usize,
    /// The place in the clause of the literal that raised it.
    at: usize,
    error: GroundError,
}

/// Body literal `i` as a walk entered it: its alternatives not yet taken,
/// and the lengths of the trail and of the body literals before it, to
/// which the walk returns before it takes the next.
struct Choice {
    i: usize,
    alts: Alts,
    trail: usize,
    atoms: usize,
}

/// The alternatives of a body literal that a walk has not taken yet.
enum Alts {
    /// The literal, not tried yet, which has one alternative or none.
    Once,
    /// None left.
    Spent,
    /// A positive literal's tuples from candidate `next` on, `bound` its
    /// arguments bound as the walk entered it.
    Tuples {
        candidates: Vec<usize>,
        next: usize,
        bound: Vec<(usize, Val)>,
    },
    /// The values from `next` to `hi` of `between(lo, hi, X)`.
    Range { lo: i64, next: Option<i64>, hi: i64 },
    /// A built-in's solutions from `next` on.
    Solutions { sols: Vec<Vec<Val>>, next: usize },
    /// A findall's lists from `next` on, each with the literal of the
    /// worlds where it is the list ([`collect`]).
    Lists {
        lists: Vec<lists::Listed>,
        next: usize,
    },
}

/// Unbinds the variables the trail holds past `mark`.
fn unbind(subst: &mut [Option<Val>], trail: &mut Vec<u32>, mark: usize) {
    for x in trail.drain(mark..) {
        subst[x as usize] = None;
    }
}

/// Binds `x`, which is free, to `v`, on the trail.
fn bind(subst: &mut [Option<Val>], trail: &mut Vec<u32>, x: u32, v: Val) {
    subst[x as usize] = Some(v);
    trail.push(x);
}

/// Walks `rule`'s body depth first, each literal's alternatives in turn,
/// and keeps a ground rule for each way through it ([`keep_walked`]). The walk
/// keeps its choices in `w`, not on the call stack: a body of thousands of
/// literals (a comparison of two numbers of 30000 bits, bit by bit) took a
/// stack frame for each and overflowed the stack.
fn ground_body(
    g: &mut Grounder,
    rule: &IRule,
    delta: Option<(usize, (usize, usize))>,
    w: &mut Walk,
) {
    let mut i = 0;
    loop {
        if g.over() {
            return;
        }
        let checking = w.deferred.last().map(|d| d.at);
        if i == rule.body.len() {
            match checking {
                // The literals before the one that raised it all hold.
                Some(_) => {
                    let d = w.deferred.pop().expect("an error deferred");
                    g.fail(d.error);
                    return;
                }
                None => keep_walked(g, rule, &w.subst, &w.body_atoms),
            }
        } else if checking.is_some_and(|at| unchecked(g, rule, i, at, &w.subst)) {
            i += 1;
            continue;
        } else {
            let clean = g.error.is_none();
            let alts = enter(g, rule, i, delta, &w.subst, checking.is_some());
            if clean && defer(g, rule, i, w.choices.len(), &mut w.deferred) {
                i += 1;
                continue;
            }
            w.choices.push(Choice {
                i,
                alts,
                trail: w.trail.len(),
                atoms: w.body_atoms.len(),
            });
        }
        // The innermost choice's next alternative, the choices with none
        // left dropped.
        loop {
            let n = w.choices.len();
            let Some(c) = w.choices.last_mut() else {
                return;
            };
            unbind(&mut w.subst, &mut w.trail, c.trail);
            w.body_atoms.truncate(c.atoms);
            while w.deferred.last().is_some_and(|d| d.choices >= n) {
                w.deferred.pop();
            }
            let clean = g.error.is_none();
            let took = take(
                g,
                rule,
                c.i,
                &mut c.alts,
                &mut w.subst,
                &mut w.trail,
                &mut w.body_atoms,
            );
            // A literal whose error is deferred passes, as one that held.
            let at = c.i;
            if (clean && defer(g, rule, at, n, &mut w.deferred)) || took {
                i = at + 1;
                break;
            }
            w.choices.pop();
        }
    }
}

/// Takes back the arithmetic error that literal `i` of `rule` raised,
/// with `choices` choices made, where a literal written before it is
/// walked after it: ProbLog, which reads the body in the clause's order,
/// raises it only for a binding that every literal before it accepts, and
/// the walk checks those first ([`Deferred`]). In the rule of a demand,
/// which keeps of the literals before it only those that bear on what it
/// demands, the error is not raised: the rule the demand was made from
/// raises it, where its literals before it hold.
fn defer(
    g: &mut Grounder,
    rule: &IRule,
    i: usize,
    choices: usize,
    deferred: &mut Vec<Deferred>,
) -> bool {
    if !matches!(g.error, Some(GroundError::Arithmetic(_))) {
        return false;
    }
    let demand = g.preds[rule.head.0 as usize].control;
    let at = rule.source[i];
    // A switch rejects no binding, whatever its place.
    let read = |k: usize| {
        rule.source[k] > at || matches!(rule.body[k], ILit::Switch(..) | ILit::NegSwitch(..))
    };
    if !demand && (i + 1..rule.body.len()).all(read) {
        return false;
    }
    let error = g.error.take().expect("an arithmetic error");
    if demand {
        // The literal fails.
        return false;
    }
    deferred.push(Deferred { choices, at, error });
    true
}

/// Whether the walk that checks the literals written before the one at
/// place `at` of the clause ([`Deferred`]) passes over literal `i`: a
/// literal written after it, a switch, which rejects no binding, and a
/// negation of an atom of the recursive component being ground whose
/// possibility is not known yet, which ProbLog reads as possible.
fn unchecked(g: &Grounder, rule: &IRule, i: usize, at: usize, subst: &[Option<Val>]) -> bool {
    rule.source[i] >= at
        || match &rule.body[i] {
            ILit::Switch(..) | ILit::NegSwitch(..) => true,
            ILit::Neg(p, args) => g.current_stratum.contains(p) && !g.complete(*p, args, subst),
            _ => false,
        }
}

/// Keeps the ground rule of `rule` that a walk found, its body literals
/// `body_atoms` under `subst`.
fn keep_walked(g: &mut Grounder, rule: &IRule, subst: &[Option<Val>], body_atoms: &[GLit]) {
    let head_args = resolve(&rule.head.1, subst);
    if let Some(b) = &mut g.by_level
        && let Some(&r) = b.rank.get(&rule.head.0)
    {
        let key = (level_of(head_args.last()), r);
        if key != b.current {
            debug_assert!(b.done.is_none_or(|d| key > d), "a head at a key done");
            b.deferred
                .entry(key)
                .or_default()
                .push((rule.head.0, head_args, body_atoms.to_vec()));
            return;
        }
    }
    // The atoms of facts read for the first time, under a demand.
    if !g.unread.is_empty() {
        for l in body_atoms {
            let a = l.atom() as usize;
            if g.unread.get(a).is_some_and(|&u| u) {
                g.unread[a] = false;
                g.read.push(a as AtomId);
            }
        }
    }
    let (head, new) = g.atom_id(rule.head.0, &head_args);
    if g.preds[rule.head.0 as usize].control {
        g.demands += new as usize;
        return; // control atoms exist only to drive grounding
    }
    // A rule whose body atoms are all true in every world makes its
    // head so, and the head's other derivations say nothing: a closure
    // of deterministic facts, PSouffle's `equal_assign`, derives each
    // of its atoms once per atom between, and kept a rule for each.
    let counted = rule.counted.is_some();
    if !counted && g.certain(head) {
        return;
    }
    let mut body = body_atoms.to_vec();
    body.sort_unstable();
    body.dedup();
    if let Some(c) = &rule.counted {
        derive(g, head, &body, c);
    }
    if !counted
        && body
            .iter()
            .all(|l| matches!(*l, GLit::Pos(a) if g.certain(a)))
    {
        if g.certain.len() <= head as usize {
            g.certain.resize(head as usize + 1, false);
        }
        g.certain[head as usize] = true;
    }
    g.keep_rule(GroundRule::new(head, body));
}

/// The alternatives of body literal `i`, entered under `subst`: the tuples
/// of a positive literal with a free argument (or walked over `delta`'s
/// range), the values of `between/3` and the solutions of another built-in;
/// any other literal has one alternative or none ([`Alts::Once`]).
fn enter(
    g: &mut Grounder,
    rule: &IRule,
    i: usize,
    delta: Option<(usize, (usize, usize))>,
    subst: &[Option<Val>],
    checking: bool,
) -> Alts {
    g.walked += 1;
    match &rule.body[i] {
        ILit::Pos(p, args) => {
            let range = match delta {
                Some((j, range)) if j == i => Some(range),
                _ => None,
            };
            // Every argument bound, as in every literal of a ground program:
            // the tuple is the atom, looked up at once, and walked over a
            // range it is there where its place is. Its candidates from the
            // posting lists were the same one tuple, after an index of every
            // position of the relation.
            if args.iter().all(|a| {
                matches!(a, Arg::Val(_)) || matches!(a, Arg::Var(v) if subst[*v as usize].is_some())
            }) {
                let Some((s, e)) = range else {
                    return Alts::Once;
                };
                let rel = &g.rels[*p as usize];
                return match with_resolved(args, subst, |vals| rel.place(vals)) {
                    Some(t) if s <= t && t < e => Alts::Once,
                    _ => Alts::Spent,
                };
            }
            // Candidate tuple indices, from the bound arguments' posting
            // lists, in the delta range where there is one. Scanning the
            // whole delta range instead would visit fifty times the
            // candidates on cora500, each of whose facts of `haswordtitle`
            // is a rule guarded by its magic atom, grounded against the many
            // new magic tuples of a round.
            let bound: Vec<(usize, Val)> = args
                .iter()
                .enumerate()
                .filter_map(|(pos, a)| match a {
                    Arg::Val(v) => Some((pos, *v)),
                    Arg::Var(v) => subst[*v as usize].map(|val| (pos, val)),
                })
                .collect();
            // And by the value of the expression a later test computes
            // over the tuple, where the value it is tested against is bound
            // ([`IsKey`]), but where the walk checks the literals before
            // an error ([`Deferred`]), which may not reach the test.
            let key = rule.keys[i]
                .as_ref()
                .filter(|_| !checking)
                .and_then(|key| Some((&key.expr, arg_val(&key.result, subst)?)))
                .map(|(expr, x)| (keyed(g, *p, expr), x));
            let rel = &mut g.rels[*p as usize];
            let range = range.unwrap_or((0, rel.len()));
            let candidates = rel.candidates(&bound, key, range);
            Alts::Tuples {
                candidates,
                next: 0,
                bound,
            }
        }
        ILit::Builtin(b, args, false) => {
            let vals: Vec<Option<Val>> = args.iter().map(|a| arg_val(a, subst)).collect();
            // The range of `between/3`, walked without listing it.
            if *b == Builtin::Between && vals[2].is_none() {
                return match (vals[0], vals[1]) {
                    (Some(Val::Int(lo)), Some(Val::Int(hi))) => Alts::Range {
                        lo,
                        next: (lo <= hi).then_some(lo),
                        hi,
                    },
                    _ => Alts::Spent,
                };
            }
            Alts::Solutions {
                sols: solutions(g, *b, &vals),
                next: 0,
            }
        }
        ILit::Collect(c) => {
            if let Some(v) = arg_val(&c.result, subst)
                && g.items(v).is_none()
            {
                let result = g.term_of(v);
                g.fail(lists::not_a_list(&c.text, &result));
                return Alts::Spent;
            }
            let shared = resolve(&c.shared, subst);
            match collect(g, c, &shared) {
                Some(lists) => Alts::Lists { lists, next: 0 },
                None => Alts::Spent,
            }
        }
        _ => Alts::Once,
    }
}

/// Takes literal `i`'s next alternative left in `alts`: binds its
/// variables, on the trail, and adds its body literal. False where none is
/// left.
fn take(
    g: &mut Grounder,
    rule: &IRule,
    i: usize,
    alts: &mut Alts,
    subst: &mut [Option<Val>],
    trail: &mut Vec<u32>,
    body_atoms: &mut Vec<GLit>,
) -> bool {
    match alts {
        Alts::Spent => false,
        Alts::Once => {
            *alts = Alts::Spent;
            take_once(g, rule, i, subst, trail, body_atoms)
        }
        Alts::Tuples {
            candidates,
            next,
            bound,
        } => {
            let ILit::Pos(p, args) = &rule.body[i] else {
                unreachable!("tuples of a positive literal")
            };
            let p = *p as usize;
            let control = g.preds[p].control;
            while let Some(&t) = candidates.get(*next) {
                *next += 1;
                let rel = &g.rels[p];
                let tuple = rel.tuple(t);
                if !bound.iter().all(|(pos, v)| tuple[*pos] == *v) {
                    continue;
                }
                let mark = trail.len();
                let id = rel.ids[t];
                let fixed = g.fixed(id);
                if !unify_args(args, tuple, subst, trail) || fixed == Some(false) {
                    unbind(subst, trail, mark);
                    continue;
                }
                let lit = (!control && fixed != Some(true)).then_some(GLit::Pos(id));
                push_body_lit(g, rule, i, lit, body_atoms);
                return true;
            }
            false
        }
        Alts::Range { lo, next, hi } => {
            let ILit::Builtin(_, args, _) = &rule.body[i] else {
                unreachable!("the range of between/3")
            };
            while let Some(x) = next.take() {
                *next = (x < *hi).then(|| x + 1);
                let mark = trail.len();
                if unify_args(&args[2..], &[Val::Int(x)], subst, trail) {
                    part(g, rule, i, Part::Rank((x - *lo) as u32));
                    return true;
                }
                unbind(subst, trail, mark);
            }
            false
        }
        Alts::Solutions { sols, next } => {
            let ILit::Builtin(_, args, _) = &rule.body[i] else {
                unreachable!("the solutions of a built-in")
            };
            while let Some(sol) = sols.get(*next) {
                let rank = *next;
                *next += 1;
                let mark = trail.len();
                if unify_args(args, sol, subst, trail) {
                    part(g, rule, i, Part::Rank(rank as u32));
                    return true;
                }
                unbind(subst, trail, mark);
            }
            false
        }
        Alts::Lists { lists, next } => {
            let ILit::Collect(c) = &rule.body[i] else {
                unreachable!("the lists of a findall")
            };
            while let Some(&(list, cond)) = lists.get(*next) {
                *next += 1;
                let mark = trail.len();
                if !unify_args(std::slice::from_ref(&c.result), &[list], subst, trail) {
                    unbind(subst, trail, mark);
                    continue;
                }
                let lit = cond.map(|(pos, a)| GLit::new(a, pos));
                push_body_lit(g, rule, i, lit, body_atoms);
                return true;
            }
            false
        }
    }
}

/// Takes the one alternative of literal `i` ([`Alts::Once`]), if it has
/// one. Where it has none the walk unbinds what this bound.
fn take_once(
    g: &mut Grounder,
    rule: &IRule,
    i: usize,
    subst: &mut [Option<Val>],
    trail: &mut Vec<u32>,
    body_atoms: &mut Vec<GLit>,
) -> bool {
    match &rule.body[i] {
        ILit::Pos(p, args) => {
            let p = *p;
            let Some(id) = with_resolved(args, subst, |vals| g.lookup_atom(p, vals)) else {
                return false;
            };
            let fixed = g.fixed(id);
            if fixed == Some(false) {
                return false;
            }
            let lit =
                (!g.preds[p as usize].control && fixed != Some(true)).then_some(GLit::Pos(id));
            push_body_lit(g, rule, i, lit, body_atoms);
            true
        }
        ILit::Neg(p, args) => {
            if g.current_stratum.contains(p) && !g.complete(*p, args, subst) {
                // Same recursive component: possibility unknown yet.
                let id = with_resolved(args, subst, |vals| g.placeholder_atom(*p, vals));
                push_body_lit(g, rule, i, Some(GLit::Neg(id)), body_atoms);
                return true;
            }
            match with_resolved(args, subst, |vals| g.lookup_atom(*p, vals)) {
                // An atom true in every world: the literal is false. Kept
                // as a literal, it would not stop a demand, whose rule
                // drops its body: cplint's left-corner grammar demanded
                // every derivation of a goal's third clause behind
                // `\+ lc(G, B, rule(G, [B|_]))`, which holds nowhere.
                Some(id) if g.fixed(id) == Some(true) || g.certain(id) => false,
                Some(id) if g.fixed(id) == Some(false) => {
                    push_body_lit(g, rule, i, None, body_atoms);
                    true
                }
                // Possible atom: keep the negative literal.
                Some(id) => {
                    push_body_lit(g, rule, i, Some(GLit::Neg(id)), body_atoms);
                    true
                }
                // Impossible atom: the literal is true.
                None => {
                    push_body_lit(g, rule, i, None, body_atoms);
                    true
                }
            }
        }
        ILit::Switch(p, args) => {
            let (id, _) = with_resolved(args, subst, |vals| g.atom_id(*p, vals));
            push_body_lit(g, rule, i, Some(GLit::Pos(id)), body_atoms);
            true
        }
        ILit::NegSwitch(p, args) => {
            let (id, _) = with_resolved(args, subst, |vals| g.atom_id(*p, vals));
            push_body_lit(g, rule, i, Some(GLit::Neg(id)), body_atoms);
            true
        }
        ILit::Cmp(op, a, b) => {
            let arithmetic = op.arithmetic();
            let sides = [side(g, a, subst, arithmetic), side(g, b, subst, arithmetic)];
            let [x, y] = sides.map(|s| s.map_err(NoValue::error));
            match (x, y) {
                (Err(Some(e)), _) | (_, Err(Some(e))) => {
                    g.fail(e);
                    false
                }
                (Ok(x), Ok(y)) => compare(g, *op, x, y),
                (Err(None), Ok(y)) if *op == CmpOp::Eq => match a.as_arg() {
                    Some(Arg::Var(v)) => {
                        bind(subst, trail, *v, y);
                        true
                    }
                    _ => false,
                },
                (Ok(x), Err(None)) if *op == CmpOp::Eq => match b.as_arg() {
                    Some(Arg::Var(v)) => {
                        bind(subst, trail, *v, x);
                        true
                    }
                    _ => false,
                },
                // An unbound side fails the literal.
                _ => false,
            }
        }
        ILit::Is(v, e) => {
            let x = match eval_num(g, e, subst) {
                Ok(n) => n.rounded().val(),
                Err(why) => {
                    if let Some(e) = why.error() {
                        g.fail(e);
                    }
                    return false;
                }
            };
            unify_args(std::slice::from_ref(v), &[x], subst, trail)
        }
        // Taken apart where the term is bound, built from its bound
        // arguments otherwise.
        ILit::Build(target, name, args) => match arg_val(target, subst) {
            Some(Val::Fn(id)) => {
                let key = g.terms.keys.list(id as usize);
                key[0] == Val::Sym(*name) && key.len() == 1 + args.len() && {
                    let vals: Vec<Val> = key[1..].to_vec();
                    unify_args(args, &vals, subst, trail)
                }
            }
            Some(_) => false,
            None => {
                let vals = resolve(args, subst);
                let v = g.intern_fn(*name, &vals, true);
                unify_args(std::slice::from_ref(target), &[v], subst, trail)
            }
        },
        // A negated built-in holds where no solution matches its arguments.
        ILit::Builtin(b, args, _) => {
            let vals: Vec<Option<Val>> = args.iter().map(|a| arg_val(a, subst)).collect();
            !solutions(g, *b, &vals).iter().any(|s| {
                args.iter()
                    .zip(s)
                    .all(|(a, v)| arg_val(a, subst) == Some(*v))
            })
        }
        // enter() gives a findall its lists as alternatives (Alts::Lists).
        ILit::Collect(_) => unreachable!("a findall is taken from its lists"),
    }
}
