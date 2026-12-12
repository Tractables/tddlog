//! Discrete Bayesian and Markov networks, read as programs.
//!
//! A network file is read as a ProbLog program, which `tddlog --program`
//! prints, and that program is what tddlog answers: every variable `X` with
//! parents `P1..Pm` becomes one annotated disjunction per row of its
//! conditional table,
//!
//! ```text
//! p1::x(v1); ...; pk::x(vk) :- p1(u1), ..., pm(um).
//! ```
//!
//! so the program is ground and every rule is a row. Names are lowercased
//! and every other character but a letter, a digit or `_` becomes `_`, with
//! `v_` before a name that does not start with a letter; a clash is an
//! error. Zero-probability heads are dropped, a row with one certain value
//! is a plain rule, and a row that sums to one up to the rounding of its
//! decimals is divided by its sum (`rows.rs`); a UAI file's rows are read
//! as written instead, their sums kept as factors where they are more than
//! rounding or where a table's rows all have one. The rules come in the
//! order of a depth-first walk from each variable in turn to its parents.
//!
//! What tddlog answers is that program's rows of the variables the queries
//! and the evidence read and of their ancestors ([`ReadOptions::whole`]):
//! no query or evidence depends on another row, which grounding would
//! drop, and a large network asked about a few of its variables is then
//! not written out and parsed whole for them.
//!
//! The formats, by the file's extension ([`Format::of_path`]): BIF
//! (`.bif`), Hugin (`.net`, `.hugin`), GeNIe (`.xdsl`, its `cpt` nodes),
//! and the UAI format (`.uai`), whose variables are named `x0`, `x1`, ...
//! and their values `v_0`, `v_1`, .... A UAI file's functions are read as
//! written, their product the partition function. A UAI `MARKOV` file
//! whose functions are the conditional tables of a Bayesian network, up to
//! the rounding of their decimals, is read as that network. A table whose
//! rows do not all sum to one is its rows divided by their sums times the
//! factor of those sums over its parents, in which a row that sums to one
//! up to rounding has one where the sums differ. Any other `MARKOV` network's
//! variables get uniform priors, times their unary factors normalized.
//! Every other factor `f` becomes a variable `fJ` of one value `ok`,
//! observed, whose row for each assignment of its scope holds the factor's
//! entry divided by its largest, and a factor of one entry is left out:
//! `P(e)` of the program is then the partition function given the
//! evidence divided by `10^c`, the offset [`NetworkProgram::log10_offset`]
//! gives and the program's first line states (`uai.rs`).
//!
//! The evidence is an Ace `.inst` file or, for a UAI network, a UAI
//! `.evid` file. The queries are every value of every variable, or of the
//! variables without children, or of the variables named, the observed
//! ones left out; or none, the program for `P(e)` alone, which breaks the
//! colour symmetry of a Markov network without evidence where it has one.

mod bif;
mod hugin;
pub(crate) mod rows;
mod scan;
mod uai;
mod xdsl;
mod xml;

use std::collections::HashMap;
use std::fmt::Write;

/// A network file's format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// The Bayesian Interchange Format, `.bif`.
    Bif,
    /// Hugin's `.net` (also `.hugin`).
    Hugin,
    /// GeNIe's `.xdsl`.
    Xdsl,
    /// The UAI inference competitions' `.uai`, `BAYES` or `MARKOV`.
    Uai,
}

impl Format {
    /// The format of the file at `path`, by its extension; `None` for any
    /// other file, a program.
    pub fn of_path(path: &str) -> Option<Format> {
        let extension = std::path::Path::new(path).extension()?.to_str()?;
        Some(match extension {
            "bif" => Format::Bif,
            "net" | "hugin" => Format::Hugin,
            "xdsl" => Format::Xdsl,
            "uai" => Format::Uai,
            _ => return None,
        })
    }
}

/// Which variables the program queries, each at every value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Queries {
    /// Every variable.
    All,
    /// The variables without children.
    Leaves,
    /// The variables named, as the file names them.
    Named(Vec<String>),
    /// None: the program for `P(e)` alone.
    None,
}

impl std::str::FromStr for Queries {
    type Err = String;

    /// `all`, `leaves`, or variables' names separated by commas.
    fn from_str(s: &str) -> Result<Queries, String> {
        Ok(match s {
            "all" => Queries::All,
            "leaves" => Queries::Leaves,
            _ if s.is_empty() => return Err("no variable to query".into()),
            _ => Queries::Named(s.split(',').map(str::to_string).collect()),
        })
    }
}

/// An evidence file's contents.
#[derive(Clone, Copy, Debug)]
pub enum Evidence<'a> {
    /// Ace's `.inst`: `<inst id="X" value="v"/>` under `<instantiation>`.
    Inst(&'a [u8]),
    /// A UAI evidence file, `.evid`: `N i1 u1 ... iN uN`.
    Uai(&'a [u8]),
}

impl<'a> Evidence<'a> {
    /// The evidence of the file at `path`, whose contents are `data`, by
    /// its extension.
    pub fn of_path(path: &str, data: &'a [u8]) -> Result<Evidence<'a>, String> {
        match std::path::Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
        {
            Some("inst") => Ok(Evidence::Inst(data)),
            Some("evid") => Ok(Evidence::Uai(data)),
            _ => Err(format!(
                "{path}: evidence is an Ace .inst file or a UAI .evid file"
            )),
        }
    }
}

/// How an input is read ([`crate::read`]): a network's queries, evidence
/// file and rows, and a program's arguments.
#[derive(Clone, Debug)]
pub struct ReadOptions<'a> {
    /// The variables the program queries.
    pub queries: Queries,
    /// The evidence file's contents, if the network is read with one.
    pub evidence: Option<Evidence<'a>>,
    /// Divide every row by its sum, for a file that writes its tables in
    /// percent or as weights, as Ace's `-Xnormalize` does on reading.
    pub rescale: bool,
    /// The arguments of a ProbLog program or an LPAD, each the text of a
    /// term that takes the places `$1`, `$2`, ... of the program
    /// ([`crate::syntax`]), as the values after the program's file do on
    /// the command line; of a Dice program, the counts of its `iterate`s
    /// that it writes as places. Refused for a network or a netlist.
    pub arguments: Vec<String>,
    /// Write every variable's rows, as `--program` prints a network for
    /// the systems that read its program, and not only those of the
    /// variables the queries and the evidence read and of their
    /// ancestors, the part of the program they depend on.
    pub whole: bool,
}

/// Every variable queried, no evidence, the rows as written, no
/// arguments, the part of the program the queries depend on.
impl Default for ReadOptions<'_> {
    fn default() -> Self {
        ReadOptions {
            queries: Queries::All,
            evidence: None,
            rescale: false,
            arguments: Vec::new(),
            whole: false,
        }
    }
}

/// A network's program.
#[derive(Clone, Debug)]
pub struct NetworkProgram {
    /// The program's text.
    pub program: String,
    /// For a UAI `MARKOV` network, or a `BAYES` one whose rows do not all
    /// sum to one up to rounding, `log10 Z - log10 P(e)`: the base-10
    /// logarithm of the partition function given the evidence is the
    /// program's `log10 P(e)` plus this.
    pub log10_offset: Option<f64>,
}

/// Why arguments are refused for an input that is not a ProbLog program,
/// an LPAD or a Dice program ([`ReadOptions::arguments`]).
pub(crate) const ARGUMENTS: &str =
    "arguments ($1, $2, ...) are for a ProbLog program, an LPAD or a Dice program";

/// The program of the network file whose contents are `data`, in
/// `format`, read under `options`.
pub fn read(data: &[u8], format: Format, options: &ReadOptions) -> Result<NetworkProgram, String> {
    if let (Some(Evidence::Uai(_)), false) = (options.evidence, format == Format::Uai) {
        return Err("UAI evidence (.evid) is for a .uai network".into());
    }
    if !options.arguments.is_empty() {
        return Err(ARGUMENTS.into());
    }
    if options.rescale && format == Format::Uai {
        // uai.rs divides every row and keeps the sums as the file's factors.
        return Err("--rescale is not for a UAI file, whose functions are read as written".into());
    }
    let read = match format {
        Format::Bif => Read::of(bif::parse(&text(data))?),
        Format::Hugin => Read::of(hugin::parse(&text(data))?),
        Format::Xdsl => Read::of(xdsl::parse(data)?),
        Format::Uai => {
            // A program that asks nothing and observes nothing breaks a
            // Markov network's colour symmetry where it has one.
            let observes = match options.evidence {
                None => false,
                Some(Evidence::Inst(_)) => true,
                Some(Evidence::Uai(e)) => uai::observes(&text(e))?,
            };
            uai::parse(&text(data), options.queries == Queries::None && !observes)?
        }
    };
    let Read {
        mut network,
        forced,
        log10_offset,
    } = read;
    if options.rescale {
        network.rescale()?;
    }
    let mut evidence: Vec<(usize, usize)> = forced.into_iter().map(|f| (f, 0)).collect();
    match options.evidence {
        None => {}
        Some(Evidence::Inst(e)) => evidence.extend(xdsl::inst(e, &network)?),
        Some(Evidence::Uai(e)) => evidence.extend(uai::evid(&text(e), &network)?),
    }
    let mut program = String::new();
    if let Some(c) = log10_offset {
        program.push_str("% log10 Z - log10 P(e) = ");
        crate::syntax::write_float(&mut program, c).expect("a String takes any text");
        program.push('\n');
    }
    network.write(&mut program, &options.queries, &evidence, options.whole)?;
    Ok(NetworkProgram {
        program,
        log10_offset,
    })
}

/// A file's text: UTF-8, or else ISO-8859-1, which Ace's water, pigs and
/// mildew `.hugin` files are written in.
fn text(data: &[u8]) -> std::borrow::Cow<'_, str> {
    match std::str::from_utf8(data) {
        Ok(s) => s.into(),
        Err(_) => data
            .iter()
            .map(|&b| char::from(b))
            .collect::<String>()
            .into(),
    }
}

/// A network as read, with what its program observes besides the evidence
/// (a Markov network's factors, each at its one value) and its offset.
struct Read {
    network: Network,
    forced: Vec<usize>,
    log10_offset: Option<f64>,
}

impl Read {
    fn of(network: Network) -> Read {
        Read {
            network,
            forced: Vec::new(),
            log10_offset: None,
        }
    }
}

/// A discrete network: its variables in the file's order, their values
/// and conditional tables.
#[derive(Debug, Default)]
struct Network {
    names: Vec<String>,
    values: Vec<Vec<String>>,
    tables: Vec<Option<Table>>,
    index: HashMap<String, usize>,
}

/// A variable's conditional table: its parents, and its rows, each an
/// assignment of the parents (one value index per parent, `keys` flat)
/// and the probabilities of the variable's values (`probs` flat).
#[derive(Debug)]
struct Table {
    parents: Vec<usize>,
    keys: Vec<u32>,
    probs: Vec<f64>,
}

impl Network {
    /// Declares a variable with its values; a second declaration of a name,
    /// or a variable of no values, is an error.
    fn declare(&mut self, name: &str, values: Vec<String>) -> Result<usize, String> {
        if values.is_empty() {
            return Err(format!("{name} has no values"));
        }
        let v = self.names.len();
        if self.index.insert(name.to_string(), v).is_some() {
            return Err(format!("{name} is declared twice"));
        }
        self.names.push(name.to_string());
        self.values.push(values);
        self.tables.push(None);
        Ok(v)
    }

    fn variable(&self, name: &str) -> Result<usize, String> {
        self.index
            .get(name)
            .copied()
            .ok_or_else(|| format!("no variable {name}"))
    }

    fn value(&self, v: usize, value: &str) -> Result<usize, String> {
        self.values[v]
            .iter()
            .position(|u| u == value)
            .ok_or_else(|| format!("{} has no value {value}", self.names[v]))
    }

    /// The variable and parents of a table's `X | P1 ...` head, with the
    /// parents split by `split_parents`.
    fn parse_table_head<'a, I: Iterator<Item = &'a str>>(
        &self,
        head: &'a str,
        split_parents: impl FnOnce(&'a str) -> I,
    ) -> Result<(&'a str, usize, Vec<usize>), String> {
        let mut parts = head.split('|').map(scan::strip);
        let name = parts.next().unwrap_or("");
        let v = self.variable(name)?;
        let parents = match parts.next() {
            Some(p) if !p.is_empty() => split_parents(p)
                .map(|p| self.variable(scan::strip(p)))
                .collect::<Result<Vec<_>, _>>()?,
            _ => Vec::new(),
        };
        Ok((name, v, parents))
    }

    /// The observations `pairs` (a variable name and a value name each), a
    /// variable and a value index each, in the network's order. A variable
    /// or value the network does not have, or a variable observed twice, is
    /// an error.
    fn observations<V: AsRef<str>, U: AsRef<str>>(
        &self,
        pairs: impl IntoIterator<Item = (V, U)>,
    ) -> Result<Vec<(usize, usize)>, String> {
        let mut given: Vec<Option<usize>> = vec![None; self.names.len()];
        for (v, u) in pairs {
            let v = self.variable(v.as_ref())?;
            let u = self.value(v, u.as_ref())?;
            if given[v].replace(u).is_some() {
                return Err(format!("evidence: {} observed twice", self.names[v]));
            }
        }
        Ok(given
            .into_iter()
            .enumerate()
            .filter_map(|(v, u)| Some((v, u?)))
            .collect())
    }

    /// Every assignment of `parents`, the last changing fastest, flat.
    fn assignments(&self, parents: &[usize]) -> Vec<u32> {
        let sizes: Vec<usize> = parents.iter().map(|&p| self.values[p].len()).collect();
        let count: usize = sizes.iter().product();
        let mut keys = Vec::with_capacity(count * parents.len());
        let mut key = vec![0u32; parents.len()];
        for _ in 0..count {
            keys.extend_from_slice(&key);
            for j in (0..key.len()).rev() {
                key[j] += 1;
                if (key[j] as usize) < sizes[j] {
                    break;
                }
                key[j] = 0;
            }
        }
        keys
    }

    /// Sets `v`'s table to `probs`, one row per assignment of `parents` in
    /// order, the last parent changing fastest.
    fn set_product_table(
        &mut self,
        v: usize,
        parents: Vec<usize>,
        probs: Vec<f64>,
    ) -> Result<(), String> {
        let keys = self.assignments(&parents);
        let rows = keys.len().checked_div(parents.len()).unwrap_or(1);
        let k = self.values[v].len();
        if probs.len() != rows * k {
            return Err(format!(
                "{}: a table of {} numbers for {rows} rows of {k} values",
                self.names[v],
                probs.len()
            ));
        }
        self.tables[v] = Some(Table {
            parents,
            keys,
            probs,
        });
        Ok(())
    }

    /// The table of each variable; an error for a variable without one.
    fn tables(&self) -> Result<Vec<&Table>, String> {
        self.tables
            .iter()
            .zip(&self.names)
            .map(|(t, name)| t.as_ref().ok_or_else(|| format!("{name} has no table")))
            .collect()
    }

    /// Every row divided by its sum (`ReadOptions::rescale`); a row of
    /// zeros is an error.
    fn rescale(&mut self) -> Result<(), String> {
        for (v, table) in self.tables.iter_mut().enumerate() {
            let Some(table) = table else { continue };
            let k = self.values[v].len();
            for row in table.probs.chunks_mut(k) {
                let total = rows::fsum(row);
                if total.is_nan() || total <= 0.0 {
                    return Err(format!(
                        "{}: a row of zeros cannot be rescaled",
                        self.names[v]
                    ));
                }
                for p in row {
                    *p /= total;
                }
            }
        }
        Ok(())
    }

    /// Each variable after its parents, depth first from each variable in
    /// turn, the parents in their table's order; an error where a variable
    /// is its own ancestor, which no Bayesian network has.
    fn topological(&self, tables: &[&Table]) -> Result<Vec<usize>, String> {
        match parent_postorder(self.names.len(), |v| &tables[v].parents) {
            (order, None) => Ok(order),
            (_, Some(v)) => Err(format!(
                "{} is its own ancestor: the tables' parents make a cycle",
                self.names[v]
            )),
        }
    }

    /// The variables `queries` asks, observed or not.
    fn queried(&self, tables: &[&Table], queries: &Queries) -> Result<Vec<usize>, String> {
        Ok(match queries {
            Queries::All => (0..self.names.len()).collect(),
            Queries::Leaves => {
                let mut parent = vec![false; self.names.len()];
                for t in tables {
                    for &p in &t.parents {
                        parent[p] = true;
                    }
                }
                (0..self.names.len()).filter(|&v| !parent[v]).collect()
            }
            Queries::Named(names) => names
                .iter()
                .map(|n| self.variable(n))
                .collect::<Result<_, _>>()?,
            Queries::None => Vec::new(),
        })
    }

    /// Writes the program: the rules in topological order, then the
    /// observations `evidence` (a variable and a value index each), then
    /// the queries, each line ending in a newline. The rules are every
    /// variable's where `whole` holds, and else those of the variables
    /// queried and observed and of their ancestors; every row is checked.
    fn write(
        &self,
        out: &mut String,
        queries: &Queries,
        evidence: &[(usize, usize)],
        whole: bool,
    ) -> Result<(), String> {
        let tables = self.tables()?;
        let atoms = self.atoms()?;
        let queried = self.queried(&tables, queries)?;
        let mut written = vec![whole; self.names.len()];
        let mut stack: Vec<usize> = queried
            .iter()
            .copied()
            .chain(evidence.iter().map(|&(v, _)| v))
            .collect();
        while let Some(v) = stack.pop() {
            if !std::mem::replace(&mut written[v], true) {
                stack.extend(&tables[v].parents);
            }
        }
        let start = out.len();
        let (mut row, mut head) = (Vec::new(), String::new());
        for v in self.topological(&tables)? {
            let t = tables[v];
            let (k, m) = (self.values[v].len(), t.parents.len());
            // The last row's numbers: a row as the last one has its head.
            let mut last = None;
            for (r, probs) in t.probs.chunks(k).enumerate() {
                let key = &t.keys[r * m..(r + 1) * m];
                if last != Some(probs) {
                    last = Some(probs);
                    row.clear();
                    row.extend_from_slice(probs);
                    let distribution = rows::normalized(&mut row).map_err(|e| {
                        let at: Vec<&str> = key
                            .iter()
                            .zip(&t.parents)
                            .map(|(&u, &p)| self.values[p][u as usize].as_str())
                            .collect();
                        format!("{} given ({}): {e}", self.names[v], at.join(", "))
                    })?;
                    head.clear();
                    if !written[v] {
                        continue;
                    }
                    let heads: Vec<(f64, usize)> = row
                        .iter()
                        .enumerate()
                        .filter(|(_, p)| **p > 0.0)
                        .map(|(u, &p)| (p, u))
                        .collect();
                    match heads[..] {
                        // No value under this row: no rule.
                        [] => {}
                        // The one value of a distribution is certain; a
                        // lone value of a row short of one, or of a
                        // factor's, keeps its number.
                        [(_, u)] if distribution => head.push_str(&atoms[v][u]),
                        _ => {
                            for (j, &(p, u)) in heads.iter().enumerate() {
                                if j > 0 {
                                    head.push_str("; ");
                                }
                                crate::syntax::write_float(&mut head, p)
                                    .expect("a String takes any text");
                                head.push_str("::");
                                head.push_str(&atoms[v][u]);
                            }
                        }
                    }
                }
                if head.is_empty() {
                    continue;
                }
                out.push_str(&head);
                for (j, (&u, &p)) in key.iter().zip(&t.parents).enumerate() {
                    out.push_str(if j == 0 { " :- " } else { ", " });
                    out.push_str(&atoms[p][u as usize]);
                }
                out.push_str(".\n");
            }
        }
        let mut observed = vec![false; self.names.len()];
        for &(v, u) in evidence {
            observed[v] = true;
            writeln!(out, "evidence({}).", atoms[v][u]).expect("a String takes any text");
        }
        if *queries != Queries::None {
            let queried: Vec<usize> = queried.into_iter().filter(|&v| !observed[v]).collect();
            if queried.is_empty() {
                return Err("every queried variable is observed, nothing is left to query".into());
            }
            for v in queried {
                for atom in &atoms[v] {
                    writeln!(out, "query({atom}).").expect("a String takes any text");
                }
            }
        }
        if out.len() == start {
            out.push('\n');
        }
        Ok(())
    }

    /// The atom `name(value)` of each value of each variable, by
    /// [`ident`]; an error where two variables, or two values of one,
    /// write alike.
    fn atoms(&self) -> Result<Vec<Vec<String>>, String> {
        let mut seen: HashMap<String, usize> = HashMap::with_capacity(self.names.len());
        let mut atoms = Vec::with_capacity(self.names.len());
        for (v, name) in self.names.iter().enumerate() {
            let n = ident(name);
            if let Some(&w) = seen.get(&n) {
                return Err(format!("name clash: {name} and {} -> {n}", self.names[w]));
            }
            let mut values: Vec<String> = Vec::with_capacity(self.values[v].len());
            for u in &self.values[v] {
                let atom = format!("{n}({})", ident(u));
                if values.contains(&atom) {
                    return Err(format!("value clash in {name}: {:?}", self.values[v]));
                }
                values.push(atom);
            }
            seen.insert(n, v);
            atoms.push(values);
        }
        Ok(atoms)
    }
}

/// Each variable of `0..n` after its parents, depth first from each
/// variable in turn, with the parents in `parents_of(v)`'s order, and a
/// variable that is its own ancestor, where the parent relation has a
/// cycle. A stack, not recursion: a chain of ancestors can be as long as
/// the network.
pub(super) fn parent_postorder<'a>(
    n: usize,
    parents_of: impl Fn(usize) -> &'a [usize],
) -> (Vec<usize>, Option<usize>) {
    let mut state = vec![0u8; n]; // 0 unseen, 1 on the path, 2 done
    let mut cycle = None;
    let mut out = Vec::with_capacity(n);
    for root in 0..n {
        if state[root] != 0 {
            continue;
        }
        state[root] = 1;
        let mut stack = vec![(root, 0usize)];
        while let Some((v, next)) = stack.last_mut() {
            let parents = parents_of(*v);
            if *next == parents.len() {
                state[*v] = 2;
                out.push(*v);
                stack.pop();
                continue;
            }
            let p = parents[*next];
            *next += 1;
            match state[p] {
                0 => {
                    state[p] = 1;
                    stack.push((p, 0));
                }
                1 => cycle = cycle.or(Some(p)),
                _ => {}
            }
        }
    }
    (out, cycle)
}

/// A name as the program writes it: lowercased, every character but
/// `a-z`, `0-9` and `_` written `_`, and `v_` before a name that does not
/// start with a letter.
fn ident(s: &str) -> String {
    let t: String = s
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if t.starts_with(|c: char| c.is_ascii_lowercase()) {
        t
    } else {
        format!("v_{t}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_lowercased_and_its_other_characters_underscores() {
        assert_eq!(ident("Smoker"), "smoker");
        assert_eq!(ident("<12%"), "v__12_");
        assert_eq!(ident("0"), "v_0");
        assert_eq!(ident("_a"), "v__a");
        assert_eq!(ident("x-ray Ä"), "x_ray__");
        assert_eq!(ident(""), "v_");
    }

    #[test]
    fn a_format_and_its_evidence_go_by_extension() {
        assert_eq!(Format::of_path("a/b.net"), Some(Format::Hugin));
        assert_eq!(Format::of_path("b.hugin"), Some(Format::Hugin));
        assert_eq!(Format::of_path("b.bif"), Some(Format::Bif));
        assert_eq!(Format::of_path("b.xdsl"), Some(Format::Xdsl));
        assert_eq!(Format::of_path("b.uai"), Some(Format::Uai));
        assert_eq!(Format::of_path("b.pl"), None);
        assert_eq!(Format::of_path("b.net.gz"), None);
        assert!(Evidence::of_path("e.txt", b"").is_err());
        assert_eq!(
            "a,B".parse(),
            Ok(Queries::Named(vec!["a".into(), "B".into()]))
        );
    }
}
