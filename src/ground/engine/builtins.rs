//! The built-ins' solutions over ground values.

use rustc_hash::FxHashMap;

use super::GroundError;
use super::terms::{ArithFn, NoValue, Num, Terms, Val, num_order};
use crate::syntax::{Builtin, Name, term_cmp};

/// The flattenings of `v`, as `flatten/2`'s clauses give them: `[]` is no
/// item, a list cell the flattenings of its head followed by those of its
/// tail, and anything else, a cell of a list that is not proper among
/// them, itself.
fn flattened(terms: &mut Terms, v: Val, nil: Val, cons: u32) -> Vec<Vec<Val>> {
    if v == nil {
        return vec![Vec::new()];
    }
    let (items, tails) = terms.spine(v, cons);
    let mut out = Vec::new();
    if let (Some(&head), Some(&tail)) = (items.first(), tails.get(1)) {
        let tails = flattened(terms, tail, nil, cons);
        for h in flattened(terms, head, nil, cons) {
            for t in &tails {
                out.push(h.iter().chain(t).copied().collect());
            }
        }
    }
    if terms.items(v).is_none() {
        out.push(vec![v]);
    }
    out
}

/// The argument tuples of the solutions of a built-in under the values
/// bound of its arguments, in the order ProbLog's library enumerates them;
/// the caller unifies each with the arguments. `between/3` enumerating its
/// range is the caller's ([`ground_body`](super::walk::ground_body)).
pub(super) fn solutions(terms: &mut Terms, b: Builtin, vals: &[Option<Val>]) -> Vec<Vec<Val>> {
    let (nil, cons) = terms.list_syms();
    let nil = Val::Sym(nil);
    let one = |sol: Vec<Val>| vec![sol];
    match b {
        Builtin::Member => {
            let l = vals[1].expect("mode");
            let (items, _) = terms.spine(l, cons);
            items.into_iter().map(|x| vec![x, l]).collect()
        }
        Builtin::Memberchk => {
            let l = vals[1].expect("mode");
            let (items, _) = terms.spine(l, cons);
            let first = match vals[0] {
                Some(x) => items.into_iter().find(|&y| y == x),
                None => items.first().copied(),
            };
            first.map_or_else(Vec::new, |x| one(vec![x, l]))
        }
        Builtin::Append => append_solutions(terms, vals, nil, cons),
        Builtin::Length => {
            let l = vals[0].expect("mode");
            terms
                .items(l)
                .map_or_else(Vec::new, |items| one(vec![l, Val::Int(items.len() as i64)]))
        }
        Builtin::Last => {
            let l = vals[0].expect("mode");
            match terms.items(l).and_then(|items| items.last().copied()) {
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
        | Builtin::Flatten => list_builtin_solutions(terms, b, vals, nil, cons),
        // The element itself, the later of equal ones: `M > X` keeps `M`
        // and `M =< X` takes `X`.
        Builtin::MaxList | Builtin::MinList => extremum_list(terms, b, vals[0].expect("mode")),
        // The pairs `(G, V)` of a list by their groups `G`, in the order of
        // each group's first pair, a group with its values in order, as
        // ProbLog's library(lists) groups them.
        Builtin::EnumGroups => enum_groups(terms, vals[0].expect("mode"), nil),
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
        | Builtin::Delete => set_solutions(terms, b, vals, nil, cons),
        // Integers only, as ProbLog's plus/3: the third from the first two,
        // or one of those from the other and the third.
        Builtin::Plus => plus_solutions(vals),
        // The order of the two terms in the standard order: `<`, `=` or `>`.
        Builtin::Compare => {
            let (a, b) = (vals[1].expect("mode"), vals[2].expect("mode"));
            let (x, y) = (terms.term_of(a), terms.term_of(b));
            let order = match term_cmp(&x, &y) {
                std::cmp::Ordering::Less => "<",
                std::cmp::Ordering::Equal => "=",
                std::cmp::Ordering::Greater => ">",
            };
            let order = Val::Sym(terms.syms.intern(&Name::from(order)));
            one(vec![order, a, b])
        }
        Builtin::IsList => {
            let l = vals[0].expect("mode");
            terms.items(l).map_or_else(Vec::new, |_| one(vec![l]))
        }
        // A value is never a variable.
        Builtin::Var => Vec::new(),
        Builtin::Nonvar => one(vec![vals[0].expect("mode")]),
        // `T =.. L`: the list of a term's name and arguments, `[T]` for an
        // atom or a number; or the term of such a list.
        Builtin::Univ => univ_solutions(terms, vals, nil),
        // The test before a call of a goal that is a variable.
        Builtin::Callable => callable_solutions(terms, vals),
    }
}

fn list_builtin_solutions(
    terms: &mut Terms,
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
            let (items, tails) = terms.spine(l, cons);
            let end = tails[items.len()];
            (0..items.len())
                .map(|k| {
                    let rest: Vec<Val> =
                        items[..k].iter().chain(&items[k + 1..]).copied().collect();
                    vec![items[k], l, terms.make_list(&rest, end)]
                })
                .collect()
        }
        Builtin::Nth0 | Builtin::Nth1 => {
            let base = i64::from(b == Builtin::Nth1);
            let l = vals[1].expect("mode");
            let (items, _) = terms.spine(l, cons);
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
            terms.items(l).map_or_else(Vec::new, |mut items| {
                items.reverse();
                let r = terms.make_list(&items, nil);
                one(vec![l, r])
            })
        }
        // `B is A + X` from `A = 0`, left to right.
        Builtin::SumList => {
            let l = vals[0].expect("mode");
            let sum = terms.items(l).map(|items| {
                items.iter().try_fold(Num::I(0), |acc, &x| {
                    Ok::<_, NoValue>(ArithFn::Add.value(&[acc, terms.num(x)?])?.rounded())
                })
            });
            match sum {
                Some(Ok(s)) => one(vec![l, s.val()]),
                Some(Err(why)) => {
                    if let Some(e) = why.error() {
                        terms.fail(e);
                    }
                    Vec::new()
                }
                None => Vec::new(),
            }
        }
        // The items in the standard order of terms, equal ones once.
        Builtin::Sort => {
            let l = vals[0].expect("mode");
            let (mut items, _) = terms.spine(l, cons);
            items.sort_by(|&x, &y| term_cmp(&terms.term_of(x), &terms.term_of(y)));
            items.dedup();
            let s = terms.make_list(&items, nil);
            one(vec![l, s])
        }
        // The lists concatenated, the last as the tail, as `append/2`'s
        // clauses concatenate them.
        Builtin::AppendLists => {
            let lists = terms.items(vals[0].expect("mode"));
            let Some((&last, init)) = lists.as_deref().and_then(<[Val]>::split_last) else {
                return match lists {
                    Some(_) => one(vec![vals[0].expect("mode"), nil]),
                    None => Vec::new(),
                };
            };
            let mut items = Vec::new();
            for &l in init {
                match terms.items(l) {
                    Some(xs) => items.extend(xs),
                    None => return Vec::new(),
                }
            }
            let joined = terms.make_list(&items, last);
            one(vec![vals[0].expect("mode"), joined])
        }
        Builtin::Flatten => {
            let l = vals[0].expect("mode");
            flattened(terms, l, nil, cons)
                .into_iter()
                .map(|items| vec![l, terms.make_list(&items, nil)])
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

fn univ_solutions(terms: &mut Terms, vals: &[Option<Val>], nil: Val) -> Vec<Vec<Val>> {
    match vals {
        [Some(t), _] => {
            let parts = match *t {
                Val::Fn(id) => terms.keys.list(id as usize).to_vec(),
                v => vec![v],
            };
            let l = terms.make_list(&parts, nil);
            vec![vec![*t, l]]
        }
        [None, Some(l)] => match univ(terms, *l) {
            Ok(t) => vec![vec![t, *l]],
            Err(e) => {
                terms.fail(e);
                Vec::new()
            }
        },
        _ => unreachable!("mode"),
    }
}

fn append_solutions(terms: &mut Terms, vals: &[Option<Val>], nil: Val, cons: u32) -> Vec<Vec<Val>> {
    match (vals[0], vals[1], vals[2]) {
        (Some(a), Some(b), _) => match terms.items(a) {
            Some(items) => vec![vec![a, b, terms.make_list(&items, b)]],
            None => Vec::new(),
        },
        (a, b, Some(c)) => {
            let (items, tails) = terms.spine(c, cons);
            // The splits a bound prefix or suffix names, or all of them.
            let splits: Vec<usize> = match (a, b) {
                (Some(a), _) => match terms.items(a) {
                    Some(p) if items.starts_with(&p) => vec![p.len()],
                    _ => Vec::new(),
                },
                (None, Some(b)) => tails.iter().position(|&t| t == b).into_iter().collect(),
                (None, None) => (0..tails.len()).collect(),
            };
            splits
                .into_iter()
                .map(|k| vec![terms.make_list(&items[..k], nil), tails[k], c])
                .collect()
        }
        _ => unreachable!("append/3's mode"),
    }
}

fn extremum_list(terms: &mut Terms, b: Builtin, l: Val) -> Vec<Vec<Val>> {
    let keeps = if b == Builtin::MaxList {
        std::cmp::Ordering::Greater
    } else {
        std::cmp::Ordering::Less
    };
    let best = terms.items(l).and_then(|items| {
        let (&first, rest) = items.split_first()?;
        rest.iter().try_fold(first, |m, &x| {
            let ord = num_order(terms.num(m).ok()?, terms.num(x).ok()?)?;
            Some(if ord == keeps { m } else { x })
        })
    });
    best.map_or_else(Vec::new, |m| vec![vec![l, m]])
}

fn enum_groups(terms: &mut Terms, l: Val, nil: Val) -> Vec<Vec<Val>> {
    let Some(pairs) = terms.items(l) else {
        return Vec::new();
    };
    let mut groups: Vec<(Val, Vec<Val>)> = Vec::new();
    let mut index: FxHashMap<Val, usize> = FxHashMap::default();
    for p in pairs {
        let Val::Fn(id) = p else {
            return Vec::new();
        };
        let &[_, k, v, ..] = terms.keys.list(id as usize) else {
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
        .map(|(k, vs)| vec![l, k, terms.make_list(&vs, nil)])
        .collect()
}

fn set_solutions(
    terms: &mut Terms,
    b: Builtin,
    vals: &[Option<Val>],
    nil: Val,
    cons: u32,
) -> Vec<Vec<Val>> {
    let (l, other) = (vals[0].expect("mode"), vals[1].expect("mode"));
    let Some(items) = terms.items(l) else {
        return Vec::new();
    };
    let set = match b {
        Builtin::Delete => vec![other],
        _ => terms.spine(other, cons).0,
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
        Builtin::Intersection => vec![vec![l, other, terms.make_list(&kept(true), nil)]],
        // `union(Xs, Ys, R)`: the items not in `Ys`, then `Ys`.
        Builtin::Union => vec![vec![l, other, terms.make_list(&kept(false), other)]],
        _ => vec![vec![l, other, terms.make_list(&kept(false), nil)]],
    }
}

fn callable_solutions(terms: &mut Terms, vals: &[Option<Val>]) -> Vec<Vec<Val>> {
    let vals: Vec<Val> = vals.iter().map(|v| v.expect("mode")).collect();
    let goal = match vals[0] {
        Val::Sym(name) => Some((name, 0)),
        Val::Fn(id) => match terms.keys.list(id as usize) {
            [Val::Sym(name), args @ ..] => Some((*name, args.len())),
            _ => unreachable!("a term's key starts with its name"),
        },
        Val::Int(_) | Val::Float(_) => None,
    };
    let outcome = match goal {
        Some((name, k)) => callable(terms, name, k, &vals[1..]),
        None => Err(GroundError::Unsupported(format!(
            "call/N of {}, which is no goal (ProbLog's type error)",
            terms.term_of(vals[0])
        ))),
    };
    match outcome {
        Ok(true) => vec![vals],
        Ok(false) => Vec::new(),
        Err(e) => {
            terms.fail(e);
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
pub(super) fn callable(
    terms: &mut Terms,
    name: u32,
    k: usize,
    test: &[Val],
) -> Result<bool, GroundError> {
    let &[Val::Int(n), list, Val::Sym(unknown)] = test else {
        unreachable!("the library writes the test")
    };
    let items = terms.items(list).expect("the library writes a list");
    let listed = items.iter().any(|&item| match item {
        Val::Fn(id) => {
            let key = terms.keys.list(id as usize);
            key[1] == Val::Sym(name) && key[2] == Val::Int(k as i64)
        }
        _ => false,
    });
    if listed {
        return Ok(true);
    }
    let pred = terms.syms.names[name as usize].clone();
    let arity = k + n as usize;
    // ProbLog's call/N finds no clauses for a conjunction or a
    // disjunction.
    let builtin = super::super::front::lowering::problog_builtin(&pred, arity)
        && !matches!(&*pred, "," | ";");
    if !builtin && &*terms.syms.names[unknown as usize] == "fail" {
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
fn univ(terms: &mut Terms, l: Val) -> Result<Val, GroundError> {
    let error = |terms: &mut Terms, why: &str| {
        GroundError::Unsupported(format!(
            "_ =.. {}: {why} (ProbLog's call mode error)",
            terms.term_of(l)
        ))
    };
    match terms.items(l).as_deref() {
        Some([t]) => Ok(*t),
        Some([Val::Sym(name), args @ ..]) if !args.is_empty() => {
            Ok(terms.intern_fn(*name, args, true))
        }
        Some([]) => Err(error(terms, "an empty list")),
        Some(_) => Err(error(terms, "its first item is no atom")),
        None => Err(error(terms, "no list")),
    }
}
