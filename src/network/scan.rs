//! The text conventions the Hugin and BIF readers share: white space and
//! word characters as Python's `re` and `str.split` take them.

pub(super) use crate::syntax::lpad::{space, word};

/// The fields of `s` between white space, as Python's `s.split()`.
pub(super) fn fields(s: &str) -> impl Iterator<Item = &str> {
    s.split(space).filter(|f| !f.is_empty())
}

/// `s` without white space at either end, as Python's `s.strip()`.
pub(super) fn strip(s: &str) -> &str {
    s.trim_matches(space)
}

/// The line, counted from 1, that the slice `part` of `text` starts on.
/// The readers' comment strippers keep every newline, so a line of the
/// stripped text is the file's.
pub(super) fn line_of(text: &str, part: &str) -> usize {
    let at = (part.as_ptr() as usize).saturating_sub(text.as_ptr() as usize);
    1 + text.as_bytes()[..at.min(text.len())]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
}

/// The index of the first character at or after `i` that is not white
/// space.
pub(super) fn skip_space(s: &str, i: usize) -> usize {
    s[i..].find(|c| !space(c)).map_or(s.len(), |k| i + k)
}

/// Where each occurrence of `word` in `s` from `from` on starts that a
/// regular expression starting `\bword` matches at: not preceded by a word
/// character when `bounded`.
pub(super) fn occurrences<'a>(
    s: &'a str,
    from: usize,
    word_: &'a str,
    bounded: bool,
) -> impl Iterator<Item = usize> + 'a {
    s[from..]
        .match_indices(word_)
        .map(move |(i, _)| from + i)
        .filter(move |&i| !bounded || !s[..i].chars().next_back().is_some_and(word))
}

/// The ways `(\S+)\s*\{` matches at `i` in `s`, in the order a
/// backtracking match tries them: the end of the name and the place of the
/// brace, first the whole run of non-space characters followed by a brace
/// after optional white space, then each shorter run that a brace inside
/// it ends, longest first.
pub(super) fn names_before_brace(s: &str, i: usize) -> Vec<(usize, usize)> {
    let run_end = s[i..].find(space).map_or(s.len(), |k| i + k);
    if run_end == i {
        return Vec::new();
    }
    let mut ways = Vec::new();
    let after = skip_space(s, run_end);
    if s[after..].starts_with('{') {
        ways.push((run_end, after));
    }
    for (k, _) in s[i..run_end].rmatch_indices('{') {
        if k > 0 {
            ways.push((i + k, i + k));
        }
    }
    ways
}

/// The head and body of each match of `word\s*\(([^)]*)\)\s*\{([^}]*)\}` in
/// `text`, in order (`\bword` when `bounded`), as Python's `re.finditer`
/// finds them.
pub(super) fn paren_blocks<'a>(
    text: &'a str,
    word: &'a str,
    bounded: bool,
) -> Vec<(&'a str, &'a str)> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(at) = occurrences(text, pos, word, bounded).next() {
        match paren_block(text, at + word.len()) {
            Some((head, body, end)) => {
                out.push((head, body));
                pos = end;
            }
            None => pos = at + 1,
        }
    }
    out
}

fn paren_block(text: &str, i: usize) -> Option<(&str, &str, usize)> {
    let i = skip_space(text, i);
    let rest = text[i..].strip_prefix('(')?;
    let close = rest.find(')')?;
    let j = skip_space(text, i + 1 + close + 1);
    let k = j + text[j..].strip_prefix('{').map(|_| 1)?;
    let end = k + text[k..].find('}')?;
    Some((&rest[..close], &text[k..end], end + 1))
}

/// The numbers of a Hugin table's data: each match of
/// `[-+]?(?:[0-9]+\.?[0-9]*|\.[0-9]+)(?:[eE][-+]?[0-9]+)?`, read as a
/// double.
pub(super) fn numbers(s: &str) -> Result<Vec<f64>, String> {
    let b = s.as_bytes();
    let digits = |mut i: usize| {
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        i
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let j = if b[i] == b'-' || b[i] == b'+' {
            i + 1
        } else {
            i
        };
        let mut end = None;
        if j < b.len() && b[j].is_ascii_digit() {
            let mut k = digits(j);
            if k < b.len() && b[k] == b'.' {
                k = digits(k + 1);
            }
            end = Some(k);
        } else if j + 1 < b.len() && b[j] == b'.' && b[j + 1].is_ascii_digit() {
            end = Some(digits(j + 1));
        }
        let Some(mut k) = end else {
            i += 1;
            continue;
        };
        if k < b.len() && (b[k] == b'e' || b[k] == b'E') {
            let e = if k + 1 < b.len() && (b[k + 1] == b'-' || b[k + 1] == b'+') {
                k + 2
            } else {
                k + 1
            };
            if e < b.len() && b[e].is_ascii_digit() {
                k = digits(e);
            }
        }
        out.push(probability(&s[start..k])?);
        i = k;
    }
    Ok(out)
}

/// A number of a table, as Python's `float` reads it.
pub(super) fn probability(s: &str) -> Result<f64, String> {
    s.parse().map_err(|_| format!("`{s}` is not a number"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_each_float_token() {
        assert_eq!(
            numbers("((0.5 .5\n1e-3), -2.5E+1 7. 1e x+3 1.2.3)").unwrap(),
            [0.5, 0.5, 1e-3, -25.0, 7.0, 1.0, 3.0, 1.2, 0.3]
        );
    }

    #[test]
    fn a_name_before_a_brace_is_the_longest_that_matches() {
        let s = "node a{b {";
        assert_eq!(names_before_brace(s, 5), [(8, 9), (6, 6)]);
        let s = "node a{b{c";
        assert_eq!(names_before_brace(s, 5), [(8, 8), (6, 6)]);
        assert_eq!(
            occurrences("node xnode _node\tnode", 0, "node", true).collect::<Vec<_>>(),
            [0, 17]
        );
    }
}
