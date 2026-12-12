//! The values the grounder builds: symbols, numbers and interned ground
//! compound terms, and the arithmetic over them.

use std::fmt;

use rustc_hash::FxHashMap;

use super::GroundError;
use crate::ground::interned::Interned;
use crate::syntax::{CONS, CmpOp, Compound, F64, NIL, Name, Term, int_float_cmp};

/// The depth of the deepest term the grounder builds.
pub(crate) const MAX_DEPTH: u32 = 10_000;

/// An interned constant: a symbol, a number, or a ground compound term of
/// [`Terms`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Val {
    Sym(u32),
    Int(i64),
    Fn(u32),
    /// A float's bits: `2.0` is not `2`.
    Float(u64),
}

/// The values a grounding builds, bottom-up or top-down: the symbols, and
/// the ground compound terms, each once, a value ([`Val::Fn`]) whose
/// structure is its name and its arguments' values. A value is the term:
/// two terms are equal where their values are.
#[derive(Default)]
pub(super) struct Terms {
    pub(super) syms: Interner,
    /// Each term's name and arguments, `[Sym(name), args..]`, and its
    /// depth.
    pub(super) keys: Interned<Val>,
    depths: Vec<u32>,
    /// The terms built from their keys, for printing and the standard
    /// order ([`Terms::term_of`]): those of the atoms printed and the
    /// values compared, not every term, which a grammar's demands make by
    /// the tens of millions.
    built: FxHashMap<u32, Term>,
    /// The symbols `[]` and `'[|]'` once a list is read
    /// ([`Terms::list_syms`]).
    lists: Option<(u32, u32)>,
    /// What gave the grounding up: the allocator refused a block the terms,
    /// the atoms or the rules grew by ([`Terms::room`]), or an error
    /// ([`Terms::fail`]). The terms keep it because both groundings that
    /// own them, and the built-ins that build terms, give up here.
    pub(super) refused: bool,
    pub(super) error: Option<GroundError>,
}

/// A number of the arithmetic.
#[derive(Clone, Copy, Debug)]
pub(super) enum Num {
    I(i64),
    F(f64),
}

impl Num {
    pub(super) fn val(self) -> Val {
        match self {
            Num::I(i) => Val::Int(i),
            Num::F(x) => Val::Float(x.to_bits()),
        }
    }
    /// The number as a term holds it ([`F64::rounded`]): what `is` binds.
    /// A comparison reads the number computed.
    pub(super) fn rounded(self) -> Num {
        match self {
            Num::F(x) => Num::F(F64::rounded(x).0),
            i => i,
        }
    }
    pub(super) fn float(self) -> f64 {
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
pub(super) enum ArithFn {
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
pub(super) enum NoValue {
    /// A variable is unbound: the literal fails.
    Fails,
    /// ProbLog stops on it with an ArithmeticError: the function is undefined
    /// at its arguments, or a term is no arithmetic function.
    Stops(String),
}

impl NoValue {
    /// The error ProbLog stops with, if it stops.
    pub(super) fn error(self) -> Option<GroundError> {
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
pub(super) fn num_order(x: Num, y: Num) -> Option<std::cmp::Ordering> {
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
    pub(super) fn of(name: &str, arity: usize) -> Option<ArithFn> {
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
    pub(super) fn value(self, args: &[Num]) -> Result<Num, NoValue> {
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
pub(super) struct Interner {
    pub(super) names: Vec<Name>,
    pub(super) ids: FxHashMap<Name, u32>,
}

impl Interner {
    pub(super) fn intern(&mut self, s: &Name) -> u32 {
        if let Some(&i) = self.ids.get(s) {
            return i;
        }
        let i = self.names.len() as u32;
        self.names.push(s.clone());
        self.ids.insert(s.clone(), i);
        i
    }
}
impl Terms {
    /// Whether `reserve` made room for one more of the vectors and tables
    /// the grounding grows by, the terms, the atoms and the rules, which
    /// double as they grow; where the allocator refuses a block, the
    /// grounding is given up ([`GroundError::OutOfMemory`]) rather than
    /// aborted, as a diagram operation is refused. A taint analysis of
    /// PSouffle's grew its atoms to 2 GiB and aborted there
    /// (taint_video_game, under 12 GB).
    pub(super) fn room(&mut self, reserve: impl FnOnce(&mut Self) -> bool) -> bool {
        self.refused = self.refused || !reserve(self);
        !self.refused
    }

    /// Gives the grounding up with `e`, unless it is given up already.
    pub(super) fn fail(&mut self, e: GroundError) {
        self.error.get_or_insert(e);
    }

    /// The value of the ground term `t`, its compound terms interned from
    /// the inside out, a list's spine in a loop.
    pub(super) fn val(&mut self, t: &Term) -> Val {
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
    pub(super) fn term_of(&mut self, v: Val) -> Term {
        let Val::Fn(id) = v else {
            return self.leaf_term(v);
        };
        let mut work: Vec<(u32, bool)> = vec![(id, false)];
        while let Some((id, ready)) = work.pop() {
            if self.built.contains_key(&id) {
                continue;
            }
            let key = self.keys.list(id as usize);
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
                    Val::Fn(a) => self.built[&a].clone(),
                    a => self.leaf_term(a),
                })
                .collect();
            let t = Compound::term(self.syms.names[name as usize].clone(), args);
            self.built.insert(id, t);
        }
        self.built[&id].clone()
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
    /// ([`Terms::room`]) and the value returned is read no more: the
    /// terms of a grammar's demands grow by blocks of gigabytes.
    pub(super) fn intern_fn(&mut self, name: u32, args: &[Val], built: bool) -> Val {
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
        if !self.room(|t| t.keys.try_reserve(1, key.len()) && t.depths.try_reserve(1).is_ok()) {
            return Val::Sym(name);
        }
        let (id, new) = self.keys.id(key);
        if !new {
            return Val::Fn(id);
        }
        let depth = if built {
            1 + args
                .iter()
                .map(|a| match a {
                    Val::Fn(i) => self.depths[*i as usize],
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
        self.depths.push(depth);
        Val::Fn(id)
    }

    /// The symbols `[]` and `'[|]'`.
    pub(super) fn list_syms(&mut self) -> (u32, u32) {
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
    pub(super) fn spine(&self, v: Val, cons: u32) -> (Vec<Val>, Vec<Val>) {
        let (mut items, mut tails) = (Vec::new(), vec![v]);
        let mut v = v;
        while let Val::Fn(id) = v {
            let key = self.keys.list(id as usize);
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
    pub(super) fn items(&mut self, v: Val) -> Option<Vec<Val>> {
        let (nil, cons) = self.list_syms();
        let (items, tails) = self.spine(v, cons);
        (tails.last() == Some(&Val::Sym(nil))).then_some(items)
    }

    /// The list of `items` followed by `tail`.
    pub(super) fn make_list(&mut self, items: &[Val], tail: Val) -> Val {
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
    pub(super) fn num(&self, v: Val) -> Result<Num, NoValue> {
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
                    let key = self.keys.list(id as usize);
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
}

/// Whether `x op y` holds of two values. Two terms are equal where their
/// values are, every ground term being interned once.
pub(super) fn compare(terms: &mut Terms, op: CmpOp, x: Val, y: Val) -> bool {
    match op {
        CmpOp::Eq | CmpOp::Identical => x == y,
        CmpOp::Ne | CmpOp::NotIdentical => x != y,
        _ => {
            let (a, b) = (terms.term_of(x), terms.term_of(y));
            op.holds(&a, &b)
        }
    }
}
