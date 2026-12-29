//! A source file's lines, colours and matches.

use std::ops::Range;
use std::sync::Arc;

use rune_kit::syntax::{Paint, Syntax, SyntaxSession, lang_for_path};

/// Files by name that the kit has no colours for, or leaves as plain text.
const MORE: [(&str, &str); 48] = [
    (".bash_profile", "bash"),
    (".bashrc", "bash"),
    (".profile", "bash"),
    (".zshrc", "bash"),
    (".zprofile", "bash"),
    (".zshenv", "bash"),
    (".editorconfig", "ini"),
    (".gitconfig", "ini"),
    (".gitmodules", "ini"),
    (".npmrc", "ini"),
    (".env", "dotenv"),
    (".vimrc", "vim"),
    (".gitignore", "bash"),
    (".dockerignore", "bash"),
    ("brewfile", "ruby"),
    ("cargo.lock", "toml"),
    ("cmakelists.txt", "cmake"),
    ("containerfile", "dockerfile"),
    ("dockerfile", "dockerfile"),
    ("gemfile", "ruby"),
    ("gnumakefile", "makefile"),
    ("jenkinsfile", "groovy"),
    ("justfile", "justfile"),
    ("makefile", "makefile"),
    ("podfile", "ruby"),
    ("poetry.lock", "toml"),
    ("rakefile", "ruby"),
    ("uv.lock", "toml"),
    ("vagrantfile", "ruby"),
    ("yarn.lock", "yaml"),
    ("ini", "ini"),
    ("cfg", "ini"),
    ("conf", "ini"),
    ("properties", "properties"),
    ("blood", "rust"),
    ("plist", "xml"),
    ("command", "bash"),
    ("h", "cpp"),
    ("m", "objective-c"),
    ("metal", "cpp"),
    ("pl", "perl"),
    ("pm", "perl"),
    ("rst", "rst"),
    ("s", "asm"),
    ("xhtml", "html"),
    ("geojson", "json"),
    ("ipynb", "json"),
    ("webmanifest", "json"),
];

/// The language of a file, from its name.
pub fn language(name: &str) -> Option<&'static str> {
    let lower = name.to_lowercase();
    let ext = lower.rsplit_once('.').map_or("", |(stem, e)| if stem.is_empty() { "" } else { e });
    let more = |key: &str| MORE.iter().find(|m| m.0 == key).map(|m| m.1);
    let lang = if lower.starts_with("dockerfile.") {
        "dockerfile"
    } else if lower.starts_with(".env.") {
        "dotenv"
    } else {
        // `auto` is the kit's guess for any ending it doesn't know.
        more(&lower).or_else(|| more(ext)).or_else(|| lang_for_path(name).filter(|l| *l != "auto"))?
    };
    // Languages have several names, and the lexer knows the main one.
    Some(SyntaxSession::new(Some(lang), "").lang_name()).filter(|l| *l != "plain")
}

/// A language's name for people.
pub fn title(lang: &str, name: &str) -> String {
    let name = name.to_lowercase();
    let known = match lang {
        _ if name.ends_with(".blood") => "Blood",
        _ if name.ends_with("ignore") => "Ignore list",
        _ if name.ends_with(".h") => "C header",
        "applescript" => "AppleScript",
        "asm" => "Assembly",
        "bat" => "Batch",
        "cmake" => "CMake",
        "coffee" => "CoffeeScript",
        "common-lisp" => "Lisp",
        "cpp" => "C++",
        "csharp" => "C#",
        "docker" => "Dockerfile",
        "dotenv" => ".env",
        "fortran-free-form" | "fortran-fixed-form" => "Fortran",
        "fsharp" => "F#",
        "gdscript" => "GDScript",
        "graphql" => "GraphQL",
        "javascript" => "JavaScript",
        "just" => "Justfile",
        "latex" => "LaTeX",
        "make" => "Makefile",
        "matlab" => "MATLAB",
        "objective-c" => "Objective-C",
        "ocaml" => "OCaml",
        "powershell" => "PowerShell",
        "proto" => "Protocol Buffers",
        "rst" => "reStructuredText",
        "shellscript" => "Shell",
        "typescript" => "TypeScript",
        "vb" => "Visual Basic",
        "vhdl" => "VHDL",
        "viml" => "Vim script",
        "xml" if name.ends_with(".svg") => "SVG",
        "css" | "erb" | "glsl" | "hlsl" | "html" | "ini" | "json" | "json5" | "jsonl" | "jsx" | "mdx" | "php" | "scss" | "sql" | "toml" | "tsx"
        | "wgsl" | "xml" | "yaml" => return lang.to_uppercase(),
        _ => {
            let mut letters = lang.chars();
            return letters.next().map_or(String::new(), |c| c.to_uppercase().chain(letters).collect());
        }
    };
    known.into()
}

pub struct Text {
    pub all: String,
    /// Where each line starts.
    starts: Vec<u32>,
}

impl Text {
    pub fn new(all: String) -> Text {
        let bytes = all.as_bytes();
        let mut starts = vec![0];
        for (i, b) in bytes.iter().enumerate() {
            // As the lexer counts lines: `\n`, `\r\n` or a single `\r`.
            if *b == b'\n' || (*b == b'\r' && bytes.get(i + 1) != Some(&b'\n')) {
                starts.push(i as u32 + 1);
            }
        }
        // The break at the end of the last line starts no line of its own.
        if starts.len() > 1 && starts.last() == Some(&(all.len() as u32)) {
            starts.pop();
        }
        Text { all, starts }
    }

    pub fn count(&self) -> usize {
        self.starts.len()
    }

    /// The bytes of a line, without its line break.
    pub fn range(&self, line: usize) -> Range<usize> {
        let start = self.starts[line] as usize;
        let end = self.starts.get(line + 1).map_or(self.all.len(), |e| *e as usize);
        start..start + self.all[start..end].trim_end_matches(['\n', '\r']).len()
    }

    pub fn line(&self, line: usize) -> &str {
        &self.all[self.range(line)]
    }

    pub fn line_at(&self, byte: usize) -> usize {
        self.starts.partition_point(|s| *s as usize <= byte).max(1) - 1
    }
}

/// How many places a character takes in the monospaced font, at column `at`.
pub fn cells(c: char, at: usize) -> usize {
    match c {
        '\t' => 4 - at % 4,
        '\u{300}'..='\u{36f}' | '\u{200b}'..='\u{200f}' | '\u{fe00}'..='\u{fe0f}' => 0,
        '\u{1100}'..='\u{115f}'
        | '\u{2e80}'..='\u{a4cf}'
        | '\u{ac00}'..='\u{d7a3}'
        | '\u{f900}'..='\u{faff}'
        | '\u{fe30}'..='\u{fe6f}'
        | '\u{ff00}'..='\u{ff60}'
        | '\u{1f300}'..='\u{1faff}'
        | '\u{20000}'..='\u{3ffff}' => 2,
        _ => 1,
    }
}

pub fn width(line: &str) -> usize {
    if line.is_ascii() && !line.contains('\t') { line.len() } else { line.chars().fold(0, |at, c| at + cells(c, at)) }
}

/// A coloured part of a line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Token {
    pub start: u32,
    pub end: u32,
    pub kind: Syntax,
}

/// Lines are coloured this many at a time.
pub const BLOCK: usize = 2048;

/// The colours of `BLOCK` lines.
pub struct Block {
    ends: Vec<u32>,
    tokens: Vec<Token>,
}

impl Block {
    /// Colours the lines from `first`. Slow.
    pub fn read(session: &mut SyntaxSession, text: &Text, first: usize) -> Block {
        let end = (first + BLOCK).min(text.count());
        session.flush_through(end);
        let mut out = Block { ends: Vec::with_capacity(end - first), tokens: Vec::new() };
        let mut found = Vec::new();
        for line in first..end {
            session.line_highlights_into(line, &mut found);
            let len = text.range(line).len();
            out.tokens.extend(found.iter().filter_map(|(r, paint)| match paint {
                Paint::Kind(kind) if r.start < len => Some(Token { start: r.start as u32, end: r.end.min(len) as u32, kind: *kind }),
                _ => None,
            }));
            out.ends.push(out.tokens.len() as u32);
        }
        out
    }
}

#[derive(Clone, Default)]
pub struct Colours(pub Vec<Arc<Block>>);

impl Colours {
    /// The tokens of a line, or none while it is not coloured yet.
    pub fn line(&self, line: usize) -> &[Token] {
        let Some(b) = self.0.get(line / BLOCK) else { return &[] };
        let i = line % BLOCK;
        let start = if i == 0 { 0 } else { b.ends.get(i - 1).map_or(0, |e| *e as usize) };
        b.ends.get(i).map_or(&[], |end| &b.tokens[start..*end as usize])
    }

    /// The kind of the token at a byte of a line.
    pub fn kind(&self, line: usize, at: usize) -> Option<Syntax> {
        let tokens = self.line(line);
        let t = tokens.get(tokens.partition_point(|t| t.end as usize <= at))?;
        (t.start as usize <= at).then_some(t.kind)
    }
}

/// More matches than this are not looked for.
pub const MAX_MATCHES: usize = 1_000_000;

/// Where `needle` is in `text`, whatever its case.
pub fn find(text: &str, needle: &str) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    let (Some(first), hay) = (needle.bytes().next(), text.as_bytes()) else { return out };
    if needle.is_ascii() {
        let (needle, both) = (needle.as_bytes(), [first.to_ascii_lowercase(), first.to_ascii_uppercase()]);
        let mut i = 0;
        while i + needle.len() <= hay.len() && out.len() < MAX_MATCHES {
            if both.contains(&hay[i]) && hay[i..i + needle.len()].eq_ignore_ascii_case(needle) {
                out.push((i as u32, (i + needle.len()) as u32));
                i += needle.len();
            } else {
                i += 1;
            }
        }
        return out;
    }
    let needle: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    let mut after = 0;
    for (i, c) in text.char_indices() {
        if i < after || c.to_lowercase().next() != needle.first().copied() {
            continue;
        }
        let mut left = &needle[..];
        for (j, c) in text[i..].char_indices() {
            let low: Vec<char> = c.to_lowercase().collect();
            let Some(rest) = left.strip_prefix(&low[..]) else { break };
            left = rest;
            if left.is_empty() {
                after = i + j + c.len_utf8();
                out.push((i as u32, after as u32));
                break;
            }
        }
        if out.len() >= MAX_MATCHES {
            break;
        }
    }
    out
}
