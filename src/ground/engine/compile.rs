//! A clause compiled to the grounder's internal rule.

use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};

use super::terms::{ArithFn, NoValue, Num, Terms, Val};
use super::{GroundError, Grounder, PredId};
use crate::ground::front::schedule::{Order, schedule_keyed};
use crate::syntax::{Builtin, Clause, CmpOp, Gather, Literal, Term};

/// A body literal in internal form. Variables are indices into the rule's
/// substitution vector.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Arg {
    Var(u32),
    Val(Val),
}

#[derive(Clone, Debug)]
pub(super) enum ILit {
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
pub(super) struct ICollect {
    pub(super) aux: PredId,
    pub(super) shared: Vec<Arg>,
    pub(super) result: Arg,
    pub(super) gather: Gather,
    pub(super) text: Arc<str>,
}

/// An arithmetic expression in internal form.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum IExpr {
    Arg(Arg),
    Op(ArithFn, Vec<IExpr>),
}

impl IExpr {
    pub(super) fn as_arg(&self) -> Option<&Arg> {
        match self {
            IExpr::Arg(a) => Some(a),
            IExpr::Op(..) => None,
        }
    }
}

/// What a counted rule records of its derivations ([`Derivation`](super::Derivation)): its
/// clause's group, and the places in the walk of its body literals in the
/// clause's order.
#[derive(Clone, Debug)]
pub(super) struct Counted {
    pub(super) group: u32,
    pub(super) order: Vec<usize>,
}

impl Counted {
    pub(super) fn new(group: u32, ordered: &[usize]) -> Box<Self> {
        let mut order: Vec<usize> = (0..ordered.len()).collect();
        order.sort_by_key(|&k| ordered[k]);
        Box::new(Counted { group, order })
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct IRule {
    pub(super) head: (PredId, Vec<Arg>),
    /// Body literals, reordered so every negative/comparison literal comes
    /// right after the positive literals that bind its variables.
    pub(super) body: Vec<ILit>,
    /// The place in the clause of each literal of `body`: ProbLog reads a
    /// body in the clause's order, which says where an arithmetic error
    /// is raised ([`defer`](super::walk::defer)).
    pub(super) source: Vec<usize>,
    /// The key of each positive literal of `body`, where it has one
    /// ([`IsKey`]).
    pub(super) keys: Vec<Option<IsKey>>,
    pub(super) num_vars: u32,
    /// Of a rule of a predicate a findall reads.
    pub(super) counted: Option<Box<Counted>>,
}

/// What a join looks a positive atom's tuples up by besides its bound
/// arguments: the value of `E` in a later `V is E` whose `E` reads only
/// variables of the atom, which the walk tests once the atom binds them.
/// Where `V` is bound when the walk enters the atom, the tuples that can
/// pass the test are those whose `E` evaluates to `V`: the posting list
/// of `V`'s value in the relation's index by `E` ([`Relation::keyed`](super::relation::Relation::keyed)).
/// Without it the walk tried every tuple of the atom against the test: a
/// chain grounded from its bound end, `r(S, T) :- r(S, T1), step(T),
/// T1 is T + 1`, scanned every step for each new link, and a loop of
/// 3 000 steps entered 27 million body literals where its levels take
/// 63 000.
#[derive(Clone, Debug)]
pub(super) struct IsKey {
    /// `V`.
    pub(super) result: Arg,
    /// `E`, each variable the place in the atom's arguments that binds it.
    pub(super) expr: IExpr,
}

/// The key of each positive atom of `body` ([`IsKey`]): the first `V is E`
/// after it whose `E` reads variables of the atom alone, one at least, and
/// whose `V` the atom does not bind, with no built-in or findall between,
/// whose errors the walk raises for the tuples the test then rejects.
pub(super) fn keys(body: &[ILit]) -> Vec<Option<IsKey>> {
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
pub(super) fn bound_at(body: &[ILit], k: usize, a: &Arg) -> bool {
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

/// Compile the clauses to internal form, checking safety; a `counted`
/// rule records its derivations ([`Derivation`](super::Derivation)).
pub(super) fn compile_rule<'a>(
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
            other => Arg::Val(g.terms.val(other)),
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
            // `V = f(A..)`, its arguments flat ([`super::super::front::lowering`]).
            Literal::Cmp(CmpOp::Eq, x, y)
                if x.is_var() && !y.is_ground() && y.as_compound().is_some()
                    || y.is_var() && !x.is_ground() && x.as_compound().is_some() =>
            {
                let (v, t) = if x.is_var() { (x, y) } else { (y, x) };
                let (name, args) = t.as_compound().expect("a compound side");
                let target = var_of(v, &mut vars, g);
                let name = g.terms.syms.intern(name);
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
pub(super) fn arg_val(a: &Arg, subst: &[Option<Val>]) -> Option<Val> {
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
pub(super) fn eval_num(terms: &Terms, e: &IExpr, subst: &[Option<Val>]) -> Result<Num, NoValue> {
    match e {
        IExpr::Arg(a) => terms.num(bound_val(a, subst)?),
        IExpr::Op(f, args) => {
            let mut xs = [Num::I(0); 2];
            for (x, a) in xs.iter_mut().zip(args) {
                *x = eval_num(terms, a, subst)?;
            }
            f.value(&xs[..args.len()])
        }
    }
}

/// A side of a comparison: a term, or the number it evaluates to where the
/// comparison is arithmetic and it is a compound term or an expression.
pub(super) fn side(
    terms: &Terms,
    e: &IExpr,
    subst: &[Option<Val>],
    arithmetic: bool,
) -> Result<Val, NoValue> {
    match e {
        IExpr::Arg(a) => {
            let v = bound_val(a, subst)?;
            if arithmetic && matches!(v, Val::Fn(_)) {
                terms.num(v).map(Num::val)
            } else {
                Ok(v)
            }
        }
        IExpr::Op(..) => eval_num(terms, e, subst).map(Num::val),
    }
}

/// The order in which `clause`'s body is ground, every literal with the
/// variables it needs bound by those before it ([`schedule_keyed`]),
/// `switch` saying which of its atoms are switches and `keys` the keys of
/// the relation each reads; an unsafe rule's error where a literal or a
/// head variable is left unbound.
pub(super) fn schedule_rule<'k>(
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
