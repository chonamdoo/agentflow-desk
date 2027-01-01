//! The terminal picker (design §32.x `feat/1b-stack-apply`; R15 K-P7
//! "선택기"): a way to type a choice, never a rule of its own. It asks only
//! when stdin and stderr are both terminals and `CI` is not set; the caller
//! turns the chosen rows into the words of the typed command (`--select …`)
//! and goes the typed command's way. Everywhere else the caller keeps its
//! deterministic refusal.

use std::io::{BufRead, IsTerminal, Write};

/// Whether the picker may ask (a person at a terminal, not CI).
pub fn available() -> bool {
    std::io::stdin().is_terminal()
        && std::io::stderr().is_terminal()
        && std::env::var_os("CI").is_none_or(|v| v.is_empty())
}

/// The chosen row indexes (0-based, in the order typed) of one answer line:
/// numbers from 1, separated by spaces or commas, each at most once. An
/// empty line cancels.
pub fn parse(line: &str, count: usize) -> Result<Vec<usize>, String> {
    let mut out: Vec<usize> = Vec::new();
    for word in line
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|w| !w.is_empty())
    {
        let n: usize = word
            .parse()
            .ok()
            .filter(|n| (1..=count).contains(n) && word.bytes().all(|b| b.is_ascii_digit()))
            .ok_or_else(|| format!("{word:?} is not a number from 1 to {count}"))?;
        if out.contains(&(n - 1)) {
            return Err(format!("{n} is chosen twice"));
        }
        out.push(n - 1);
    }
    if out.is_empty() {
        return Err("nothing chosen".to_owned());
    }
    Ok(out)
}

/// Show `rows` under `title` on stderr and read one answer line from stdin.
/// `Err` is why nothing was chosen (cancelled, end of input, a bad answer).
pub fn choose(title: &str, rows: &[String]) -> Result<Vec<usize>, String> {
    let mut err = std::io::stderr().lock();
    let _ = writeln!(err, "{title}");
    for (i, row) in rows.iter().enumerate() {
        let _ = writeln!(err, "  {}) {row}", i + 1);
    }
    let _ = write!(err, "numbers (space or comma separated; empty cancels): ");
    let _ = err.flush();
    drop(err);
    let mut line = String::new();
    match std::io::stdin().lock().read_line(&mut line) {
        Ok(0) => Err("cancelled (end of input)".to_owned()),
        Ok(_) if line.trim().is_empty() => Err("cancelled".to_owned()),
        Ok(_) => parse(line.trim_end_matches(['\n', '\r']), rows.len()),
        Err(e) => Err(format!("cannot read the answer: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_numbers_once_each() {
        assert_eq!(parse("2", 3), Ok(vec![1]));
        assert_eq!(parse("3, 1", 3), Ok(vec![2, 0]));
        assert_eq!(parse(" 1 2 ", 2), Ok(vec![0, 1]));
        for bad in ["", "0", "4", "1 1", "x", "+1", "1.0", "-1"] {
            assert!(parse(bad, 3).is_err(), "{bad:?}");
        }
    }
}
