//! A Smart Folder stores the search, never its results.
use std::fs::Metadata;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use super::{Kinds, Query, Which};

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Rules {
    /// Bytes. Zero means no bound.
    pub min: u64,
    pub max: u64,
    /// A rolling interval ending now, or all dates when zero.
    pub days: u32,
    pub created: bool,
    pub ocr: bool,
}

impl Rules {
    pub fn accepts(self, data: &Metadata, now: SystemTime) -> bool {
        if data.len() < self.min || (self.max != 0 && data.len() > self.max) {
            return false;
        }
        if self.days == 0 {
            return true;
        }
        let date = if self.created { data.created() } else { data.modified() };
        date.is_ok_and(|date| now.duration_since(date).is_ok_and(|age| age <= Duration::from_secs(u64::from(self.days) * 86_400)))
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct SmartFolder {
    pub name: String,
    pub root: PathBuf,
    pub(super) query: Query,
    pub(super) which: Which,
}

impl SmartFolder {
    pub fn print(&self) -> String {
        let (q, w) = (&self.query, &self.which);
        let r = w.rules.unwrap_or_default();
        rune_json::json!({
            "name": self.name.as_str(), "root": self.root.to_string_lossy().as_ref(),
            "text": q.text.as_str(), "case": q.case, "words": q.words, "regex": q.regex,
            "kind": w.kinds.key(), "only": w.only.as_str(), "hidden": w.hidden, "ignored": w.ignored,
            "min": r.min, "max": r.max, "days": r.days, "created": r.created, "ocr": r.ocr
        })
        .to_string()
    }

    pub fn parse(line: &str) -> Option<Self> {
        let v = rune_json::parse_owned(line).ok()?;
        let text = |key| v.get(key)?.as_str().map(str::to_owned);
        let flag = |key| v.get(key)?.as_bool();
        let number = |key| v.get(key)?.as_u64();
        let name = text("name")?;
        let root = PathBuf::from(text("root")?);
        let rules =
            Rules { min: number("min")?, max: number("max")?, days: number("days")?.try_into().ok()?, created: flag("created")?, ocr: flag("ocr")? };
        if name.trim().is_empty() || !root.is_absolute() || rules.max != 0 && rules.min > rules.max {
            return None;
        }
        let kind = text("kind")?;
        let kinds = Kinds::ALL.into_iter().find(|(k, _)| k.key() == kind)?.0;
        let which = Which { kinds, only: text("only")?, hidden: flag("hidden")?, ignored: flag("ignored")?, rules: Some(rules) };
        let query = Query { text: text("text")?, case: flag("case")?, words: flag("words")?, regex: flag("regex")? };
        Some(Self { name, root, query, which })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_rules_fit_on_one_line_and_round_trip() {
        let saved = SmartFolder {
            root: std::env::temp_dir(),
            name: "Receipts = \"2026\"".into(),
            query: Query { text: "one\ntwo".into(), regex: true, ..Default::default() },
            which: Which {
                kinds: Kinds::Documents,
                only: "pdf, !drafts".into(),
                hidden: true,
                ignored: false,
                rules: Some(Rules { min: 17, max: 1 << 32, days: 7, created: true, ocr: true }),
            },
        };
        let line = saved.print();
        assert_eq!(line.lines().count(), 1);
        assert_eq!(SmartFolder::parse(&line), Some(saved));
        assert!(SmartFolder::parse("{}").is_none());
    }
}
