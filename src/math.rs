//! Formulas in TeX, as MathML that WebKit draws. Covers what notebooks and books use; a command it doesn't know shows as text.

/// Deeper formulas are cut off.
const DEEP: usize = 120;

const SYMBOLS: &str = "alpha α beta β gamma γ delta δ epsilon ϵ varepsilon ε zeta ζ eta η theta θ vartheta ϑ iota ι kappa κ lambda λ mu μ \
nu ν xi ξ pi π varpi ϖ rho ρ varrho ϱ sigma σ varsigma ς tau τ upsilon υ phi ϕ varphi φ chi χ psi ψ omega ω Gamma Γ Delta Δ Theta Θ Lambda Λ \
Xi Ξ Pi Π Sigma Σ Upsilon Υ Phi Φ Psi Ψ Omega Ω infty ∞ partial ∂ nabla ∇ hbar ℏ ell ℓ Re ℜ Im ℑ aleph ℵ emptyset ∅ varnothing ∅ imath ı jmath ȷ wp ℘";
const OPERATORS: &str = "times × cdot ⋅ div ÷ pm ± mp ∓ ast ∗ star ⋆ circ ∘ bullet ∙ oplus ⊕ ominus ⊖ otimes ⊗ odot ⊙ le ≤ leq ≤ ge ≥ geq ≥ ne ≠ neq ≠ \
ll ≪ gg ≫ leqslant ⩽ geqslant ⩾ approx ≈ sim ∼ simeq ≃ cong ≅ equiv ≡ propto ∝ doteq ≐ in ∈ notin ∉ ni ∋ subset ⊂ supset ⊃ subseteq ⊆ supseteq ⊇ \
cup ∪ cap ∩ setminus ∖ wedge ∧ land ∧ vee ∨ lor ∨ neg ¬ lnot ¬ forall ∀ exists ∃ nexists ∄ to → rightarrow → leftarrow ← gets ← leftrightarrow ↔ \
Rightarrow ⇒ implies ⇒ Leftarrow ⇐ Leftrightarrow ⇔ iff ⇔ mapsto ↦ longrightarrow ⟶ longleftarrow ⟵ uparrow ↑ downarrow ↓ hookrightarrow ↪ \
rightharpoonup ⇀ perp ⊥ parallel ∥ mid ∣ nmid ∤ angle ∠ triangle △ square □ blacksquare ■ dagger † ldots … dots … cdots ⋯ vdots ⋮ ddots ⋱ dotsc … dotsb ⋯ \
therefore ∴ because ∵ prime ′ colon : top ⊤ bot ⊥ vdash ⊢ models ⊨ prec ≺ succ ≻ preceq ⪯ succeq ⪰ checkmark ✓ lbrace { rbrace } lvert | rvert | \
lVert ‖ rVert ‖ Vert ‖ vert | langle ⟨ rangle ⟩ lfloor ⌊ rfloor ⌋ lceil ⌈ rceil ⌉ backslash \\ coloneqq ≔ triangleq ≜ gtrsim ≳ lesssim ≲ asymp ≍ amalg ⨿";
const BIG: &str = "sum ∑ prod ∏ coprod ∐ bigcup ⋃ bigcap ⋂ bigoplus ⨁ bigotimes ⨂ bigvee ⋁ bigwedge ⋀";
const INTEGRALS: &str = "int ∫ iint ∬ iiint ∭ oint ∮";
const FUNCTIONS: &str = "sin cos tan cot sec csc sinh cosh tanh coth arcsin arccos arctan log ln lg exp det dim ker deg arg hom gcd Pr";
const LIMITS: &str = "lim max min sup inf limsup liminf argmax argmin";
const ACCENTS: &str = "hat ^ widehat ^ bar ‾ overline ‾ vec → overrightarrow → dot ˙ ddot ¨ tilde ~ widetilde ~ check ˇ breve ˘ acute ´ grave `";

fn look(table: &'static str, name: &str) -> Option<&'static str> {
    let mut words = table.split_whitespace();
    while let (Some(key), Some(value)) = (words.next(), words.next()) {
        if key == name {
            return Some(value);
        }
    }
    None
}

fn escape(c: char) -> String {
    match c {
        '<' => "&lt;".into(),
        '>' => "&gt;".into(),
        '&' => "&amp;".into(),
        c => c.to_string(),
    }
}

fn escaped(s: &str) -> String {
    s.chars().map(escape).collect()
}

/// A letter in another alphabet, such as `\mathbb`.
fn styled(c: char, style: &str) -> char {
    let odd = match (style, c) {
        ("mathbb", 'C') => 'ℂ',
        ("mathbb", 'H') => 'ℍ',
        ("mathbb", 'N') => 'ℕ',
        ("mathbb", 'P') => 'ℙ',
        ("mathbb", 'Q') => 'ℚ',
        ("mathbb", 'R') => 'ℝ',
        ("mathbb", 'Z') => 'ℤ',
        ("mathcal" | "mathscr", 'B') => 'ℬ',
        ("mathcal" | "mathscr", 'E') => 'ℰ',
        ("mathcal" | "mathscr", 'F') => 'ℱ',
        ("mathcal" | "mathscr", 'H') => 'ℋ',
        ("mathcal" | "mathscr", 'I') => 'ℐ',
        ("mathcal" | "mathscr", 'L') => 'ℒ',
        ("mathcal" | "mathscr", 'M') => 'ℳ',
        ("mathcal" | "mathscr", 'R') => 'ℛ',
        ("mathfrak", 'C') => 'ℭ',
        ("mathfrak", 'H') => 'ℌ',
        ("mathfrak", 'I') => 'ℑ',
        ("mathfrak", 'R') => 'ℜ',
        ("mathfrak", 'Z') => 'ℨ',
        _ => '\0',
    };
    if odd != '\0' {
        return odd;
    }
    let (upper, lower, digit) = match style {
        "mathbf" | "bm" | "boldsymbol" | "mathbfit" => (0x1d400, 0x1d41a, 0x1d7ce),
        "mathbb" => (0x1d538, 0x1d552, 0x1d7d8),
        "mathcal" | "mathscr" => (0x1d49c, 0, 0),
        "mathfrak" => (0x1d504, 0x1d51e, 0),
        "mathsf" => (0x1d5a0, 0x1d5ba, 0x1d7e2),
        "mathtt" => (0x1d670, 0x1d68a, 0x1d7f6),
        _ => return c,
    };
    let (base, first) = match c {
        'A'..='Z' => (upper, 'A'),
        'a'..='z' => (lower, 'a'),
        '0'..='9' => (digit, '0'),
        _ => return c,
    };
    if base == 0 { c } else { char::from_u32(base + (c as u32 - first as u32)).unwrap_or(c) }
}

struct Tex {
    s: Vec<char>,
    i: usize,
    deep: usize,
    display: bool,
    style: String,
}

/// What a part of a formula draws, and how its limits go.
struct Atom {
    html: String,
    /// Limits go over and under it.
    tall: bool,
}

/// With the TeX beside it, which is what other types of documents get.
pub fn mathml(tex: &str, display: bool) -> String {
    drawn(tex, display).replacen("<math", &format!("<math alttext=\"{}\"", crate::html::escape(tex)), 1)
}

fn drawn(tex: &str, display: bool) -> String {
    let mut t = Tex { s: tex.chars().collect(), i: 0, deep: 0, display, style: String::new() };
    let mut inside = String::new();
    while t.i < t.s.len() {
        inside += &t.lines("");
        // Something closed that was never opened.
        t.i += 1;
    }
    format!("<math{}><mrow>{inside}</mrow></math>", if display { " display=block" } else { "" })
}

impl Tex {
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }

    fn space(&mut self) {
        loop {
            match self.peek() {
                Some(c) if c.is_whitespace() => self.i += 1,
                Some('%') => {
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.i += 1;
                    }
                }
                _ => return,
            }
        }
    }

    /// The name after a backslash, which stays when `take` is off.
    fn command(&mut self, take: bool) -> Option<String> {
        if self.peek() != Some('\\') {
            return None;
        }
        let mut end = self.i + 1;
        while self.s.get(end).is_some_and(char::is_ascii_alphabetic) {
            end += 1;
        }
        if end == self.i + 1 {
            end = (end + 1).min(self.s.len());
        }
        let name = self.s[self.i + 1..end].iter().collect();
        if take {
            self.i = end;
        }
        Some(name)
    }

    /// The characters of a group in braces, as they are.
    fn raw(&mut self) -> String {
        self.space();
        if self.peek() != Some('{') {
            let c = self.peek().map(String::from).unwrap_or_default();
            self.i += c.chars().count();
            return c;
        }
        self.i += 1;
        let (start, mut open) = (self.i, 1);
        while let Some(c) = self.peek() {
            match c {
                '\\' => self.i += 1,
                '{' => open += 1,
                '}' => open -= 1,
                _ => {}
            }
            if open == 0 {
                break;
            }
            self.i += 1;
        }
        let end = self.i.min(self.s.len());
        self.i = (end + 1).min(self.s.len());
        self.s[start.min(end)..end].iter().collect()
    }

    /// A group in braces, or one thing without them.
    fn argument(&mut self) -> String {
        self.space();
        if self.peek() == Some('{') {
            self.i += 1;
            let out = self.row();
            if self.peek() == Some('}') {
                self.i += 1;
            }
            return format!("<mrow>{out}</mrow>");
        }
        self.atom().map_or("<mrow></mrow>".into(), |a| a.html)
    }

    /// Things beside each other, up to what ends them.
    fn row(&mut self) -> String {
        let mut out = String::new();
        self.deep += 1;
        while self.deep < DEEP {
            self.space();
            match self.peek() {
                None | Some('}' | '&') => break,
                Some('\\') if matches!(self.command(false).as_deref(), Some("\\" | "right" | "end" | "cr")) => break,
                _ => {}
            }
            let Some(a) = self.atom() else { break };
            out += &self.scripts(a);
        }
        self.deep -= 1;
        out
    }

    fn scripts(&mut self, a: Atom) -> String {
        let (mut below, mut above) = (None, None);
        let mut tall = a.tall;
        loop {
            self.space();
            match self.peek() {
                Some('_') if below.is_none() => {
                    self.i += 1;
                    below = Some(self.argument());
                }
                Some('^') if above.is_none() => {
                    self.i += 1;
                    above = Some(self.argument());
                }
                Some('\'') => {
                    let mut marks = String::new();
                    while self.peek() == Some('\'') {
                        marks.push('′');
                        self.i += 1;
                    }
                    above = Some(match above {
                        Some(x) => format!("<mrow><mo>{marks}</mo>{x}</mrow>"),
                        None => format!("<mo>{marks}</mo>"),
                    });
                }
                Some('\\') => match self.command(false).as_deref() {
                    Some("limits") => {
                        tall = true;
                        self.command(true);
                    }
                    Some("nolimits") => {
                        tall = false;
                        self.command(true);
                    }
                    _ => break,
                },
                _ => break,
            }
        }
        let tall = tall && self.display;
        let html = a.html;
        match (below, above) {
            (None, None) => html,
            (Some(b), None) => format!("<{0}>{html}{b}</{0}>", if tall { "munder" } else { "msub" }),
            (None, Some(u)) => format!("<{0}>{html}{u}</{0}>", if tall { "mover" } else { "msup" }),
            (Some(b), Some(u)) => format!("<{0}>{html}{b}{u}</{0}>", if tall { "munderover" } else { "msubsup" }),
        }
    }

    fn atom(&mut self) -> Option<Atom> {
        self.deep += 1;
        let out = if self.deep < DEEP {
            self.one()
        } else {
            // Nobody writes this, so what is left of it is dropped.
            self.i = self.s.len();
            None
        };
        self.deep -= 1;
        out
    }

    fn one(&mut self) -> Option<Atom> {
        let flat = |html: String| Some(Atom { html, tall: false });
        self.space();
        let c = self.peek()?;
        match c {
            '{' => {
                self.i += 1;
                let kept = self.style.clone();
                let out = self.row();
                self.style = kept;
                if self.peek() == Some('}') {
                    self.i += 1;
                }
                flat(format!("<mrow>{out}</mrow>"))
            }
            '\\' => self.after_backslash(),
            '0'..='9' | '.' if c != '.' || self.s.get(self.i + 1).is_some_and(char::is_ascii_digit) => {
                let mut out = String::new();
                while let Some(d) =
                    self.peek().filter(|d| d.is_ascii_digit() || (matches!(d, '.' | ',') && self.s.get(self.i + 1).is_some_and(char::is_ascii_digit)))
                {
                    out.push(styled(d, &self.style));
                    self.i += 1;
                }
                flat(format!("<mn>{out}</mn>"))
            }
            '^' | '_' | '\'' => flat("<mrow></mrow>".into()),
            '~' => {
                self.i += 1;
                flat("<mspace width=0.33em></mspace>".into())
            }
            c if c.is_alphabetic() => {
                self.i += 1;
                flat(format!("<mi>{}</mi>", styled(c, &self.style)))
            }
            c => {
                self.i += 1;
                let shown = match c {
                    '-' => "−".into(),
                    '*' => "∗".into(),
                    c => escape(c),
                };
                // A bar or a bracket grows only between \left and \right.
                let still = if "()[]|/".contains(c) { " stretchy=false" } else { "" };
                flat(format!("<mo{still}>{shown}</mo>"))
            }
        }
    }

    fn after_backslash(&mut self) -> Option<Atom> {
        let name = self.command(true)?;
        let flat = |html: String| Some(Atom { html, tall: false });
        let wide = |w: &str| Some(Atom { html: format!("<mspace width={w}></mspace>"), tall: false });
        if let Some(s) = look(SYMBOLS, &name) {
            return flat(format!("<mi>{s}</mi>"));
        }
        if let Some(s) = look(OPERATORS, &name) {
            return flat(format!("<mo>{}</mo>", escaped(s)));
        }
        if let Some(s) = look(BIG, &name) {
            return Some(Atom { html: format!("<mo largeop=true movablelimits=false>{s}</mo>"), tall: true });
        }
        if let Some(s) = look(INTEGRALS, &name) {
            return flat(format!("<mo largeop=true>{s}</mo>"));
        }
        if FUNCTIONS.split(' ').any(|f| f == name) {
            return flat(format!("<mi>{name}</mi><mo>&#x2061;</mo>")).map(|a| Atom { html: format!("<mrow>{}</mrow>", a.html), ..a });
        }
        if LIMITS.split(' ').any(|f| f == name) {
            return Some(Atom { html: format!("<mo movablelimits=false lspace=0 rspace=0.17em>{name}</mo>"), tall: true });
        }
        if let Some(mark) = look(ACCENTS, &name) {
            let stretch = if name.starts_with("over") || name.starts_with("wide") { "" } else { " stretchy=false" };
            return flat(format!("<mover accent=true>{}<mo{stretch}>{mark}</mo></mover>", self.argument()));
        }
        match &*name {
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                let (a, b) = (self.argument(), self.argument());
                flat(format!("<mfrac>{a}{b}</mfrac>"))
            }
            "binom" | "dbinom" | "tbinom" => {
                let (a, b) = (self.argument(), self.argument());
                flat(format!("<mrow><mo>(</mo><mfrac linethickness=0>{a}{b}</mfrac><mo>)</mo></mrow>"))
            }
            "sqrt" => {
                self.space();
                if self.peek() == Some('[') {
                    let start = self.i + 1;
                    let end = (start..self.s.len()).find(|&i| self.s[i] == ']').unwrap_or(self.s.len());
                    let index: String = self.s[start.min(end)..end].iter().collect();
                    self.i = (end + 1).min(self.s.len());
                    let inside = self.argument();
                    return flat(format!("<mroot>{inside}<mrow><mi>{}</mi></mrow></mroot>", escaped(&index)));
                }
                flat(format!("<msqrt>{}</msqrt>", self.argument()))
            }
            "text" | "textrm" | "textbf" | "textit" | "texttt" | "mbox" | "mathrm" | "operatorname" | "textnormal" => {
                if name == "operatorname" && self.peek() == Some('*') {
                    self.i += 1;
                }
                let raw = self.raw().replace("\\ ", " ").replace("\\_", "_").replace("\\%", "%").replace('$', "");
                let style = match &*name {
                    "textbf" => " style='font-weight:bold'",
                    "textit" => " style='font-style:italic'",
                    "texttt" => " style='font-family:monospace'",
                    _ => "",
                };
                // MathML drops the spaces at the ends.
                flat(format!("<mtext{style}>{}</mtext>", escaped(&raw).replace(' ', "&nbsp;")))
            }
            "mathbf" | "bm" | "boldsymbol" | "mathbb" | "mathcal" | "mathscr" | "mathfrak" | "mathsf" | "mathtt" | "mathit" | "mathbfit" => {
                let kept = std::mem::replace(&mut self.style, name);
                let out = self.argument();
                self.style = kept;
                flat(out)
            }
            "underline" => flat(format!("<munder>{}<mo>_</mo></munder>", self.argument())),
            "overbrace" => Some(Atom { html: format!("<mover>{}<mo>⏞</mo></mover>", self.argument()), tall: true }),
            "underbrace" => Some(Atom { html: format!("<munder>{}<mo>⏟</mo></munder>", self.argument()), tall: true }),
            "overset" | "stackrel" => {
                let (a, b) = (self.argument(), self.argument());
                flat(format!("<mover>{b}{a}</mover>"))
            }
            "underset" => {
                let (a, b) = (self.argument(), self.argument());
                flat(format!("<munder>{b}{a}</munder>"))
            }
            "not" => {
                let next = self.atom()?.html;
                flat(next.replacen("</m", "\u{338}</m", 1))
            }
            "left" => {
                let open = self.fence();
                let mut inside = self.lines("right");
                if self.command(false).as_deref() == Some("right") {
                    self.command(true);
                    inside += &self.fence();
                }
                flat(format!("<mrow>{open}{inside}</mrow>"))
            }
            "middle" => {
                let bar = self.fence();
                flat(bar)
            }
            "big" | "Big" | "bigg" | "Bigg" | "bigl" | "bigr" | "Bigl" | "Bigr" | "biggl" | "biggr" | "Biggl" | "Biggr" | "bigm" | "Bigm" => {
                let bar = self.fence();
                flat(bar)
            }
            "begin" => {
                let kind = self.raw();
                flat(self.environment(&kind))
            }
            "," | "thinspace" => wide("0.17em"),
            ":" | ">" => wide("0.22em"),
            ";" => wide("0.28em"),
            "!" => wide("-0.17em"),
            " " | "\n" | "space" => wide("0.33em"),
            "quad" => wide("1em"),
            "qquad" => wide("2em"),
            "{" | "}" | "|" => flat(format!("<mo stretchy=false>{}</mo>", if name == "|" { "‖" } else { &name })),
            "%" | "$" | "#" | "&" | "_" => flat(format!("<mo>{}</mo>", escaped(&name))),
            "label" | "tag" | "color" | "vspace" | "hspace" => {
                self.raw();
                flat(String::new())
            }
            "bmod" | "mod" => flat("<mo>mod</mo>".into()),
            "pmod" => {
                let inside = self.argument();
                flat(format!("<mrow><mo>(</mo><mo>mod</mo>{inside}<mo>)</mo></mrow>"))
            }
            "displaystyle" | "textstyle" | "scriptstyle" | "nonumber" | "notag" | "limits" | "nolimits" | "hline" | "centering" | "rm" | "it"
            | "right" | "cr" | "\\" | "end" => flat(String::new()),
            "bf" => {
                self.style = "mathbf".into();
                flat(String::new())
            }
            other => flat(format!("<mtext>\\{}</mtext>", escaped(other))),
        }
    }

    /// What follows `\left` and the like.
    fn fence(&mut self) -> String {
        self.space();
        let mark = match self.peek() {
            Some('\\') => {
                let name = self.command(true).unwrap_or_default();
                match &*name {
                    "{" | "}" => name,
                    "|" => "‖".into(),
                    n => look(OPERATORS, n).unwrap_or("").to_owned(),
                }
            }
            Some(c) => {
                self.i += 1;
                match c {
                    '.' => String::new(),
                    '<' => "⟨".into(),
                    '>' => "⟩".into(),
                    c => c.into(),
                }
            }
            None => String::new(),
        };
        if mark.is_empty() { String::new() } else { format!("<mo fence=true stretchy=true>{}</mo>", escaped(&mark)) }
    }

    /// Rows and cells up to `\end` or `stop`. One row alone needs no table.
    fn lines(&mut self, stop: &str) -> String {
        let table = self.table(stop);
        match &table[..] {
            [one] if one.len() == 1 => one[0].clone(),
            _ => Tex::drawn(&table, "right left", ""),
        }
    }

    fn table(&mut self, stop: &str) -> Vec<Vec<String>> {
        let mut out = vec![Vec::new()];
        loop {
            let cell = self.row();
            out.last_mut().expect("never empty").push(cell);
            match self.peek() {
                Some('&') => self.i += 1,
                Some('\\') => {
                    let name = self.command(false);
                    if !matches!(name.as_deref(), Some("\\" | "cr")) {
                        break;
                    }
                    self.command(true);
                    // The space after a row, as in \\[4pt].
                    if self.peek() == Some('[') {
                        while self.peek().is_some_and(|c| c != ']') {
                            self.i += 1;
                        }
                        self.i += 1;
                    }
                    out.push(Vec::new());
                }
                _ => break,
            }
            if stop.is_empty() && self.i >= self.s.len() {
                break;
            }
        }
        if out.len() > 1 && out.last().is_some_and(|r| r.iter().all(String::is_empty)) {
            out.pop();
        }
        out
    }

    fn drawn(table: &[Vec<String>], columns: &str, more: &str) -> String {
        let sides: Vec<&str> = columns.split(' ').collect();
        let rows: String = table
            .iter()
            .map(|r| {
                let cells = r.iter().enumerate().map(|(i, c)| format!("<mtd style='text-align:{}'>{c}</mtd>", sides[i % sides.len()]));
                format!("<mtr>{}</mtr>", cells.collect::<String>())
            })
            .collect();
        format!("<mtable{more}>{rows}</mtable>")
    }

    fn environment(&mut self, kind: &str) -> String {
        let kind = kind.trim_end_matches('*');
        let mut columns = "center".to_owned();
        if matches!(kind, "array" | "tabular") {
            let sides: Vec<&str> = self
                .raw()
                .chars()
                .filter_map(|c| match c {
                    'l' => Some("left"),
                    'r' => Some("right"),
                    'c' => Some("center"),
                    _ => None,
                })
                .collect();
            if !sides.is_empty() {
                columns = sides.join(" ");
            }
        }
        self.deep += 1;
        let table = if self.deep < DEEP { self.table("end") } else { Vec::new() };
        self.deep -= 1;
        if self.command(false).as_deref() == Some("end") {
            self.command(true);
            self.raw();
        }
        let (open, close) = match kind {
            "pmatrix" => ("(", ")"),
            "bmatrix" => ("[", "]"),
            "Bmatrix" => ("{", "}"),
            "vmatrix" => ("|", "|"),
            "Vmatrix" => ("‖", "‖"),
            "cases" => ("{", ""),
            _ => ("", ""),
        };
        let display = " displaystyle=true";
        let body = match kind {
            "equation" | "displaymath" | "math" if table.len() == 1 && table[0].len() == 1 => return table[0][0].clone(),
            "align" | "aligned" | "split" | "eqnarray" | "alignat" | "flalign" => Tex::drawn(&table, "right left", display),
            "cases" => Tex::drawn(&table, "left", ""),
            "gather" | "gathered" | "multline" => Tex::drawn(&table, "center", display),
            _ => Tex::drawn(&table, &columns, ""),
        };
        let fence = |m: &str| if m.is_empty() { String::new() } else { format!("<mo fence=true stretchy=true>{m}</mo>") };
        format!("<mrow>{}{body}{}</mrow>", fence(open), fence(close))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inside(tex: &str) -> String {
        let all = drawn(tex, true);
        all.trim_start_matches("<math display=block><mrow>").trim_end_matches("</mrow></math>").to_owned()
    }

    #[test]
    fn formulas_become_drawn() {
        assert_eq!(inside("x^2"), "<msup><mi>x</mi><mn>2</mn></msup>");
        assert_eq!(inside(r"\frac{a}{2}"), "<mfrac><mrow><mi>a</mi></mrow><mrow><mn>2</mn></mrow></mfrac>");
        assert!(inside(r"\sum_{i=0}^n i").starts_with("<munderover><mo largeop"));
        assert_eq!(inside(r"\mathbb{R}"), "<mrow><mi>ℝ</mi></mrow>");
        assert_eq!(inside(r"\mathbf{x}y"), "<mrow><mi>𝐱</mi></mrow><mi>y</mi>");
        assert_eq!(
            inside("a<b & c"),
            "<mtable><mtr><mtd style='text-align:right'><mi>a</mi><mo>&lt;</mo><mi>b</mi></mtd><mtd style='text-align:left'><mi>c</mi></mtd></mtr></mtable>"
        );
        assert_eq!(inside(r"\text{if } x"), "<mtext>if&nbsp;</mtext><mi>x</mi>");
        let m = inside(r"\begin{pmatrix}1&2\\3&4\end{pmatrix}");
        assert!(m.matches("<mtr>").count() == 2 && m.matches("<mtd").count() == 4 && m.contains(">(</mo>"));
        assert!(inside(r"\left\{ a \right.").contains(">{</mo>"));
        assert!(inside(r"\nosuch{<b>}").contains(r"\nosuch"));
        assert!(!inside(r"\text{<script>}<script>").contains("<script"));
    }

    #[test]
    fn broken_formulas_end() {
        for tex in [
            "",
            "{",
            "}",
            "\\",
            "^",
            "_",
            "a^",
            r"\frac",
            r"\left",
            r"\begin{x",
            r"\end{x}",
            r"\sqrt[",
            "}}}{{{",
            "&&\\\\&",
            r"\right)",
            "x^{",
            r"\\[",
        ] {
            assert!(drawn(tex, false).ends_with("</math>"), "{tex}");
        }
        drawn(&"{".repeat(50_000), true);
        drawn(&r"\frac".repeat(20_000), true);
        drawn(&r"\left(".repeat(20_000), true);
        drawn(&"x^".repeat(20_000), true);
    }
}
