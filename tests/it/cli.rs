//! The command line: the answer lines, `--precision`, `--ground`,
//! `--evidence-probability`, the option errors, which exit with status 2
//! before the program is read, the walk through `examples/alarm.pl` in
//! docs/design.md, and a reader that closes stdout early.
use std::process::{Command, Output};

fn tddlog(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tddlog"))
        .args(args)
        .output()
        .unwrap()
}

fn stdout(out: &Output) -> &str {
    std::str::from_utf8(&out.stdout).unwrap()
}

fn assert_exit(args: &[&str], code: i32, message: &str) {
    let out = tddlog(args);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(code), "{args:?}: {stderr}");
    assert!(stderr.contains(message), "{args:?}: {stderr}");
    assert!(out.stdout.is_empty(), "{args:?}");
}

#[test]
fn one_tab_separated_line_per_query_in_query_order() {
    // ProbLog 2.3 prints burglary 0.35714286, earthquake 0.71428571 and
    // calls(mary) 0.4 (tests/it/examples.rs).
    let out = tddlog(&["examples/alarm.pl"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        stdout(&out),
        "burglary:\t0.357143\nearthquake:\t0.714286\ncalls(mary):\t0.400000\n"
    );
    let out = tddlog(&[
        "--precision",
        "2",
        "--vtree",
        "dynamic",
        "examples/alarm.pl",
    ]);
    assert_eq!(
        stdout(&out),
        "burglary:\t0.36\nearthquake:\t0.71\ncalls(mary):\t0.40\n"
    );
}

#[test]
fn a_query_stated_twice_is_answered_once() {
    // ProbLog 2.3 prints `a: 1` once for the first, and a(1) and a(2) once
    // each for the second, whose second query matches a(1) again.
    let dir = env!("CARGO_TARGET_TMPDIR");
    for (name, program, answers) in [
        (
            "cli_query_twice.pl",
            "0.3::a. query(a). query(a). evidence(a,true).\n",
            "a:\t1.000000\n",
        ),
        (
            "cli_query_pattern.pl",
            "0.3::a(1). 0.4::a(2). query(a(_)). query(a(1)).\n",
            "a(1):\t0.300000\na(2):\t0.400000\n",
        ),
    ] {
        let path = format!("{dir}/{name}");
        std::fs::write(&path, program).unwrap();
        let out = tddlog(&[&path]);
        assert_eq!(stdout(&out), answers, "{program}");
    }
}

#[test]
fn an_answer_under_1e_4_is_written_in_scientific_notation() {
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli_small_answers.pl");
    std::fs::write(
        &path,
        "0.0002::a.\n0.000012::b.\n0.0000000000000057406952::c.\nquery(a).\nquery(b).\nquery(c).\n",
    )
    .unwrap();
    let path = path.to_str().unwrap();
    let out = tddlog(&[path]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        stdout(&out),
        "a:\t0.000200\nb:\t1.200000e-5\nc:\t5.740695e-15\n"
    );
    // At 17 digits a fixed 5.7e-15 would show three significant digits.
    let out = tddlog(&["--precision", "17", path]);
    let lines: Vec<&str> = stdout(&out).lines().collect();
    assert_eq!(lines[0], "a:\t0.00020000000000000");
    for (line, want) in lines[1..].iter().zip([1.2e-5, 5.7406952e-15]) {
        let text = line.split('\t').nth(1).unwrap();
        let (mantissa, _) = text.split_once('e').expect(line);
        assert_eq!(mantissa.len(), "1.".len() + 17, "{line}");
        assert!(
            (text.parse::<f64>().unwrap() - want).abs() < 1e-12 * want,
            "{line}"
        );
    }
}

#[test]
fn every_strategy_the_usage_names_gives_the_same_lines() {
    // Not alarm.pl: its evidence fixes `alarm` (src/ground/finish/condition.rs),
    // and then no atom is read through an indicator, which `families`
    // refuses.
    let plain = tddlog(&["examples/query_beside_evidence.pl"]);
    for strategy in [
        "auto",
        "td",
        "closed",
        "families",
        "families:0",
        "dynamic",
        "dynamic:minfill",
        "program",
        "program:fanin",
    ] {
        let out = tddlog(&["--vtree", strategy, "examples/query_beside_evidence.pl"]);
        assert!(
            out.status.success(),
            "{strategy}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(stdout(&out), stdout(&plain), "{strategy}");
    }
}

#[test]
fn stats_write_to_stderr_alone() {
    let plain = tddlog(&["examples/alarm.pl"]);
    let all = tddlog(&["--stats", "examples/alarm.pl"]);
    assert!(all.status.success());
    assert_eq!(stdout(&all), stdout(&plain));
    let stderr = String::from_utf8(all.stderr).unwrap();
    // Reading and parsing are timed apart from grounding.
    let size = std::fs::metadata("examples/alarm.pl").unwrap().len();
    assert!(
        stderr
            .lines()
            .any(|l| l.starts_with(&format!("read: {size} bytes, file ")) && l.ends_with('s')),
        "{stderr}"
    );
    assert!(
        stderr.lines().any(|l| l.starts_with("ground: ")),
        "{stderr}"
    );
    assert!(stderr.lines().any(|l| l.starts_with("trial: ")), "{stderr}");
    // The indicators' rewrite has seconds of its own, apart from what auto
    // discards.
    assert!(
        stderr
            .lines()
            .any(|l| l.starts_with("indicators: ") && l.ends_with('s')),
        "{stderr}"
    );
}

#[test]
fn ground_prints_the_ground_program_a_strategy_compiles() {
    let out = tddlog(&["--ground", "examples/dice_murder.pl"]);
    assert!(out.status.success());
    assert!(
        stdout(&out).lines().any(|l| l.starts_with("query(")),
        "{}",
        stdout(&out)
    );
    assert!(!stdout(&out).contains("'$v'"));
    // query_beside_evidence reads atoms another component reads: each
    // reader reads a copy, `'$v'(atom, reader)`, a fact of probability 0.5,
    // and the link `'$d'(atom, reader)` that ties it to the atom is
    // observed true. dice_murder's evidence fixes the atoms it read
    // (src/ground/finish/condition.rs).
    let out = tddlog(&[
        "--ground",
        "--vtree",
        "families",
        "examples/query_beside_evidence.pl",
    ]);
    assert!(out.status.success());
    let printed = stdout(&out);
    assert!(
        printed.lines().any(|l| l.starts_with("0.5::'$v'(")),
        "{printed}"
    );
    assert!(
        printed
            .lines()
            .any(|l| l.starts_with("evidence('$d'(") && l.ends_with(",true).")),
        "{printed}"
    );
    // A strategy compiles linear recursion written without recursion
    // (src/ground/layout/eliminate.rs), its order printed as a comment and its
    // labels named for what they mean: `'$via'(I,J,K)`, `J` following from
    // `I` through the first `K` atoms of the order, `I` an atom of the
    // component or `true`; auto chooses its trials from the program as
    // grounded, which `--ground` prints.
    let out = tddlog(&["--ground", "--vtree", "td", "examples/cycle_graph.pl"]);
    assert!(out.status.success());
    let printed = stdout(&out);
    let order: Vec<&str> = printed
        .lines()
        .filter_map(|l| l.strip_prefix("% eliminated in this order: "))
        .flat_map(|l| l.split(' '))
        .collect();
    assert_eq!(order.len(), 6, "{printed}");
    assert!(order.iter().all(|a| a.starts_with("path(1,")), "{printed}");
    let labels: Vec<&str> = printed
        .lines()
        .filter_map(|l| l.strip_prefix("'$via'(")?.split_once(") :- "))
        .map(|(args, _)| args)
        .collect();
    assert!(!labels.is_empty(), "{printed}");
    for args in labels {
        // `path(1,X),path(1,Y),K` or `true,path(1,Y),K`
        let (from, rest) = match args.strip_prefix("true,") {
            Some(rest) => ("true", rest),
            None => args.split_at(args.find("),").expect("two atoms") + 1),
        };
        let rest = rest.trim_start_matches(',');
        let (to, k) = rest.rsplit_once(',').expect("an atom and a count");
        let k: usize = k.parse().expect("a count");
        assert!(from == "true" || order.contains(&from), "{args}");
        assert!(order.contains(&to), "{args}");
        // Named before either of its atoms goes, after the first K.
        for a in [from, to] {
            assert!(!order[..k].contains(&a), "{args}");
        }
    }
    let out = tddlog(&["--ground", "examples/cycle_graph.pl"]);
    assert!(out.status.success());
    assert!(!stdout(&out).contains("'$via'("), "{}", stdout(&out));
    assert!(!stdout(&out).contains("% eliminated"), "{}", stdout(&out));
    // With `--evidence-probability` the program `P(e)` is computed on:
    // detach.pl's observations that no query depends on are kept, and
    // with `--no-queries` the queries are left out.
    let observations = |args: &[&str]| {
        let out = tddlog(args);
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let printed = stdout(&out);
        (
            printed
                .lines()
                .filter(|l| l.starts_with("evidence("))
                .count(),
            printed.lines().filter(|l| l.starts_with("query(")).count(),
        )
    };
    let (dropped, queries) = observations(&["--ground", "tests/regress/detach.pl"]);
    let (kept, asked) = observations(&[
        "--ground",
        "--evidence-probability",
        "tests/regress/detach.pl",
    ]);
    assert!(
        kept > dropped && asked == queries && queries > 0,
        "{kept} against {dropped}"
    );
    assert_eq!(
        observations(&[
            "--ground",
            "--evidence-probability",
            "--no-queries",
            "tests/regress/detach.pl"
        ])
        .1,
        0
    );
}

/// `--layout` prints a vtree with a leaf for each fact of the program
/// `--ground` prints under the same strategy, and a `v` line naming each of
/// those facts once; `auto` lays out a vtree per trial and is refused.
#[test]
fn layout_prints_a_vtree_over_the_facts_ground_prints() {
    let file = "examples/smokers.pl";
    let mut built = Vec::new();
    for kind in [
        "td",
        "closed",
        "families",
        "families:0",
        "dynamic",
        "program",
        "program:fanin",
        "decision",
    ] {
        let out = tddlog(&["--layout", "--vtree", kind, file]);
        if !out.status.success() {
            continue;
        }
        built.push(kind);
        let text = stdout(&out);
        let ground = tddlog(&["--ground", "--vtree", kind, file]);
        assert!(ground.status.success(), "{kind}");
        let mut facts: Vec<&str> = stdout(&ground)
            .lines()
            .filter(|l| !l.starts_with('%') && !l.contains(":-"))
            .filter_map(|l| l.split_once("::")?.1.strip_suffix('.'))
            .collect();
        facts.sort_unstable();
        let vtree: String = text
            .lines()
            .filter(|l| !l.starts_with("v "))
            .map(|l| l.to_string() + "\n")
            .collect();
        let vtree = tididi::vtree::Vtree::from_text(&vtree).unwrap();
        assert_eq!(vtree.num_leaves() as usize, facts.len(), "{kind}: {text}");
        let mut named: Vec<&str> = text
            .lines()
            .filter_map(|l| l.strip_prefix("v "))
            .enumerate()
            .map(|(i, l)| {
                let (var, atom) = l.split_once(' ').unwrap();
                assert_eq!(var.parse::<usize>().unwrap(), i + 1, "{kind}: {l}");
                atom
            })
            .collect();
        named.sort_unstable();
        assert_eq!(named, facts, "{kind}");
    }
    for kind in ["td", "closed", "dynamic", "program", "program:fanin"] {
        assert!(built.contains(&kind), "{kind} lays out smokers");
    }
    assert_exit(&["--layout", "--vtree", "auto", file], 2, "--layout");
    assert_exit(&["--layout", file], 2, "--layout");
    let source = std::fs::read_to_string(file).unwrap();
    assert!(matches!(
        tddlog::layout(&source, &tddlog::Options::default()),
        Err(tddlog::Error::Options(_))
    ));
}

#[test]
fn options_that_ask_for_nothing_fail() {
    // Without the queries P(e) is all there is to answer.
    for args in [
        &["--no-queries", "examples/alarm.pl"][..],
        &["--ground", "--no-queries", "examples/alarm.pl"],
    ] {
        assert_exit(args, 2, "nothing to answer");
    }
}

#[test]
fn evidence_probability_prints_one_line_after_the_answers() {
    // P(e) by ProbLog: 0.12 for condition_bn, 0.3075 for detach.pl, whose
    // detached parts it counts; smokers has no evidence
    // (tests/it/evidence_probability.rs). The query lines are the ones
    // printed without the option.
    for (file, line) in [
        (
            "tests/regress/condition_bn.pl",
            "P(e):\t1.200000e-1\tlog10 -0.920819",
        ),
        (
            "tests/regress/detach.pl",
            "P(e):\t3.075000e-1\tlog10 -0.512155",
        ),
        ("examples/smokers.pl", "P(e):\t1.000000e0\tlog10 0.000000"),
    ] {
        let plain = tddlog(&[file]);
        let out = tddlog(&["--evidence-probability", file]);
        assert!(
            out.status.success(),
            "{file}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            stdout(&out),
            format!("{}{line}\n", stdout(&plain)),
            "{file}"
        );
    }
    let out = tddlog(&[
        "--evidence-probability",
        "--precision",
        "3",
        "--vtree",
        "dynamic",
        "tests/regress/condition_bn.pl",
    ]);
    assert!(
        stdout(&out).ends_with("\nP(e):\t1.200e-1\tlog10 -0.921\n"),
        "{}",
        stdout(&out)
    );
    for file in [
        "tests/regress/condition_inconsistent.pl",
        "tests/regress/false_observation.pl",
    ] {
        let out = tddlog(&["--evidence-probability", file]);
        assert_eq!(
            stdout(&out),
            "evidence is inconsistent: probability zero\nP(e):\t0.000000e0\tlog10 -inf\n",
            "{file}"
        );
    }
    // 2^-1100, under the least float, is read off its logarithm.
    let path =
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("evidence_probability_1100.pl");
    let facts: String = (0..1100)
        .map(|i| format!("0.5::a{i}.\nevidence(a{i}).\n"))
        .collect();
    std::fs::write(&path, facts + "query(a0).\n").unwrap();
    let out = tddlog(&["--evidence-probability", path.to_str().unwrap()]);
    assert_eq!(
        stdout(&out),
        "a0:\t1.000000\nP(e):\t7.362152e-332\tlog10 -331.132995\n"
    );
}

#[test]
fn no_queries_prints_the_evidence_probability_alone() {
    // The P(e) line the queries' run prints, and nothing before it
    // (tests/it/evidence_probability.rs checks the program ground for its
    // evidence alone).
    for file in [
        "tests/regress/condition_bn.pl",
        "examples/alarm.pl",
        "examples/smokers.pl",
        "tests/regress/condition_inconsistent.pl",
    ] {
        let with = tddlog(&["--evidence-probability", file]);
        let line = stdout(&with).lines().last().unwrap().to_string();
        let out = tddlog(&["--evidence-probability", "--no-queries", file]);
        assert!(
            out.status.success(),
            "{file}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let inconsistent = if file.ends_with("inconsistent.pl") {
            "evidence is inconsistent: probability zero\n"
        } else {
            ""
        };
        assert_eq!(stdout(&out), format!("{inconsistent}{line}\n"), "{file}");
    }
    let out = tddlog(&[
        "--no-queries",
        "--evidence-probability",
        "examples/alarm.pl",
    ]);
    assert_eq!(stdout(&out), "P(e):\t1.960000e-1\tlog10 -0.707744\n");
}

#[test]
fn help_prints_the_options_to_stdout() {
    let out = tddlog(&["--help"]);
    assert!(out.status.success());
    assert!(stdout(&out).starts_with("usage: tddlog"));
}

#[test]
fn version_prints_the_crate_version() {
    let out = tddlog(&["--version"]);
    assert!(out.status.success());
    assert_eq!(
        stdout(&out),
        format!("tddlog {}\n", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn bad_and_inert_options_exit_with_status_two() {
    let cases: &[(&[&str], &str)] = &[
        (&[], "usage"),
        (&["--vtree"], "--vtree needs a value"),
        (&["--precision"], "--precision needs a value"),
        (&["--precision", "x", "examples/alarm.pl"], "bad precision"),
        (
            &["--bogus", "examples/alarm.pl"],
            "unknown option `--bogus`",
        ),
        // The values after the file are the program's arguments.
        (
            &["examples/alarm.pl", "examples/dice.pl"],
            "argument 1, `examples/dice.pl`, is not a term",
        ),
        (
            &["examples/alarm.pl", "-3"],
            "argument 1, `-3`, is given, and the program has no `$1`",
        ),
        (
            &["examples/chain.pl", "10", "0.9", "4", "x"],
            "argument 4, `x`, is given, and the program has no `$4`",
        ),
        (
            &["examples/chain.pl", "10", "0.9", "f("],
            "argument 3, `f(`, is not a term: unexpected end of input",
        ),
        (
            &["tests/dice/walk.dice", "3"],
            "argument 1, `3`, is given, and the program has no `$1`",
        ),
        (
            &["tests/dice/steps.dice", "0.5"],
            "argument 1, `0.5`, is not a natural number, which is all a Dice program's places hold",
        ),
        (
            &["tests/networks/asia.net", "3"],
            "arguments ($1, $2, ...) are for a ProbLog program, an LPAD or a Dice program, and the input is hugin",
        ),
        (
            &["--vtree", "closed", "--vtree", "td", "examples/alarm.pl"],
            "--vtree is given twice",
        ),
        (
            &["--precision", "3", "--precision", "4", "examples/alarm.pl"],
            "--precision is given twice",
        ),
        (
            &["--ground", "--stats", "examples/alarm.pl"],
            "so --stats would do nothing",
        ),
        (
            &["--vtree", "nope", "examples/alarm.pl"],
            "unknown vtree strategy `nope`",
        ),
        (
            &["--ground", "--precision", "3", "examples/alarm.pl"],
            "so --precision would do nothing",
        ),
        (
            &[
                "--evidence-probability",
                "--evidence-probability",
                "examples/alarm.pl",
            ],
            "--evidence-probability is given twice",
        ),
        (
            &["--ground", "--ground", "examples/alarm.pl"],
            "--ground is given twice",
        ),
        (
            &["--stats", "--stats", "examples/alarm.pl"],
            "--stats is given twice",
        ),
        (
            &[
                "--no-queries",
                "--no-queries",
                "--evidence-probability",
                "examples/alarm.pl",
            ],
            "--no-queries is given twice",
        ),
        (&["no/such/file.pl"], "cannot read no/such/file.pl"),
        (
            &["--layout", "--vtree", "td", "--ground", "examples/alarm.pl"],
            "--layout prints the vtree and stops, so --ground would do nothing",
        ),
        (
            &["--layout", "--vtree", "td", "--stats", "examples/alarm.pl"],
            "so --stats would do nothing",
        ),
    ];
    for (args, message) in cases {
        assert_exit(args, 2, message);
    }
}

/// A program run with arguments prints, byte for byte, what the program
/// with the values written in its places prints, and `--program` prints
/// that program: a size, a probability, a query and an observation, under
/// both values of the observation. A walk of six steps, each up with
/// probability 0.3, is at height 2 when two steps are up: given that the
/// first is up, one of the other five, 5 * 0.3 * 0.7^4 = 0.36015; given
/// that it is not, two of them, 10 * 0.3^2 * 0.7^3 = 0.3087.
#[test]
fn arguments_take_their_places_as_the_values_written_in() {
    let program = "\
% A walk of $1 steps, each up with probability $2: '$1' is quoted.
$2::up(T) :- between(1, $1, T).
at(0, 0).
at(T, X) :- between(1, $1, T), S is T - 1, at(S, Y), up(T), X is Y + 1.
at(T, X) :- between(1, $1, T), S is T - 1, at(S, X), \\+up(T).
evidence(up($4), $5).
query(at($1, $3)).
query(a('$1')).
a('$1').
";
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let path = dir.join("cli_arguments.pl");
    std::fs::write(&path, program).unwrap();
    for (observed, expected) in [("true", "0.360150"), ("false", "0.308700")] {
        let values = ["6", "0.3", "2", "1", observed];
        let mut written = String::new();
        for (k, line) in program.lines().enumerate() {
            let mut line = line.to_string();
            if k > 0 {
                for (n, value) in values.iter().enumerate().rev() {
                    line = line.replace(&format!("${}", n + 1), value);
                }
                line = line.replace("'6'", "'$1'");
            }
            written += &line;
            written.push('\n');
        }
        let written_path = dir.join(format!("cli_arguments_{observed}.pl"));
        std::fs::write(&written_path, &written).unwrap();
        let mut args = vec![path.to_str().unwrap()];
        args.extend(values);
        let out = tddlog(&args);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            stdout(&out),
            format!("at(6,2):\t{expected}\na('$1'):\t1.000000\n")
        );
        assert_eq!(out.stdout, tddlog(&[written_path.to_str().unwrap()]).stdout);
        let mut printed = vec!["--program"];
        printed.extend(&args);
        assert_eq!(stdout(&tddlog(&printed)), written);
    }
    // A place without an argument is the program's error, on its line.
    for args in [&[][..], &["6"]] {
        let mut all = vec![path.to_str().unwrap()];
        all.extend(args);
        assert_exit(&all, 1, "line 2: `$2` has no argument");
    }
}

/// A Dice program's count as its argument: tests/dice/steps.dice is the
/// walk of walk.dice with `$1` for its count, and its one program
/// (steps.pl) holds the place in the count's fact and in the reads of the
/// state after the loop. With the argument 10
/// it is the program walk.dice is read as, and answers as walk.dice does.
#[test]
fn a_dice_programs_count_takes_its_argument() {
    let file = |name: &str| std::fs::read_to_string(format!("tests/dice/{name}")).unwrap();
    assert_eq!(
        stdout(&tddlog(&["--program", "tests/dice/steps.dice"])),
        file("steps.pl")
    );
    assert_eq!(
        stdout(&tddlog(&["--program", "tests/dice/steps.dice", "10"])),
        file("walk.pl")
    );
    let out = tddlog(&["tests/dice/steps.dice", "10"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.stdout, tddlog(&["tests/dice/walk.dice"]).stdout);
    assert_exit(&["tests/dice/steps.dice"], 1, "`$1` has no argument");
}

#[test]
fn the_design_pages_walk_through_alarm_matches_the_binary() {
    // docs/design.md, "How a program is answered", prints the ground
    // program of examples/alarm.pl and says which trial answers it.
    let page = std::fs::read_to_string("docs/design.md").unwrap();
    let command = "$ tddlog --ground examples/alarm.pl";
    let start = page.find(command).expect("the page shows the command") + command.len();
    let end = start + page[start..].find("```").expect("the block closes");
    let shown: String = page[start..end]
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| format!("{line}\n"))
        .collect();
    let out = tddlog(&["--ground", "examples/alarm.pl"]);
    assert!(out.status.success());
    assert_eq!(stdout(&out), shown);

    let out = tddlog(&["--stats", "--evidence-probability", "examples/alarm.pl"]);
    let stats = String::from_utf8_lossy(&out.stderr);
    assert!(stats.contains("vtree td (from auto: 1 attempts"), "{stats}");
    assert!(stdout(&out).starts_with("burglary:\t0.357143\n"));
    assert!(
        stdout(&out).contains("P(e):\t1.960000e-1\t"),
        "{}",
        stdout(&out)
    );
}

#[cfg(unix)]
#[test]
fn a_reader_that_stops_after_one_line_ends_the_run_without_a_panic() {
    // `tddlog ... | head -1`: the reader closes the pipe after one line, and
    // the binary ends as other Unix tools do, by SIGPIPE, with nothing on
    // stderr. Each output is several times a pipe's buffer (64 KiB) and the
    // reader's (8 KiB), so the binary must still write after the reader has
    // gone. The second run of each blocks SIGPIPE in the binary, so a write
    // gets the error alone, as macOS returned it to a large write: the
    // binary ends then with status 1, again with nothing on stderr.
    use std::io::{BufRead, BufReader};
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::process::Stdio;
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli_closed_stdout.pl");
    let atom = "an_atom_with_a_long_name_so_that_each_line_of_output_is_long";
    let program: String = (0..20_000)
        .map(|i| format!("0.5::{atom}({i}).\nquery({atom}({i})).\n"))
        .collect();
    std::fs::write(&path, program).unwrap();
    let path = path.to_str().unwrap();
    for args in [&[][..], &["--ground"], &["--cnf"]] {
        for blocked in [false, true] {
            let mut command = Command::new(env!("CARGO_BIN_EXE_tddlog"));
            command
                .args(args)
                .arg(path)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            if blocked {
                // SAFETY: sigemptyset, sigaddset and sigprocmask are
                // async-signal-safe and allocate nothing.
                unsafe {
                    command.pre_exec(|| {
                        let mut set: libc::sigset_t = std::mem::zeroed();
                        libc::sigemptyset(&mut set);
                        libc::sigaddset(&mut set, libc::SIGPIPE);
                        if libc::sigprocmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) != 0 {
                            return Err(std::io::Error::last_os_error());
                        }
                        Ok(())
                    });
                }
            }
            let mut child = command.spawn().unwrap();
            let mut reader = BufReader::new(child.stdout.take().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(!line.is_empty(), "{args:?}");
            drop(reader);
            let out = child.wait_with_output().unwrap();
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(stderr.is_empty(), "{args:?} {blocked}: {stderr}");
            if blocked {
                assert_eq!(out.status.code(), Some(1), "{args:?}: {:?}", out.status);
            } else {
                assert_eq!(out.status.signal(), Some(13), "{args:?}: {:?}", out.status);
            }
        }
    }
}
