//! `abp --search TEXT [FOLDER]`: prints what a search finds, one result on a line.

use std::ffi::OsString;
use std::io::{BufWriter, Write, stdout};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::matcher::Query;
use super::run::{Kinds, Limits, Tally, Which, run as search};
use super::{left_out, sum};

/// A single file with more results than this is cut, as they wait in memory until it is done.
const MOST: usize = 200_000;
const USAGE: &str =
    "abp --search [--case] [--words] [--regex] [--only LIST] [--kind text|documents|tables|archives] [--hidden] [--ignored] TEXT [FOLDER]";

/// Returns 0 when something was found, 1 when nothing was, and 2 when it could not search, as `grep` does.
pub fn run(args: &[OsString]) -> i32 {
    match searched(args) {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(why) => {
            eprintln!("abp: {why}");
            2
        }
    }
}

fn read(args: &[OsString]) -> Result<(Query, Which, PathBuf), String> {
    let (mut query, mut which, mut rest) = (Query::default(), Which::default(), Vec::new());
    let mut args = args.iter();
    while let Some(a) = args.next() {
        let mut value = || args.next().map(|v| v.to_string_lossy().into_owned()).ok_or(format!("{} needs a value", a.to_string_lossy()));
        match &*a.to_string_lossy() {
            "--case" => query.case = true,
            "--words" => query.words = true,
            "--regex" => query.regex = true,
            "--hidden" => which.hidden = true,
            "--ignored" => which.ignored = true,
            "--only" => which.only = value()?,
            "--kind" => {
                which.kinds = match &*value()? {
                    "text" => Kinds::Text,
                    "documents" => Kinds::Documents,
                    "tables" => Kinds::Tables,
                    "archives" => Kinds::Archives,
                    other => return Err(format!("{other} is not a kind of file. {USAGE}")),
                }
            }
            "--" => rest.extend(args.by_ref()),
            a if a.starts_with("--") => return Err(format!("{a} is not known. {USAGE}")),
            _ => rest.push(a),
        }
    }
    let (text, folder) = match rest[..] {
        [text] => (text, Path::new("")),
        [text, folder] => (text, Path::new(folder)),
        _ => return Err(USAGE.into()),
    };
    query.text = text.to_string_lossy().into_owned();
    if query.text.is_empty() { Err(USAGE.into()) } else { Ok((query, which, folder.to_owned())) }
}

fn searched(args: &[OsString]) -> Result<bool, String> {
    let (query, which, folder) = read(args)?;
    let given = if folder.as_os_str().is_empty() { Path::new(".") } else { &folder };
    let root = std::path::absolute(given).map_err(|e| e.to_string())?;
    let (tally, stop) = (Tally::default(), AtomicBool::new(false));
    let mut out = BufWriter::new(stdout().lock());
    search(&root, &query, &which, Limits { all: usize::MAX, file: MOST }, &tally, &stop, |group| {
        let print = |out: &mut dyn Write| {
            for r in &group {
                // Names can hold what does something in a terminal.
                let path: String = folder.join(r.path.strip_prefix(&root).unwrap_or(&r.path)).to_string_lossy().replace(char::is_control, "?");
                for hit in &r.hits {
                    writeln!(out, "{path}:{}: {}", hit.place.to_string().replace(char::is_control, " "), hit.text)?;
                }
            }
            out.flush()
        };
        // Whoever reads this has enough, as `head` does.
        if print(&mut out).is_err() {
            stop.store(true, Relaxed);
        }
    })?;
    eprintln!("{}", [sum(&tally), left_out(&tally)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(". "));
    Ok(tally.matches.load(Relaxed) > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_are_read() {
        let of = |a: &str| read(&a.split(' ').map(OsString::from).collect::<Vec<_>>());
        let (query, which, folder) = of("--regex --only rs --kind text a.b src").unwrap();
        assert!(query.regex && !query.case && query.text == "a.b");
        assert_eq!((which.kinds, &*which.only, folder), (Kinds::Text, "rs", "src".into()));
        assert_eq!(of("-- --case").unwrap().0.text, "--case");
        for bad in ["", "--only", "--what x", "a b c", "--kind x a"] {
            assert!(of(bad).is_err(), "{bad}");
        }
    }
}
