//! parse.rs — the PDF as ONE fold (the universal lift), every step O(1) on the Table.
//!
//! `Document::parse` is the one-time read (the streaming-law `prepare`): scan the bytes once, fold
//! each `N G obj …` into the object Table (`put`, O(1) each). No xref bsearch — the objects ARE the
//! table. `markdown` walks the page tree by O(1) `get`s, inflates content (FlateDecode), and runs the
//! **text accumulator** over the content stream: each operator is O(1), line breaks come from the
//! move operators (document order = reading order), so there is no sort and no binary search.

use super::{Dict, Document, Object};

// ── token scanner over PDF bytes (the universal lexer, α = byte) ──
pub(super) struct Lex<'a> {
    pub(super) d: &'a [u8],
    pub(super) i: usize,
}
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Tok {
    Num(f64),
    Str(Vec<u8>),
    Name(String),
    ArrOpen,
    ArrClose,
    DictOpen,
    DictClose,
    Kw(String),
}

pub(super) fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n' | 0x0c | 0)
}
pub(super) fn is_delim(b: u8) -> bool {
    matches!(
        b,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

impl<'a> Lex<'a> {
    pub(super) fn new(d: &'a [u8]) -> Self {
        Lex { d, i: 0 }
    }
    pub(super) fn skip_ws(&mut self) {
        while self.i < self.d.len() {
            let b = self.d[self.i];
            if b == b'%' {
                while self.i < self.d.len() && self.d[self.i] != b'\n' {
                    self.i += 1;
                }
            } else if is_ws(b) {
                self.i += 1;
            } else {
                break;
            }
        }
    }
    /// The next token. A stray delimiter is skipped, not an error, so this never recurses.
    pub(super) fn next(&mut self) -> Option<Tok> {
        loop {
            self.skip_ws();
            if self.i >= self.d.len() {
                return None;
            }
            let b = self.d[self.i];
            let tok = match b {
                b'[' => {
                    self.i += 1;
                    Some(Tok::ArrOpen)
                }
                b']' => {
                    self.i += 1;
                    Some(Tok::ArrClose)
                }
                b'<' if self.d.get(self.i + 1) == Some(&b'<') => {
                    self.i += 2;
                    Some(Tok::DictOpen)
                }
                b'>' if self.d.get(self.i + 1) == Some(&b'>') => {
                    self.i += 2;
                    Some(Tok::DictClose)
                }
                b'<' => self.hex_string(),
                b'(' => self.lit_string(),
                b'/' => self.name(),
                b'0'..=b'9' | b'+' | b'-' | b'.' => self.number(),
                _ => self.keyword(),
            };
            if tok.is_some() {
                return tok;
            }
        }
    }
    fn name(&mut self) -> Option<Tok> {
        self.i += 1;
        let s = self.i;
        while self.i < self.d.len() && !is_ws(self.d[self.i]) && !is_delim(self.d[self.i]) {
            self.i += 1;
        }
        Some(Tok::Name(
            String::from_utf8_lossy(&self.d[s..self.i]).into_owned(),
        ))
    }
    fn number(&mut self) -> Option<Tok> {
        let s = self.i;
        while self.i < self.d.len()
            && matches!(
                self.d[self.i],
                b'0'..=b'9' | b'+' | b'-' | b'.' | b'e' | b'E'
            )
        {
            self.i += 1;
        }
        let txt = String::from_utf8_lossy(&self.d[s..self.i]);
        Some(Tok::Num(txt.parse().unwrap_or(0.0)))
    }
    /// A keyword run. A byte that starts no token (a stray delimiter) is skipped: `None`.
    fn keyword(&mut self) -> Option<Tok> {
        let s = self.i;
        while self.i < self.d.len() && !is_ws(self.d[self.i]) && !is_delim(self.d[self.i]) {
            self.i += 1;
        }
        if self.i == s {
            self.i += 1;
            return None;
        }
        Some(Tok::Kw(
            String::from_utf8_lossy(&self.d[s..self.i]).into_owned(),
        ))
    }
    fn lit_string(&mut self) -> Option<Tok> {
        self.i += 1;
        let mut out = Vec::new();
        let mut depth = 1;
        while self.i < self.d.len() {
            let c = self.d[self.i];
            self.i += 1;
            match c {
                b'\\' => {
                    let e = self.d.get(self.i).copied().unwrap_or(0);
                    self.i += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'0'..=b'7' => {
                            // octal escape \ddd (1-3 digits) — the subset-font codes live here
                            let mut v = (e - b'0') as u32;
                            for _ in 0..2 {
                                match self.d.get(self.i) {
                                    Some(&d @ b'0'..=b'7') => {
                                        v = v * 8 + (d - b'0') as u32;
                                        self.i += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push(v as u8);
                        }
                        _ => out.push(e), // \( \) \\ etc.
                    }
                }
                b'(' => {
                    depth += 1;
                    out.push(c);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    out.push(c);
                }
                _ => out.push(c),
            }
        }
        // A backslash as the last byte steps past the end: clamp, so `i <= d.len()` always holds.
        self.i = self.i.min(self.d.len());
        Some(Tok::Str(out))
    }
    fn hex_string(&mut self) -> Option<Tok> {
        self.i += 1;
        let mut out = Vec::new();
        let (mut hi, mut have) = (0u8, false);
        while self.i < self.d.len() {
            let c = self.d[self.i];
            self.i += 1;
            if c == b'>' {
                break;
            }
            let v = match c {
                b'0'..=b'9' => c - b'0',
                b'a'..=b'f' => c - b'a' + 10,
                b'A'..=b'F' => c - b'A' + 10,
                _ => continue,
            };
            if have {
                out.push((hi << 4) | v);
                have = false;
            } else {
                hi = v;
                have = true;
            }
        }
        if have {
            out.push(hi << 4);
        }
        self.i = self.i.min(self.d.len());
        Some(Tok::Str(out))
    }
}

// ── parse one object from a token stream (recursive on dict/array; refs collapse `N G R`) ──

/// Nesting bound for arrays and dictionaries; deeper input reads as null, so the recursion has a
/// fixed depth whatever the file says.
const MAX_DEPTH: u32 = 64;

/// The object number of `n` when it is an integer in `0..2^32`.
fn ref_num(n: f64) -> Option<u32> {
    if n.fract() == 0.0 && (0.0..4_294_967_296.0).contains(&n) {
        Some(n as u32)
    } else {
        None
    }
}

/// The generation of `g` when it is an integer in `0..=65535`.
fn ref_gen(g: f64) -> Option<u16> {
    if g.fract() == 0.0 && (0.0..=65_535.0).contains(&g) {
        Some(g as u16)
    } else {
        None
    }
}

pub(super) fn parse_value(lex: &mut Lex, first: Tok, depth: u32) -> Object {
    match first {
        Tok::Num(n) => {
            // `N G R` is a reference when both numbers are in range; otherwise `N` is a number
            let save = lex.i;
            if let Some(Tok::Num(g)) = lex.next() {
                let save2 = lex.i;
                if let Some(Tok::Kw(k)) = lex.next() {
                    if k == "R" {
                        if let (Some(num), Some(gen)) = (ref_num(n), ref_gen(g)) {
                            return Object::Ref(num, gen);
                        }
                    }
                }
                lex.i = save2;
            }
            lex.i = save;
            if n.fract() == 0.0 {
                Object::Int(n as i64)
            } else {
                Object::Real(n)
            }
        }
        Tok::Str(s) => Object::Str(s),
        Tok::Name(n) => Object::Name(n),
        Tok::ArrOpen => {
            if depth >= MAX_DEPTH {
                return Object::Null;
            }
            let mut v = Vec::new();
            while let Some(t) = lex.next() {
                if t == Tok::ArrClose {
                    break;
                }
                v.push(parse_value(lex, t, depth + 1));
            }
            Object::Array(v)
        }
        Tok::DictOpen => {
            if depth >= MAX_DEPTH {
                return Object::Null;
            }
            Object::Dict(parse_dict(lex, depth + 1))
        }
        Tok::Kw(k) => match k.as_str() {
            "true" => Object::Bool(true),
            "false" => Object::Bool(false),
            _ => Object::Null,
        },
        _ => Object::Null,
    }
}

pub(super) fn parse_dict(lex: &mut Lex, depth: u32) -> Dict {
    let mut d = Dict::new();
    while let Some(t) = lex.next() {
        match t {
            Tok::DictClose => break,
            Tok::Name(key) => {
                if let Some(vt) = lex.next() {
                    d.put(key, parse_value(lex, vt, depth));
                }
            }
            _ => {}
        }
    }
    d
}

impl Document {
    /// Load the document through its cross-reference structure (see `xref`): `startxref`, the
    /// `/Prev` chain, xref tables and streams, and object streams. O(file) once; lookups are O(1).
    pub fn parse(bytes: &[u8]) -> Result<Document, super::PdfError> {
        super::xref::load(bytes)
    }

    /// Decode a stream's bytes through its `/Filter` chain and predictor (see `decode`). The
    /// Map face decides the filter. `None` for a non-stream or an undecodable stream.
    pub fn stream_bytes(&self, o: &Object) -> Option<Vec<u8>> {
        match o {
            Object::Stream(d, raw) => {
                let d =
                    super::decode::with_resolved_parms(d, &|n, g| self.ref_object(n, g).cloned());
                super::decode::decode(&d, raw)
            }
            _ => None,
        }
    }
}

// ── the layout fold: page tree → content → the text accumulator → markdown ──

/// The drawn rules of a page: horizontal `(y, x0, x1)` and vertical `(x, y0, y1)`.
type DrawnRules = (Vec<Rule>, Vec<Rule>);
#[derive(Clone, Copy)]
struct FillRect {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}
struct PageRules {
    h: Vec<Rule>,
    v: Vec<Rule>,
    fills: Option<Vec<FillRect>>,
}
impl Default for PageRules {
    fn default() -> Self {
        Self {
            h: Vec::new(),
            v: Vec::new(),
            fills: Some(Vec::new()),
        }
    }
}
/// One page's laid-out lines with its drawn rules.
struct PageEvidence {
    page_object: u32,
    lines: Vec<Line>,
    rules: PageRules,
    paint: Option<NativePagePaintEvidence>,
}
type PageData = Vec<PageEvidence>;
/// One row of `Document::table_debug`.
type TableDebugRow = (usize, usize, usize, usize, usize, bool, bool, usize, usize);

fn num(t: &Tok) -> Option<f64> {
    if let Tok::Num(n) = t {
        Some(*n)
    } else {
        None
    }
}

/// Is this line a heading? Three signals, any of which suffices: a font **larger** than the body, a
/// **bold** short title line, or a **numbered section** (`11 …`, `1.2 …`, `3.1.4 …`). Each is gated to
/// short, lettered lines that don't read as a full sentence — so body text and captions don't trip it.
fn is_heading(l: &str, size: f64, bold: bool, body: f64) -> bool {
    let n = l.chars().count();
    if n == 0 || n >= 150 || !l.chars().any(|c| c.is_alphabetic()) {
        return false;
    }
    if body > 0.0 && size > body * 1.15 {
        return true;
    } // larger than body
    if bold && n < 90 && !l.ends_with('.') {
        return true;
    } // bold short title
    n < 90 && is_section_heading(l) // numbered section
}

/// A leading section number — `\d+(\.\d+)*` followed by whitespace then an uppercase letter
/// (`11 Dual-…`, `1.2 Methods`). Page numbers (no letter) and captions (`Figure …`) don't match.
fn is_section_heading(l: &str) -> bool {
    let c: Vec<char> = l.trim_start().chars().collect();
    if c.first().is_none_or(|ch| !ch.is_ascii_digit()) {
        return false;
    }
    let mut i = 0;
    while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
        i += 1;
    }
    if i == 0 || i >= c.len() || !c[i].is_whitespace() {
        return false;
    }
    while i < c.len() && c[i].is_whitespace() {
        i += 1;
    }
    c.get(i).is_some_and(|ch| ch.is_uppercase())
}

fn html_escape(out: &mut String, s: &str) {
    for ch in s.chars() {
        match ch {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            _ => out.push(ch),
        }
    }
}

// ── ruling lines: the table grid IS a drawn line-segment DAG (`re`/`l` path ops). Read it. ──

/// Concatenate two PDF affine matrices `[a b c d e f]` (point: x'=a·x+c·y+e, y'=b·x+d·y+f), `m` first.
fn matmul(m: &[f64; 6], n: &[f64; 6]) -> [f64; 6] {
    [
        m[0] * n[0] + m[1] * n[2],
        m[0] * n[1] + m[1] * n[3],
        m[2] * n[0] + m[3] * n[2],
        m[2] * n[1] + m[3] * n[3],
        m[4] * n[0] + m[5] * n[2] + n[4],
        m[4] * n[1] + m[5] * n[3] + n[5],
    ]
}

/// Extract the axis-aligned ruling lines from a content stream — tracking the CTM (`cm`/`q`/`Q`) and
/// the path (`m`/`l`/`re`), emitting each segment in user space on a paint op. The grid the table is
/// drawn with. Returns (horizontal rules `(y, x0, x1)`, vertical rules `(x, y0, y1)`).
#[derive(Default)]
struct RuleFold {
    rules: PageRules,
    ctm: [f64; 6],
    stack: Vec<[f64; 6]>,
    cur: (f64, f64),
    start: (f64, f64),
    segs: Vec<((f64, f64), (f64, f64))>,
    subpaths: Vec<usize>,
    subpath_curves: Vec<bool>,
    ops: Vec<f64>,
}
impl RuleFold {
    fn new() -> Self {
        Self {
            ctm: [1., 0., 0., 1., 0., 0.],
            subpaths: vec![0],
            subpath_curves: vec![false],
            ..Self::default()
        }
    }
    fn push(&mut self, t: &Tok) {
        let PageRules { h, v, fills } = &mut self.rules;
        let (mut ctm, mut cur, mut start) = (self.ctm, self.cur, self.start);
        let (stack, segs, subpaths, subpath_curves, ops) = (
            &mut self.stack,
            &mut self.segs,
            &mut self.subpaths,
            &mut self.subpath_curves,
            &mut self.ops,
        );
        let map = |c: &[f64; 6], px: f64, py: f64| {
            (c[0] * px + c[2] * py + c[4], c[1] * px + c[3] * py + c[5])
        };
        match t {
            Tok::Num(x) => ops.push(*x),
            Tok::Kw(op) => {
                let n = ops.len();
                match op.as_str() {
                    "cm" if n >= 6 => {
                        ctm = matmul(
                            &[
                                ops[n - 6],
                                ops[n - 5],
                                ops[n - 4],
                                ops[n - 3],
                                ops[n - 2],
                                ops[n - 1],
                            ],
                            &ctm,
                        )
                    }
                    "q" => stack.push(ctm),
                    "Q" => {
                        if let Some(s) = stack.pop() {
                            ctm = s;
                        }
                    }
                    "m" if n >= 2 => {
                        if subpaths.last().copied() != Some(segs.len())
                            || subpath_curves.last().copied() == Some(true)
                        {
                            subpaths.push(segs.len());
                            subpath_curves.push(false);
                        }
                        let p = map(&ctm, ops[n - 2], ops[n - 1]);
                        cur = p;
                        start = p;
                    }
                    "l" if n >= 2 => {
                        let p = map(&ctm, ops[n - 2], ops[n - 1]);
                        segs.push((cur, p));
                        cur = p;
                    }
                    "re" if n >= 4 => {
                        if subpaths.last().copied() != Some(segs.len())
                            || subpath_curves.last().copied() == Some(true)
                        {
                            subpaths.push(segs.len());
                            subpath_curves.push(false);
                        }
                        let (x, y, w, hh) = (ops[n - 4], ops[n - 3], ops[n - 2], ops[n - 1]);
                        let (a, b, c, e) = (
                            map(&ctm, x, y),
                            map(&ctm, x + w, y),
                            map(&ctm, x + w, y + hh),
                            map(&ctm, x, y + hh),
                        );
                        segs.extend_from_slice(&[(a, b), (b, c), (c, e), (e, a)]);
                        cur = a;
                        start = a;
                    }
                    "c" | "v" | "y" if n >= 2 => {
                        if let Some(flag) = subpath_curves.last_mut() {
                            *flag = true
                        }
                        cur = map(&ctm, ops[n - 2], ops[n - 1]);
                    }
                    "h" => {
                        if cur != start {
                            segs.push((cur, start))
                        }
                        cur = start;
                    }
                    // A pure fill paints an area, not its outline. Only a
                    // geometrically thin rectangle provides a line separator;
                    // broad background/inner shading cannot create phantom cells.
                    "f" | "F" | "f*" => {
                        for (i, &a) in subpaths.iter().enumerate() {
                            if subpath_curves[i] {
                                continue;
                            }
                            let b = subpaths.get(i + 1).copied().unwrap_or(segs.len());
                            if let Some(q) = closed_quad(&segs[a..b]) {
                                if let Some((horizontal, rule)) = thin_filled_quad(&q) {
                                    if horizontal {
                                        h.push(rule)
                                    } else {
                                        v.push(rule)
                                    }
                                } else if let Some(rect) = axis_filled_rect(&q) {
                                    if let Some(areas) = fills.as_mut() {
                                        if areas.len() < MAX_RULES {
                                            areas.push(rect)
                                        } else {
                                            *fills = None
                                        }
                                    }
                                }
                            }
                        }
                        segs.clear();
                        subpaths.truncate(1);
                        subpath_curves.truncate(1);
                        subpath_curves[0] = false;
                    }
                    // PDF n ends the current path without painting (including clipping paths).
                    "n" => {
                        segs.clear();
                        subpaths.truncate(1);
                        subpath_curves.truncate(1);
                        subpath_curves[0] = false;
                    }
                    "S" | "s" | "B" | "B*" | "b" | "b*" => {
                        if matches!(op.as_str(), "s" | "b" | "b*") {
                            segs.push((cur, start));
                        }
                        for ((x0, y0), (x1, y1)) in segs.drain(..) {
                            if (y0 - y1).abs() < 1.0 && (x0 - x1).abs() > 3.0 {
                                h.push((y0, x0.min(x1), x0.max(x1)));
                            } else if (x0 - x1).abs() < 1.0 && (y0 - y1).abs() > 3.0 {
                                v.push((x0, y0.min(y1), y0.max(y1)));
                            }
                        }
                        subpaths.truncate(1);
                        subpath_curves.truncate(1);
                        subpath_curves[0] = false;
                    }
                    _ => {}
                }
                ops.clear();
            }
            _ => ops.clear(),
        }

        self.ctm = ctm;
        self.cur = cur;
        self.start = start;
    }
}
#[cfg(test)]
fn extract_rules(content: &[u8]) -> DrawnRules {
    let mut fold = RuleFold::new();
    let mut lex = Lex::new(content);
    while let Some(t) = lex.next() {
        fold.push(&t)
    }
    (fold.rules.h, fold.rules.v)
}

// The two edges of a filled rule are a single painted stripe. A wide
// rectangle (cell background, chart bar, page fill) is not a stroked line.
// Use the existing rule intersection tolerance as maximum line thickness,
// not a font/table score or a minimum column spacing.
fn closed_quad(path: &[((f64, f64), (f64, f64))]) -> Option<[(f64, f64); 4]> {
    if !(3..=4).contains(&path.len()) {
        return None;
    }
    let mut q = [path[0].0; 4];
    for i in 0..3 {
        if path[i].0 != q[i] || path[i].0 == path[i].1 {
            return None;
        }
        q[i + 1] = path[i].1;
    }
    if path.len() == 4 && (path[3].0 != q[3] || path[3].1 != q[0]) {
        return None;
    }
    if q[3] == q[0] || q.iter().any(|(x, y)| !x.is_finite() || !y.is_finite()) {
        return None;
    }
    // A simple convex quadrilateral, not a self-crossing or degenerate path.
    let mut sign = 0.;
    for i in 0..4 {
        let (a, b, c) = (q[i], q[(i + 1) % 4], q[(i + 2) % 4]);
        let cross = (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0);
        if !cross.is_finite() || cross == 0. {
            return None;
        }
        if sign != 0. && f64::signum(sign) != cross.signum() {
            return None;
        }
        sign = cross;
    }
    Some(q)
}
fn quad_bounds(q: &[(f64, f64); 4]) -> (f64, f64, f64, f64) {
    q.iter().fold(
        (f64::MAX, f64::MAX, f64::MIN, f64::MIN),
        |(x0, y0, x1, y1), &(x, y)| (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
    )
}
fn thin_filled_quad(q: &[(f64, f64); 4]) -> Option<(bool, Rule)> {
    let q = *q;
    let (x0, y0, x1, y1) = quad_bounds(&q);
    let (w, h) = (x1 - x0, y1 - y0);
    let horizontal = if h <= JOIN_RULE_TOL && w > 3. {
        true
    } else if w <= JOIN_RULE_TOL && h > 3. {
        false
    } else {
        return None;
    };
    let axes = if horizontal {
        q
    } else {
        q.map(|(x, y)| (y, x))
    };
    let (_, lo, _, hi) = quad_bounds(&axes);
    let thick = hi - lo;
    let eps = 1e-6;
    let mut rails = [None, None];
    // Opposing long edges must be parallel. Beveled ends are admissible
    // only when their inset is no more than the actual stripe thickness.
    // Read the true centreline crossing, not the bounding-box silhouette.
    for i in 0..4 {
        let (a, b) = (axes[i], axes[(i + 1) % 4]);
        if (a.1 - b.1).abs() > eps || (a.0 - b.0).abs() <= 3. {
            continue;
        }
        let side = if (a.1 - lo).abs() <= eps {
            0
        } else if (a.1 - hi).abs() <= eps {
            1
        } else {
            return None;
        };
        if rails[side].replace((a.0.min(b.0), a.0.max(b.0))).is_some() {
            return None;
        }
    }
    let (a, b) = (rails[0]?, rails[1]?);
    if (a.0 - b.0).abs() > thick + eps || (a.1 - b.1).abs() > thick + eps {
        return None;
    }
    let (l, r) = ((a.0 + b.0) / 2., (a.1 + b.1) / 2.);
    if r - l <= 3. {
        return None;
    }
    Some((horizontal, (lo + thick / 2., l, r)))
}

fn axis_filled_rect(q: &[(f64, f64); 4]) -> Option<FillRect> {
    let (x0, y0, x1, y1) = quad_bounds(q);
    let (w, h) = (x1 - x0, y1 - y0);
    if w <= JOIN_RULE_TOL || h <= JOIN_RULE_TOL || w > MAX_TABLE_SPAN || h > MAX_TABLE_SPAN {
        return None;
    }
    let eps = 1e-6;
    if q.iter().any(|&(x, y)| {
        ((x - x0).abs() > eps && (x - x1).abs() > eps)
            || ((y - y0).abs() > eps && (y - y1).abs() > eps)
    }) {
        return None;
    }
    Some(FillRect { x0, y0, x1, y1 })
}
/// Cluster coordinates within `tol` into `(center, count)`, sorted by center. Sorts the coordinates
/// once (`O(n log n)`), then a single linear pass accumulates each cluster as a running sum+count —
/// the center is the B/U ratio `sum/count`, `O(1)` amortized per coordinate *within that pass*.
fn cluster_counts(mut xs: Vec<f64>, tol: f64) -> Vec<(f64, usize)> {
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mut cl: Vec<(f64, usize)> = Vec::new(); // (sum, count)
    for x in xs {
        match cl.last_mut() {
            Some(c) if (x - c.0 / c.1 as f64).abs() <= tol => {
                c.0 += x;
                c.1 += 1;
            }
            _ => cl.push((x, 1)),
        }
    }
    cl.iter().map(|c| (c.0 / c.1 as f64, c.1)).collect()
}

fn cluster_coords(xs: Vec<f64>, tol: f64) -> Vec<f64> {
    cluster_counts(xs, tol)
        .into_iter()
        .map(|(x, _)| x)
        .collect()
}

/// Merge sorted centers closer than `min_sep` — a doubled/tripled drawn border (the same logical edge
/// stroked 2-3×) bounds a sub-minimal "column" no cell fits in; collapse it to one edge (running mean).
/// O(rules) on the tiny rule list (the null cell), not the document.
fn merge_close(mut cs: Vec<f64>, min_sep: f64) -> Vec<f64> {
    cs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mut out: Vec<f64> = Vec::new();
    for x in cs {
        match out.last_mut() {
            Some(p) if x - *p < min_sep => *p = (*p + x) / 2.0,
            _ => out.push(x),
        }
    }
    out
}

/// Trim edge rules that are page borders / far outliers — a rule whose gap to the body is more than 3×
/// the median inter-rule gap is not part of the table lattice (it's the page frame swallowing the
/// title). Returns the rules sorted ascending. O(rules) on the rule list (the null cell).
fn trim_outliers(mut ys: Vec<f64>) -> Vec<f64> {
    if ys.len() < 4 {
        ys.sort_by(|a, b| a.partial_cmp(b).unwrap());
        return ys;
    }
    ys.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mut gaps: Vec<f64> = ys.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let thr = (gaps[gaps.len() / 2] * 3.0).max(20.0);
    while ys.len() > 3 && ys[1] - ys[0] > thr {
        ys.remove(0);
    }
    while ys.len() > 3 && ys[ys.len() - 1] - ys[ys.len() - 2] > thr {
        ys.pop();
    }
    ys
}

/// **Columns from whitespace gutters** (the Multi-Type-TD-TSR borderless method in the framework's
/// terms): the **soft projection**. Project each row's text-extent onto an x-coverage profile, but
/// accumulate the **depth** — how many *rows* occupy each x (the accumulator/B-U face, `cov[x]` a
/// running count) — not a boolean. A **column gutter** is a *valley*: an x-band that is empty across
/// *most* rows (`cov ≤ ⌈nrows/5⌉`), the Non-Being that separates the columns (`x = B/U`: the empty
/// defines the structure). Counting depth, not "empty in EVERY row", is what survives a single
/// spanning header/wide cell — the boolean read collapses there, the valley does not. Prose fills the
/// width at every depth → no valley → not a table. One pass per segment (O(1)/segment); the valley
/// scan is O(page width) — the null cell, bounded by the page, never the document. Column boundaries.
fn columns_from_gutters(region: &[&Line]) -> Option<Vec<f64>> {
    let (mut xmin, mut xmax) = (f64::MAX, f64::MIN);
    for l in region {
        for &(x0, x1, _, _) in &l.segs {
            xmin = xmin.min(x0);
            xmax = xmax.max(x1);
        }
    }
    // The projection is as wide as the region, so the region must lie within a PDF user space (at
    // most 14400 points). A wider or non-finite span is a malformed content stream, not a table, and
    // is refused before any buffer is sized from it.
    if !(xmax - xmin > 10.0 && xmax - xmin <= MAX_TABLE_SPAN) {
        return None;
    }
    let w = (xmax - xmin).ceil() as usize + 2;
    let mut cov = vec![0u32; w]; // x-projection DEPTH: rows covering x
    let mut nrows = 0u32;
    let mut row = vec![false; w]; // this row's coverage, cleared after each row (mark once per row)
    let mut touched: Vec<usize> = Vec::new();
    for l in region {
        if l.segs.is_empty() {
            continue;
        }
        nrows += 1;
        for &(x0, x1, _, _) in &l.segs {
            let a = ((x0 - xmin).floor().max(0.0) as usize).min(w - 1);
            let b = ((x1 - xmin).ceil() as usize).min(w - 1);
            for (cell, slot) in row.iter_mut().enumerate().take(b + 1).skip(a) {
                if !*slot {
                    *slot = true;
                    touched.push(cell);
                }
            }
        }
        for &i in &touched {
            cov[i] += 1;
            row[i] = false;
        }
        touched.clear();
    }
    if nrows < 2 {
        return None;
    }
    let floor = (nrows / 5).max(1); // a gutter is empty in ≥80% of rows
    let mut bounds = vec![xmin - 1.0]; // boundaries = interior gutter centers
    let mut i = 0;
    while i < w {
        if cov[i] > floor {
            i += 1;
            continue;
        }
        let start = i;
        while i < w && cov[i] <= floor {
            i += 1;
        }
        if start > 0 && i < w && (i - start) as f64 >= 4.0 {
            // an interior valley wider than a space
            bounds.push(xmin + (start + i) as f64 / 2.0);
        }
    }
    bounds.push(xmax + 1.0);
    if bounds.len() < 3 {
        return None;
    } // ≥2 columns; the gate decides table-ness
    Some(bounds)
}

/// **Columns from row-support** — trained on FinTabNet (born-digital PDFs, same coordinate space as
/// pdffold; 82.3% col-exact val vs 8.7% naive). A real column is an x-start **occupied across ≥35% of
/// the region's rows** (the B/U accumulator over rows): cluster segment x-starts at `1.2×text-height`,
/// keep clusters that appear in ≥`supp` of rows. A spanning header (few rows) can't fake a column; a
/// true column repeats down the table. Fitted params `a=1.2, supp=0.35` (FinTabNet `Structure`). Each
/// pdffold line IS a row, so row membership is the line index — no y-cluster. O(1)/segment.
fn columns_from_row_support(region: &[&Line]) -> Option<Vec<f64>> {
    let nrows = region.len();
    if nrows < 2 {
        return None;
    }
    let mut sizes: Vec<f64> = region
        .iter()
        .filter(|l| l.size > 0.0)
        .map(|l| l.size)
        .collect();
    if sizes.is_empty() {
        return None;
    }
    sizes.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let tol = 1.2 * sizes[sizes.len() / 2]; // 1.2 × median text-height
    let mut xr: Vec<(f64, usize)> = Vec::new();
    for (ri, l) in region.iter().enumerate() {
        for &(x0, _, _, _) in &l.segs {
            xr.push((x0, ri));
        }
    }
    if xr.len() < 2 {
        return None;
    }
    xr.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    let mut clusters: Vec<(f64, usize, Vec<bool>)> = Vec::new(); // (sum_x, count, rows-seen)
    for &(x, ri) in &xr {
        match clusters.last_mut() {
            Some(c) if x - c.0 / c.1 as f64 <= tol => {
                c.0 += x;
                c.1 += 1;
                c.2[ri] = true;
            }
            _ => {
                let mut seen = vec![false; nrows];
                seen[ri] = true;
                clusters.push((x, 1, seen));
            }
        }
    }
    let need = (((nrows as f64) * 0.35).ceil() as usize).max(2);
    let cols: Vec<f64> = clusters
        .iter()
        .filter(|c| c.2.iter().filter(|&&b| b).count() >= need)
        .map(|c| c.0 / c.1 as f64)
        .collect();
    if cols.len() < 2 {
        return None;
    }
    let xmax = region
        .iter()
        .flat_map(|l| l.segs.iter().map(|s| s.1))
        .fold(f64::MIN, f64::max);
    let mut b = vec![cols[0] - 2.0];
    for w in cols.windows(2) {
        b.push((w[0] + w[1]) / 2.0);
    }
    b.push((xmax + 2.0).max(cols[cols.len() - 1] + 2.0));
    Some(b)
}

/// Row boundaries between the region's text lines (each line a row): midpoints + outer edges, top→bottom.
fn row_boundaries(region: &[&Line]) -> Vec<f64> {
    let mut ys: Vec<f64> = region.iter().map(|l| l.y).collect();
    ys.sort_by(|a, b| b.partial_cmp(a).unwrap());
    ys.dedup_by(|a, b| (*a - *b).abs() < 2.0);
    if ys.len() < 2 {
        return Vec::new();
    }
    let gap = (ys[0] - ys[ys.len() - 1]) / (ys.len() - 1) as f64;
    let mut b = vec![ys[0] + gap / 2.0];
    for win in ys.windows(2) {
        b.push((win[0] + win[1]) / 2.0);
    }
    b.push(ys[ys.len() - 1] - gap / 2.0);
    b
}

/// A candidate table region — its grid (`rowys` × `colxs`), y-span, the feature signature the seed
/// reads, and the geometric hand-read verdict (the fallback gate when no seed is supplied).
struct Cand {
    ytop: f64,
    ybot: f64,
    rowys: Vec<f64>,
    colxs: Vec<f64>,
    feat: u64,
    geo_ok: bool,
    topology: Option<GridTopology>,
}

/// The widest a table region may be, in points: the largest PDF user-space extent.
const MAX_TABLE_SPAN: f64 = 14_400.0;
/// The most cells a table candidate may have; larger grids are not tables this reader proposes.
const MAX_GRID_CELLS: usize = 600;

/// Push a candidate (if it forms a ≥2×2 grid). RECALL is generous here — the gate (seed or geometric)
/// decides table-ness later; this only proposes structurally-plausible regions.
fn add_cand(out: &mut Vec<Cand>, lines: &[Line], rowys: Vec<f64>, colxs: Vec<f64>, ruled: bool) {
    if rowys.len() < 3 || colxs.len() < 3 {
        return;
    } // ≥2 rows, ≥2 columns
      // Refuse an oversized grid before `region_stats` sizes its per-cell buffers from it.
    if (rowys.len() - 1) * (colxs.len() - 1) > MAX_GRID_CELLS {
        return;
    }
    let st = region_stats(lines, &rowys, &colxs, ruled);
    if st.nr < 2 || st.nc < 2 || st.nr * st.nc > MAX_GRID_CELLS {
        return;
    }
    // A RULED grid IS the table — the drawn lattice is the author's own structure, so accept on a loose
    // read: text actually inside it (`fill ≥ 15`) and rows that span columns (`multi_col ≥ 50`). The
    // strict prose gate (`avg_cell ≤ 24`) wrongly killed real tables with long cells, so it's dropped
    // here. A BORDERLESS region (gutters only) keeps the strict gate — that's where false positives live.
    let geo_ok = if ruled {
        st.fill_pct >= 15 && st.multi_col_pct >= 50
    } else {
        st.fill_pct >= 50 && st.multi_col_pct >= 50 && st.avg_cell <= 24
    };
    out.push(Cand {
        ytop: rowys[0],
        ybot: *rowys.last().unwrap(),
        feat: featurize(&st),
        rowys,
        colxs,
        geo_ok,
        topology: None,
    });
}

// Segment a page's lines into blocks — maximal runs of consecutive lines with normal line spacing
// (a y-gap > 2 ems, an image, or the reading order jumping back up = a block boundary). Each block is
// a candidate table region for the borderless (no-rules) case.

/// **Propose the candidate table region** bounded by the drawn horizontal rules. The grid the author
/// drew IS the table; we read its structure off the geometry:
/// * **rows** = the (page-border-trimmed) horizontal rules when they form a lattice (≥3), else the
///   text lines' own boundaries (the borderless case).
/// * **columns** = the **merged** vertical rules (doubled strokes collapsed to one edge); if there are
///   too few real vertical rules, the text's own whitespace **gutter valleys** (the soft projection).
///
/// The gate (in [`add_cand`]) decides table-ness — ruled grids on a loose `fill`/`multi_col` read,
/// borderless gutters on the strict prose gate. Every step is O(1)/element on the accumulator
/// (coordinate buckets, projection depth); the only sorts are on the tiny rule/column lists (the page,
/// the null cell) — never the document.
fn table_candidates(lines: &[Line], rules: &PageRules) -> Vec<Cand> {
    let mut out = ruled_candidates(lines, &rules.h, &rules.v);
    if let Some(fills) = rules.fills.as_ref() {
        for c in occupied_candidates(lines, &rules.h, fills) {
            // An occupied partition may supply missing bands of a compatible
            // partial ruled region, but cannot override contradictory axes.
            let compatible = |o: &Cand| {
                !o.geo_ok
                    || (contains_grid(&c, o)
                        && o.colxs.iter().all(|x| axis_at(&c.colxs, *x).is_some())
                        && o.rowys
                            .iter()
                            .all(|y| c.rowys.iter().any(|z| (z - y).abs() <= JOIN_RULE_TOL)))
            };
            if c.geo_ok && out.iter().all(|o| !overlaps_grid(&c, o) || compatible(o)) {
                out.retain(|o| !overlaps_grid(&c, o));
                out.push(c);
            }
        }
    }
    // Tables with no drawn rules (or on a page whose rules bound only one of several tables): runs of
    // consecutive lines that each break into two or more cells. A block that a ruled grid already covers
    // is left to it.
    for c in block_candidates(lines) {
        if !out
            .iter()
            .any(|o| overlaps_grid(o, &c) && (o.topology.is_some() || contains_grid(o, &c)))
        {
            out.push(c);
        }
    }
    out
}

/// The cells of a line: its runs split where the gap to the previous run is wider than two ems, as
/// `(start x, end x, text)`. A word space is a quarter em and justified text stays under one em, so a
/// gap this wide is a column gap (a tab in the Word source).
fn wide_cells(l: &Line) -> Vec<(f64, f64, &str)> {
    cells_apart(l, 2.0)
}

/// The cells of a line split where the gap to the previous run is wider than `ems` ems.
fn cells_apart(l: &Line, ems: f64) -> Vec<(f64, f64, &str)> {
    let gap = ems * l.size.max(1.0);
    // (start x, end x, first byte, last byte) of each cell
    let mut out: Vec<(f64, f64, usize, usize)> = Vec::new();
    let len = l.text.len();
    for (k, s) in l.segs.iter().enumerate() {
        let at = s.2.min(len);
        if k == 0 || s.0 - l.segs[k - 1].1 > gap {
            if let Some(last) = out.last_mut() {
                last.3 = at;
            }
            out.push((s.0, s.1, at, len));
        } else if let Some(last) = out.last_mut() {
            last.1 = last.1.max(s.1);
        }
    }
    // Dot leaders end a cell: the text after them (an endnote table's second column) starts the next.
    let mut split: Vec<(f64, f64, usize, usize)> = Vec::new();
    for &(x0, x1, from, to) in &out {
        let text = l.text.get(from..to).unwrap_or("");
        let leader = text.find("....").map(|p| {
            let run = text[p..].bytes().take_while(|b| *b == b'.').count();
            from + p + run
        });
        let next = leader.and_then(|end| {
            l.segs.iter().enumerate().find_map(|(k, s)| {
                let upto = l.segs.get(k + 1).map_or(to, |n| n.2.min(to));
                let own = l.text.get(s.2.min(upto)..upto).unwrap_or("");
                (s.2 >= end && s.2 < to && !own.trim().is_empty()).then_some(s)
            })
        });
        match next {
            Some(seg) => {
                let at = seg.2.min(len);
                split.push((x0, x1.min(seg.0), from, at));
                split.push((seg.0, x1.max(seg.1), at, to));
            }
            None => split.push((x0, x1, from, to)),
        }
    }
    split
        .into_iter()
        .map(|(x0, x1, from, to)| {
            let text = l.text.get(from..to.max(from)).unwrap_or("");
            (x0, x1, text.trim().trim_end_matches('.').trim())
        })
        .collect()
}

/// A bare page number: one to four digits.
fn is_page_number(t: &str) -> bool {
    !t.is_empty() && t.len() <= 4 && t.chars().all(|c| c.is_ascii_digit())
}

/// A contents list: at least half of the lines that break into cells end in a page number.
fn is_contents_list(region: &[&Line]) -> bool {
    let rows: Vec<Vec<(f64, f64, &str)>> = region
        .iter()
        .map(|l| cells_apart(l, 0.9))
        .filter(|c| c.len() >= 2)
        .collect();
    let numbered = rows
        .iter()
        .filter(|r| r.last().is_some_and(|c| is_page_number(c.2)))
        .count();
    numbered * 2 >= rows.len().max(1)
}

/// Candidate regions for the tables Word writes without drawing any rules: at least three lines that
/// each hold cells set more than two ems apart, whose cells start at the same x down the block (the
/// columns), with wrapped lines of a cell (a single run under one of the columns) between the rows. A
/// contents list is not such a table: its entries end in a page number or run to one over dot leaders.
fn word_table_candidates(lines: &[Line]) -> Vec<Cand> {
    let mut out = Vec::new();
    let n = lines.len();
    let cells: Vec<Vec<(f64, f64, &str)>> = lines.iter().map(wide_cells).collect();
    let mut i = 0;
    while i < n {
        if cells[i].len() < 2 || lines[i].text.starts_with('\u{0}') {
            i += 1;
            continue;
        }
        let start = i;
        let mut rows = vec![i];
        let mut last = i;
        let mut j = i + 1;
        while j < n {
            let (pl, l) = (&lines[last], &lines[j]);
            let size = pl.size.max(l.size).max(1.0);
            let dy = pl.y - l.y;
            if l.text.starts_with('\u{0}')
                || !(dy > 0.0 && dy <= 2.5 * size)
                || (pl.size - l.size).abs() > 0.15 * size
            {
                break;
            }
            if cells[j].len() >= 2 {
                rows.push(j);
            } else {
                // a wrapped line of a cell: it starts under one of the rows' cells after the first
                // (a hanging indent, `(a)` items, starts a little to its right)
                let x0 = cells[j].first().map_or(0.0, |c| c.0);
                let under = rows
                    .iter()
                    .any(|&r| cells[r].iter().skip(1).any(|c| x0 >= c.0 - 0.6 * size));
                if !under {
                    break;
                }
            }
            last = j;
            j += 1;
        }
        i = j;
        if rows.len() < 3 {
            continue;
        }
        let size = lines[start].size.max(1.0);
        let tol = 0.6 * size;
        // the columns: starts that repeat in at least half of the rows
        let cols = repeating_positions(
            rows.iter()
                .flat_map(|&r| cells[r].iter().map(|c| c.0))
                .collect(),
            rows.len(),
            tol,
        );
        if cols.len() < 2 {
            continue;
        }
        let in_column = |x: f64| cols.iter().any(|c| (c - x).abs() <= tol);
        let consistent = rows
            .iter()
            .filter(|&&r| cells[r].iter().all(|c| in_column(c.0)))
            .count();
        if consistent * 4 < rows.len() * 3 {
            continue;
        }
        if is_contents_list(&lines[start..=last].iter().collect::<Vec<_>>()) {
            continue;
        }
        let end = last;
        let region: Vec<&Line> = lines[start..=end].iter().collect();
        let (ytop, ybot) = (lines[start].y, lines[end].y);
        // nothing else may sit in the block's y-span (another column of the page)
        if lines
            .iter()
            .enumerate()
            .any(|(k, l)| (k < start || k > end) && l.y <= ytop + 2.0 && l.y >= ybot - 2.0)
        {
            continue;
        }
        // row bands: from the line above a row's first line to the line above the next row's first
        let mut rowys = Vec::new();
        let firsts: Vec<usize> = rows.clone();
        let pitch = if rows.len() > 1 {
            (lines[firsts[0]].y - lines[end].y) / (end - start).max(1) as f64
        } else {
            size
        };
        rowys.push(lines[firsts[0]].y + pitch / 2.0);
        for w in firsts.windows(2) {
            rowys.push((lines[w[1]].y + lines[w[1] - 1].y) / 2.0);
        }
        rowys.push(lines[end].y - pitch / 2.0);
        let mut colxs: Vec<f64> = cols.iter().map(|c| c - 3.0).collect();
        let xmax = region
            .iter()
            .flat_map(|l| l.segs.iter().map(|s| s.1))
            .fold(f64::MIN, f64::max);
        colxs.push(xmax + 2.0);
        if rowys.len() < 3 || (rowys.len() - 1) * (colxs.len() - 1) > MAX_GRID_CELLS {
            continue;
        }
        let st = region_stats(lines, &rowys, &colxs, false);
        out.push(Cand {
            ytop: rowys[0],
            ybot: *rowys.last().unwrap(),
            feat: featurize(&st),
            rowys,
            colxs,
            geo_ok: true,
            topology: None,
        });
    }
    // A single line of many short cells (the money columns of a printed form read as one line) is a row of
    // a table of its own.
    let covered: Vec<(f64, f64)> = out.iter().map(|c: &Cand| (c.ybot, c.ytop)).collect();
    for l in lines {
        let cs = cells_apart(l, 0.9);
        if cs.len() < 6
            || l.text.starts_with('\u{0}')
            || covered.iter().any(|&(lo, hi)| l.y < hi && l.y > lo)
            || cs.iter().map(|c| c.2.chars().count()).max().unwrap_or(0) > 12
        {
            continue;
        }
        let mut colxs: Vec<f64> = cs.iter().map(|c| c.0 - 3.0).collect();
        colxs.push(cs.iter().map(|c| c.1).fold(f64::MIN, f64::max) + 2.0);
        let rowys = vec![l.y + l.size, l.y - l.size];
        out.push(Cand {
            ytop: rowys[0],
            ybot: rowys[1],
            feat: 0,
            rowys,
            colxs,
            geo_ok: true,
            topology: None,
        });
    }
    out
}

/// How many cells a line breaks into: its positioned runs, split where the gap to the previous run is
/// wider than a column gap (a word space is about a quarter em).
fn line_cells(l: &Line) -> usize {
    if l.text.starts_with('\u{0}') {
        return 0;
    }
    let col_gap = 0.9 * l.size.max(1.0);
    let mut cells = usize::from(!l.segs.is_empty());
    for w in l.segs.windows(2) {
        if w[1].3 || w[1].0 - w[0].1 > col_gap {
            cells += 1;
        }
    }
    cells
}

/// Positions that repeat: the clusters (values within `tol` of their mean) that hold at least half of
/// `rows` values.
fn repeating_positions(mut xs: Vec<f64>, rows: usize, tol: f64) -> Vec<f64> {
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mut clusters: Vec<(f64, usize)> = Vec::new();
    for x in xs {
        match clusters.last_mut() {
            Some(c) if x - c.0 / c.1 as f64 <= tol => {
                c.0 += x;
                c.1 += 1;
            }
            _ => clusters.push((x, 1)),
        }
    }
    let need = rows.div_ceil(2);
    clusters
        .iter()
        .filter(|c| c.1 >= need)
        .map(|c| c.0 / c.1 as f64)
        .collect()
}

/// Where on a cell `(start x, end x)` a column is read: its start, its end or its middle.
type CellKey = fn(&(f64, f64)) -> f64;

/// Do the cells of these rows (`(start x, end x)` per cell, one list per row) fall into columns? A column
/// is a position that at least half of the rows share, as the start of a left-aligned cell, the end of
/// a right-aligned one or the middle of a centred one. At least three quarters of the rows must have
/// every cell in a column, and there must be at least two columns. Justified prose, whose gaps fall
/// anywhere, has none.
fn cells_form_columns(rows: &[Vec<(f64, f64)>], tol: f64) -> bool {
    let columns = |key: CellKey| {
        repeating_positions(rows.iter().flatten().map(key).collect(), rows.len(), tol)
    };
    let keys: [CellKey; 3] = [|c| c.0, |c| c.1, |c| (c.0 + c.1) / 2.0];
    let cols: Vec<Vec<f64>> = keys.iter().map(|k| columns(*k)).collect();
    if cols.iter().map(Vec::len).sum::<usize>() < 2 {
        return false;
    }
    let consistent = rows
        .iter()
        .filter(|r| {
            r.iter().all(|c| {
                keys.iter()
                    .zip(&cols)
                    .any(|(k, cs)| cs.iter().any(|x| (x - k(c)).abs() <= tol))
            })
        })
        .count();
    consistent * 4 >= rows.len() * 3
}

/// Candidate regions from runs of at least three consecutive multi-cell lines (borderless tables).
fn block_candidates(lines: &[Line]) -> Vec<Cand> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if line_cells(&lines[i]) < 2 {
            i += 1;
            continue;
        }
        let start = i;
        while i < lines.len() && line_cells(&lines[i]) >= 2 {
            i += 1;
        }
        if i - start < 3 {
            continue;
        }
        let region: Vec<&Line> = lines[start..i].iter().collect();
        let cells: Vec<Vec<(f64, f64)>> = region
            .iter()
            .map(|l| cells_apart(l, 0.9).iter().map(|c| (c.0, c.1)).collect())
            .collect();
        if !cells_form_columns(&cells, 0.6 * lines[start].size.max(1.0)) {
            continue;
        }
        if is_contents_list(&region) {
            continue;
        }
        let (Some(colxs), rowys) = (columns_from_gutters(&region), row_boundaries(&region)) else {
            continue;
        };
        add_cand(&mut out, lines, rowys, colxs, false);
    }
    out
}

fn legacy_ruled_candidates(
    lines: &[Line],
    h: &[(f64, f64, f64)],
    v: &[(f64, f64, f64)],
) -> Vec<Cand> {
    let mut out = Vec::new();
    let hys = cluster_coords(h.iter().map(|r| r.0).collect(), 3.0);
    if hys.len() < 2 {
        return out;
    } // need a top+bottom rule to bound a region
    let rows = trim_outliers(hys); // drop page-border outliers (ascending)
    let (ybot, ytop) = (rows[0], rows[rows.len() - 1]);
    let region: Vec<&Line> = lines
        .iter()
        .filter(|l| l.y <= ytop + 2.0 && l.y >= ybot - 2.0)
        .collect();
    if region.len() < 2 {
        return out;
    }
    // Vertical dividers must CROSS the rows — the lattice property. A table column rule spans the table
    // height; a figure-frame edge / multi-column-layout boundary spans only part of it. Keep the
    // full-height verticals (the geometry's own table/figure discriminator), then collapse doubled strokes.
    let height = (ytop - ybot).max(1.0);
    let vfull: Vec<f64> = v
        .iter()
        .filter(|r| (r.2 - r.1) >= 0.5 * height)
        .map(|r| r.0)
        .collect();
    let merged_v = merge_close(vfull, 10.0); // doubled strokes → one edge
    let ruled = merged_v.len() >= 3; // ≥2 real vertical dividers = a ruled grid
                                     // columns: drawn rules first; else the gutter valleys. (A row-support column read trained on
                                     // FinTabNet hit 82.3% col-exact in-domain but was INERT here: it only runs inside already-detected
                                     // regions, whose columns are already fine — the broken-column tables are the ones never DETECTED.
                                     // The bottleneck is detection/recall, not column reading. `columns_from_row_support` kept for the
                                     // detection restructure, where it can actually move the number.)
    let _ = columns_from_row_support;
    let colxs = if ruled {
        Some(merged_v)
    } else {
        columns_from_gutters(&region)
    };
    let Some(colxs) = colxs else { return out };
    // rows: the trimmed horizontal rules if a real lattice (≥3), else the text lines' boundaries.
    let rowys = if rows.len() >= 3 {
        let mut r = rows;
        r.sort_by(|a, b| b.partial_cmp(a).unwrap());
        r
    } else {
        row_boundaries(&region)
    };
    add_cand(&mut out, lines, rowys, colxs, ruled);
    out
}

// Drawn separators define local connected lattices, not page-wide y bands.
// The union-find is confined to page-local immutable rule/cell identities.
pub(crate) struct RuleSets(Vec<usize>);
impl RuleSets {
    pub(crate) fn new(n: usize) -> Self {
        Self((0..n).collect())
    }
    pub(crate) fn find(&mut self, mut x: usize) -> usize {
        while self.0[x] != x {
            let a = self.0[x];
            self.0[x] = self.0[a];
            x = self.0[x];
        }
        x
    }
    pub(crate) fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0[a.max(b)] = a.min(b);
        }
    }
}
type Rule = (f64, f64, f64);
const JOIN_RULE_TOL: f64 = 2.0;
const MAX_RULES: usize = 8192;
const MAX_RULE_PAIR_CHECKS: usize = 262_144;
fn valid_rule(r: &Rule) -> bool {
    r.0.is_finite()
        && r.1.is_finite()
        && r.2.is_finite()
        && r.2 > r.1
        && r.2 - r.1 <= MAX_TABLE_SPAN
}
fn overlaps_grid(a: &Cand, b: &Cand) -> bool {
    a.ybot < b.ytop
        && a.ytop > b.ybot
        && a.colxs[0] < *b.colxs.last().unwrap()
        && *a.colxs.last().unwrap() > b.colxs[0]
}
fn contains_grid(a: &Cand, b: &Cand) -> bool {
    b.ybot >= a.ybot - 2.
        && b.ytop <= a.ytop + 2.
        && b.colxs[0] >= a.colxs[0] - 2.
        && *b.colxs.last().unwrap() <= *a.colxs.last().unwrap() + 2.
}

// Union the observed collinear subintervals. A full separator is coverage
// across the whole band; a missing separator has no interior coverage; any
// partial or ambiguous separator cannot authorize a merge.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Separator {
    Full,
    Missing,
    Partial,
}
fn axis_intervals(rules: &[Rule], axes: &[f64]) -> Vec<Vec<(f64, f64)>> {
    let mut out = vec![Vec::new(); axes.len()];
    for &(axis, a, b) in rules {
        let lo = axes.partition_point(|x| *x < axis - JOIN_RULE_TOL);
        let hi = axes.partition_point(|x| *x <= axis + JOIN_RULE_TOL);
        for intervals in &mut out[lo..hi] {
            intervals.push((a, b))
        }
    }
    for list in &mut out {
        list.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut n = 0usize;
        for i in 0..list.len() {
            let (a, b) = list[i];
            if n > 0 && a <= list[n - 1].1 + JOIN_RULE_TOL {
                list[n - 1].1 = list[n - 1].1.max(b);
            } else {
                list[n] = (a, b);
                n += 1
            }
        }
        list.truncate(n);
    }
    out
}
fn interval_separator(intervals: &[(f64, f64)], lo: f64, hi: f64) -> Separator {
    let tol = JOIN_RULE_TOL;
    let i = intervals.partition_point(|x| x.1 <= lo + tol);
    let Some(&(a, b)) = intervals.get(i) else {
        return Separator::Missing;
    };
    if a >= hi - tol {
        Separator::Missing
    } else if a <= lo + tol && b >= hi - tol {
        Separator::Full
    } else {
        Separator::Partial
    }
}
enum GridBasis {
    Drawn,
    Occupied { source_rects: Vec<Vec<usize>> },
}
struct GridTopology {
    owner: Vec<usize>,
    spans: Vec<(usize, usize)>,
    basis: GridBasis,
}
fn drawn_topology(rowys: &[f64], colxs: &[f64], h: &[Rule], v: &[Rule]) -> GridTopology {
    let (nr, nc) = (rowys.len() - 1, colxs.len() - 1);
    let mut sets = RuleSets::new(nr * nc);
    let horizontal_axes: Vec<_> = rowys.iter().rev().copied().collect();
    let hintervals = axis_intervals(h, &horizontal_axes);
    let vintervals = axis_intervals(v, colxs);
    let hsep = |r: usize, c: usize| interval_separator(&hintervals[nr - r], colxs[c], colxs[c + 1]);
    let vsep = |r: usize, c: usize| interval_separator(&vintervals[c], rowys[r + 1], rowys[r]);
    for r in 0..nr {
        for c in 0..nc {
            if c + 1 < nc && vsep(r, c + 1) == Separator::Missing {
                sets.join(r * nc + c, r * nc + c + 1)
            }
            if r + 1 < nr && hsep(r + 1, c) == Separator::Missing {
                sets.join(r * nc + c, (r + 1) * nc + c)
            }
        }
    }
    let mut groups = vec![Vec::new(); nr * nc];
    for k in 0..nr * nc {
        groups[sets.find(k)].push(k)
    }
    let mut owner: Vec<_> = (0..nr * nc).collect();
    let mut spans = vec![(1, 1); nr * nc];
    for g in groups.iter().filter(|g| g.len() > 1) {
        let (r0, r1) = (
            g.iter().map(|k| k / nc).min().unwrap(),
            g.iter().map(|k| k / nc).max().unwrap(),
        );
        let (c0, c1) = (
            g.iter().map(|k| k % nc).min().unwrap(),
            g.iter().map(|k| k % nc).max().unwrap(),
        );
        let rectangle = (r1 - r0 + 1) * (c1 - c0 + 1) == g.len();
        // All enclosing edges must actually be visible; an ambiguous
        // non-rectangular component or partially drawn edge stays unmerged.
        let perimeter = (c0..=c1)
            .all(|c| hsep(r0, c) == Separator::Full && hsep(r1 + 1, c) == Separator::Full)
            && (r0..=r1)
                .all(|r| vsep(r, c0) == Separator::Full && vsep(r, c1 + 1) == Separator::Full);
        let interior = (r0..=r1).all(|r| (c0 + 1..=c1).all(|c| vsep(r, c) == Separator::Missing))
            && (r0 + 1..=r1).all(|r| (c0..=c1).all(|c| hsep(r, c) == Separator::Missing));
        if rectangle && perimeter && interior {
            let k = r0 * nc + c0;
            spans[k] = (r1 - r0 + 1, c1 - c0 + 1);
            for &j in g {
                owner[j] = k
            }
        }
    }
    GridTopology {
        owner,
        spans,
        basis: GridBasis::Drawn,
    }
}
// Raster topology adapter: only fully classified continuous-ink/clear corridors
// are passed here. Reuse native rectangular ownership without changing it.
pub(crate) fn raster_partition(
    ys: &[u32],
    xs: &[u32],
    horizontal: &[bool],
    vertical: &[bool],
) -> Option<Vec<(usize, usize, usize, usize)>> {
    let nr = ys.len().checked_sub(1)?;
    let nc = xs.len().checked_sub(1)?;
    if nr < 2
        || nc < 2
        || nr.checked_mul(nc)? > 600
        || ys
            .windows(2)
            .any(|z| z[1].checked_sub(z[0]).is_none_or(|d| d < 8))
        || xs
            .windows(2)
            .any(|z| z[1].checked_sub(z[0]).is_none_or(|d| d < 8))
        || horizontal.len() != (nr + 1) * nc
        || vertical.len() != nr * (nc + 1)
        || !(0..nc).all(|c| horizontal[c] && horizontal[nr * nc + c])
        || !(0..nr).all(|r| vertical[r * (nc + 1)] && vertical[r * (nc + 1) + nc])
    {
        return None;
    }
    // Raster Y increases down; the native parser's drawn topology uses PDF Y-up.
    let rowys: Vec<_> = ys.iter().map(|&y| -(y as f64)).collect();
    let colxs: Vec<_> = xs.iter().map(|&x| x as f64).collect();
    let mut h = Vec::new();
    let mut v = Vec::new();
    for r in 0..=nr {
        for c in 0..nc {
            if horizontal[r * nc + c] {
                h.push((rowys[r], colxs[c], colxs[c + 1]));
            }
        }
    }
    for r in 0..nr {
        for c in 0..=nc {
            if vertical[r * (nc + 1) + c] {
                v.push((colxs[c], rowys[r + 1], rowys[r]));
            }
        }
    }
    let t = drawn_topology(&rowys, &colxs, &h, &v);
    // The vector partition leaves a nonrectangular/ambiguous merge unmerged.
    // Do not present those default singleton cells as raster knowledge.
    for r in 0..nr {
        for c in 0..nc {
            let k = r * nc + c;
            if c + 1 < nc && ((t.owner[k] != t.owner[k + 1]) != vertical[r * (nc + 1) + c + 1]) {
                return None;
            }
            if r + 1 < nr && ((t.owner[k] != t.owner[k + nc]) != horizontal[(r + 1) * nc + c]) {
                return None;
            }
        }
    }
    Some(
        (0..nr * nc)
            .filter(|&k| t.owner[k] == k)
            .map(|k| (k / nc, k % nc, t.spans[k].0, t.spans[k].1))
            .collect(),
    )
}

// Collinear pieces are one separator even when a short intermediate
// subpath never touches a perpendicular line. Keep observed intervals;
// union only connectivity, not a guessed interior or missing stripe.
fn join_collinear(rules: &[Rule], offset: usize, sets: &mut RuleSets, pairs: &mut usize) -> bool {
    let mut order: Vec<_> = (0..rules.len()).collect();
    order.sort_by(|&i, &j| {
        rules[i]
            .0
            .total_cmp(&rules[j].0)
            .then(rules[i].1.total_cmp(&rules[j].1))
    });
    for (p, &i) in order.iter().enumerate() {
        let (axis, a, b) = rules[i];
        for &j in &order[p + 1..] {
            let (next, c, d) = rules[j];
            if next - axis > 1. {
                break;
            }
            *pairs = pairs.saturating_add(1);
            if *pairs > MAX_RULE_PAIR_CHECKS {
                return false;
            }
            if c <= b + JOIN_RULE_TOL && d >= a - JOIN_RULE_TOL {
                sets.join(offset + i, offset + j)
            }
        }
    }
    true
}
// Occupied rectangles are separate source observations. A row of touching
// rectangles can describe a partition even without painted separator lines.
// A full-width decorative area alone never supplies columns or a merged span.
struct FillRow {
    top: f64,
    bottom: f64,
    axes: Vec<f64>,
    ids: Vec<Vec<usize>>,
}
fn axis_at(axes: &[f64], x: f64) -> Option<usize> {
    let i = axes.partition_point(|a| *a < x - JOIN_RULE_TOL);
    let j = axes.partition_point(|a| *a <= x + JOIN_RULE_TOL);
    (j == i + 1).then_some(i)
}
fn occupied_rows(fills: &[FillRect]) -> Vec<FillRow> {
    let mut order: Vec<_> = (0..fills.len()).collect();
    order.sort_by(|&i, &j| {
        fills[j]
            .y1
            .total_cmp(&fills[i].y1)
            .then(fills[j].y0.total_cmp(&fills[i].y0))
            .then(fills[i].x0.total_cmp(&fills[j].x0))
    });
    let mut rows = Vec::new();
    let mut p = 0;
    while p < order.len() {
        let anchor = fills[order[p]];
        let mut end = p + 1;
        while end < order.len()
            && (fills[order[end]].y1 - anchor.y1).abs() <= JOIN_RULE_TOL
            && (fills[order[end]].y0 - anchor.y0).abs() <= JOIN_RULE_TOL
        {
            end += 1
        }
        let mut group = order[p..end].to_vec();
        group.sort_by(|&i, &j| {
            fills[i]
                .x0
                .total_cmp(&fills[j].x0)
                .then(fills[i].x1.total_cmp(&fills[j].x1))
        });
        let mut cells: Vec<(FillRect, Vec<usize>)> = Vec::new();
        let flush = |cells: &mut Vec<(FillRect, Vec<usize>)>, rows: &mut Vec<FillRow>| {
            if cells.len() >= 2 {
                let mut axes = vec![cells[0].0.x0];
                for w in cells.windows(2) {
                    axes.push((w[0].0.x1 + w[1].0.x0) / 2.)
                }
                axes.push(cells.last().unwrap().0.x1);
                if axes.windows(2).all(|w| w[1] - w[0] > 2. * JOIN_RULE_TOL) {
                    rows.push(FillRow {
                        top: anchor.y1,
                        bottom: anchor.y0,
                        axes,
                        ids: cells.drain(..).map(|(_, ids)| ids).collect(),
                    });
                }
            }
            cells.clear()
        };
        for id in group {
            let rect = fills[id];
            if let Some((prev, ids)) = cells.last_mut() {
                if rect.x0 == prev.x0
                    && rect.x1 == prev.x1
                    && rect.y0 == prev.y0
                    && rect.y1 == prev.y1
                {
                    ids.push(id);
                    continue;
                }
                if (rect.x0 - prev.x1).abs() > JOIN_RULE_TOL {
                    flush(&mut cells, &mut rows)
                }
            }
            cells.push((rect, vec![id]));
        }
        flush(&mut cells, &mut rows);
        p = end;
    }
    rows.sort_by(|a, b| {
        b.top
            .total_cmp(&a.top)
            .then(a.axes[0].total_cmp(&b.axes[0]))
    });
    rows
}
struct BaselineIndex<'a> {
    lines: Vec<&'a Line>,
}
impl<'a> BaselineIndex<'a> {
    fn new(lines: &'a [Line]) -> Self {
        let mut lines: Vec<_> = lines
            .iter()
            .filter(|l| l.y.is_finite() && !l.text.starts_with('\u{0}'))
            .collect();
        lines.sort_by(|a, b| a.y.total_cmp(&b.y));
        Self { lines }
    }
    fn gap_multicol(&self, axes: &[f64], lo: f64, hi: f64) -> bool {
        let start = self.lines.partition_point(|l| l.y <= lo + JOIN_RULE_TOL);
        let end = self.lines.partition_point(|l| l.y < hi - JOIN_RULE_TOL);
        if start >= end {
            return false;
        }
        let mut first: Option<(f64, usize)> = None;
        for l in &self.lines[start..end] {
            for &(x, _, _, _) in &l.segs {
                let Some(c) = grid_col(axes, x) else { continue };
                match first {
                    Some((y, prior)) if (l.y - y).abs() <= JOIN_RULE_TOL => {
                        if prior != c {
                            return true;
                        }
                    }
                    _ => first = Some((l.y, c)),
                }
            }
        }
        false
    }
}
fn same_axes(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() <= JOIN_RULE_TOL)
}
fn fits_axes(row: &FillRow, axes: &[f64]) -> bool {
    (row.axes[0] - axes[0]).abs() <= JOIN_RULE_TOL
        && (*row.axes.last().unwrap() - *axes.last().unwrap()).abs() <= JOIN_RULE_TOL
        && row.axes.iter().all(|x| axis_at(axes, *x).is_some())
}
fn occupied_candidates(lines: &[Line], h: &[Rule], fills: &[FillRect]) -> Vec<Cand> {
    let rows = occupied_rows(fills);
    if rows.len() < 2 {
        return Vec::new();
    }
    let baselines = BaselineIndex::new(lines);
    let mut out = Vec::new();
    let mut processed = vec![false; rows.len()];
    let mut comparisons = 0usize;
    // A base grid needs two independently observed full rows. Smaller
    // aligned rows can then express actual horizontal merged ownership.
    for (i, base) in rows.iter().enumerate() {
        if processed[i] {
            continue;
        }
        let mut compatibles = Vec::new();
        let mut corroborating = 0;
        for (j, row) in rows.iter().enumerate() {
            comparisons += 1;
            if comparisons > MAX_RULE_PAIR_CHECKS {
                return Vec::new();
            }
            if !processed[j] && fits_axes(row, &base.axes) {
                if same_axes(&row.axes, &base.axes) {
                    corroborating += 1
                }
                compatibles.push(j)
            }
        }
        if corroborating < 2 {
            continue;
        }
        let mut chunks = Vec::<Vec<usize>>::new();
        for j in compatibles {
            let row = &rows[j];
            if let Some(last) = chunks.last_mut() {
                let prev = &rows[*last.last().unwrap()];
                if row.top <= prev.bottom + JOIN_RULE_TOL
                    && (prev.bottom - row.top <= JOIN_RULE_TOL
                        || baselines.gap_multicol(&base.axes, row.top, prev.bottom))
                {
                    last.push(j);
                    continue;
                }
            }
            chunks.push(vec![j]);
        }
        for chunk in chunks {
            if chunk
                .iter()
                .filter(|&&j| same_axes(&rows[j].axes, &base.axes))
                .count()
                < 2
            {
                continue;
            }
            let xs = base.axes.clone();
            let mut ys = Vec::new();
            for &j in &chunk {
                ys.push(rows[j].bottom);
                ys.push(rows[j].top)
            }
            let min = rows[*chunk.last().unwrap()].bottom;
            let max = rows[chunk[0]].top;
            let inside_area = |y: f64| {
                chunk
                    .iter()
                    .any(|&j| y > rows[j].bottom + JOIN_RULE_TOL && y < rows[j].top - JOIN_RULE_TOL)
            };
            let mut outside = Vec::new();
            for &(y, x0, x1) in h {
                if x0 > xs[0] + JOIN_RULE_TOL || x1 < *xs.last().unwrap() - JOIN_RULE_TOL {
                    continue;
                }
                if y >= min - JOIN_RULE_TOL && y <= max + JOIN_RULE_TOL && !inside_area(y) {
                    ys.push(y)
                } else {
                    outside.push(y)
                }
            }
            // Only a neighboring observed rule with physically aligned text
            // can extend an unshaded outer row. Do not span a blank inter-table gap.
            if let Some(y) = outside
                .iter()
                .copied()
                .filter(|y| *y > max + JOIN_RULE_TOL)
                .min_by(f64::total_cmp)
            {
                if baselines.gap_multicol(&xs, max, y) {
                    ys.push(y)
                }
            }
            if let Some(y) = outside
                .iter()
                .copied()
                .filter(|y| *y < min - JOIN_RULE_TOL)
                .max_by(f64::total_cmp)
            {
                if baselines.gap_multicol(&xs, y, min) {
                    ys.push(y)
                }
            }
            let mut ys = cluster_coords(ys, JOIN_RULE_TOL);
            ys.reverse();
            let prior = out.len();
            add_cand(&mut out, lines, ys, xs, false);
            if out.len() == prior {
                continue;
            }
            let c = out.last_mut().unwrap();
            let st = region_stats(lines, &c.rowys, &c.colxs, false);
            c.geo_ok = st.fill_pct >= 15 && st.multi_col_pct >= 50;
            let (nr, nc) = (st.nr, st.nc);
            let mut owner: Vec<_> = (0..nr * nc).collect();
            let mut spans = vec![(1, 1); nr * nc];
            let mut source_rects = vec![Vec::new(); nr * nc];
            let mut valid = true;
            for &j in &chunk {
                let row = &rows[j];
                let r = c.rowys.windows(2).position(|w| {
                    (w[0] - row.top).abs() <= JOIN_RULE_TOL
                        && (w[1] - row.bottom).abs() <= JOIN_RULE_TOL
                });
                let Some(r) = r else {
                    valid = false;
                    break;
                };
                for (k, ids) in row.ids.iter().enumerate() {
                    let (a, b) = (
                        axis_at(&c.colxs, row.axes[k]),
                        axis_at(&c.colxs, row.axes[k + 1]),
                    );
                    let (Some(a), Some(b)) = (a, b) else {
                        valid = false;
                        break;
                    };
                    if a >= b || b > nc || (a..b).any(|q| !source_rects[r * nc + q].is_empty()) {
                        valid = false;
                        break;
                    }
                    let idx = r * nc + a;
                    spans[idx] = (1, b - a);
                    source_rects[idx] = ids.clone();
                    for q in a..b {
                        owner[r * nc + q] = idx
                    }
                }
                if !valid {
                    break;
                }
            }
            if valid {
                c.topology = Some(GridTopology {
                    owner,
                    spans,
                    basis: GridBasis::Occupied { source_rects },
                });
                for &j in &chunk {
                    processed[j] = true
                }
            } else {
                out.pop();
            }
        }
    }
    out
}
// Open ruled tables can omit the painted outside frame. Infer the outer
// lattice boundary only from *repeated independent* perpendicular rule
// endpoints. The source rule set is unchanged: inferred exterior edges
// do not qualify as painted perimeter evidence for any merged span.
fn outer_axes(mut axes: Vec<f64>, perpendicular: &[Rule]) -> Vec<f64> {
    if axes.is_empty() || perpendicular.len() < 2 {
        return axes;
    }
    let lo = perpendicular.iter().map(|r| r.1).fold(f64::MAX, f64::min);
    let hi = perpendicular.iter().map(|r| r.2).fold(f64::MIN, f64::max);
    let supported = |endpoint: f64, lower: bool| {
        let mut first = None;
        perpendicular.iter().any(|&(axis, a, b)| {
            let x = if lower { a } else { b };
            if (x - endpoint).abs() > JOIN_RULE_TOL {
                return false;
            }
            match first {
                None => {
                    first = Some(axis);
                    false
                }
                Some(a) => (axis - a).abs() > JOIN_RULE_TOL,
            }
        })
    };
    if lo < axes[0] - JOIN_RULE_TOL && supported(lo, true) {
        axes.insert(0, lo)
    }
    if hi > *axes.last().unwrap() + JOIN_RULE_TOL && supported(hi, false) {
        axes.push(hi)
    }
    axes
}
fn ruled_candidates(lines: &[Line], h: &[Rule], v: &[Rule]) -> Vec<Cand> {
    let mut out = Vec::new();
    if h.len().saturating_add(v.len()) > MAX_RULES {
        return out;
    }
    let h: Vec<_> = h.iter().copied().filter(valid_rule).collect();
    let mut v: Vec<_> = v.iter().copied().filter(valid_rule).collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut dsu = RuleSets::new(h.len() + v.len());
    let mut active = vec![false; h.len() + v.len()];
    let mut pairs = 0usize;
    if !join_collinear(&h, 0, &mut dsu, &mut pairs)
        || !join_collinear(&v, h.len(), &mut dsu, &mut pairs)
    {
        return out;
    }
    for (i, &(y, x0, x1)) in h.iter().enumerate() {
        let lo = v.partition_point(|r| r.0 < x0 - JOIN_RULE_TOL);
        let hi = v.partition_point(|r| r.0 <= x1 + JOIN_RULE_TOL);
        pairs = pairs.saturating_add(hi - lo);
        if pairs > MAX_RULE_PAIR_CHECKS {
            return out;
        }
        for (j, &(_, y0, y1)) in v[lo..hi].iter().enumerate() {
            if y >= y0 - JOIN_RULE_TOL && y <= y1 + JOIN_RULE_TOL {
                let k = h.len() + lo + j;
                dsu.join(i, k);
                active[i] = true;
                active[k] = true;
            }
        }
    }
    let mut rooted = vec![false; active.len()];
    for (i, &yes) in active.iter().enumerate() {
        if yes {
            rooted[dsu.find(i)] = true
        }
    }
    let mut components = std::collections::BTreeMap::<usize, (Vec<Rule>, Vec<Rule>)>::new();
    for (i, &r) in h.iter().enumerate() {
        let root = dsu.find(i);
        if rooted[root] {
            components.entry(root).or_default().0.push(r)
        }
    }
    for (j, &r) in v.iter().enumerate() {
        let root = dsu.find(h.len() + j);
        if rooted[root] {
            components.entry(root).or_default().1.push(r)
        }
    }
    let mut found = false;
    for (_, (hh, vv)) in components {
        let mut ys = outer_axes(cluster_coords(hh.iter().map(|r| r.0).collect(), 3.), &vv);
        let xs = outer_axes(cluster_coords(vv.iter().map(|r| r.0).collect(), 3.), &hh);
        if ys.len() < 3 || xs.len() < 3 {
            continue;
        }
        found = true;
        ys.reverse();
        if ys[0] - ys[ys.len() - 1] > MAX_TABLE_SPAN || xs[xs.len() - 1] - xs[0] > MAX_TABLE_SPAN {
            continue;
        }
        let prior = out.len();
        add_cand(&mut out, lines, ys, xs, true);
        if out.len() > prior {
            let c = out.last_mut().unwrap();
            c.topology = Some(drawn_topology(&c.rowys, &c.colxs, &hh, &vv));
        }
    }
    // Keep the existing borderless/horizontal-only behavior when no actual
    // orthogonal lattice exists, not as a fallback that swallows local grids.
    if !found && v.is_empty() {
        return legacy_ruled_candidates(lines, &h, &v);
    }
    out.sort_by(|a, b| {
        b.ytop
            .total_cmp(&a.ytop)
            .then(a.colxs[0].total_cmp(&b.colxs[0]))
    });
    out
}

/// Locate a band in the existing ordered geometric grid. The boundary tolerance
/// and earlier-band tie behavior are the previous renderer's, but lookup is logarithmic.
fn grid_row(rowys: &[f64], y: f64) -> Option<usize> {
    let r = rowys[1..].partition_point(|bottom| y < *bottom - 2.0);
    (r + 1 < rowys.len() && y <= rowys[r] + 2.0).then_some(r)
}
fn grid_col(colxs: &[f64], x: f64) -> Option<usize> {
    let c = colxs[1..].partition_point(|right| x >= *right + 2.0);
    (c + 1 < colxs.len() && x >= colxs[c] - 2.0).then_some(c)
}

/// Each source text fragment is assigned to at most one accepted candidate in
/// two dimensions; ambiguous fragments remain ordinary text rather than being
/// copied or discarded. Source byte ranges and geometry survive splits. A line
/// with no ownership transition stays borrowed, as does an invalid/unknown line.
fn own_table_fragments<'a>(
    lines: &'a [Line],
    cands: &[Cand],
) -> (
    Vec<std::borrow::Cow<'a, Line>>,
    Vec<Option<usize>>,
    Vec<Vec<usize>>,
) {
    use std::borrow::Cow;
    let mut output = Vec::with_capacity(lines.len());
    let mut owners = Vec::with_capacity(lines.len());
    let mut groups = vec![Vec::new(); cands.len()];
    let valid: Vec<_> = cands
        .iter()
        .map(|c| {
            c.rowys.len() >= 2
                && c.colxs.len() >= 2
                && c.rowys.iter().chain(c.colxs.iter()).all(|x| x.is_finite())
                && c.rowys.windows(2).all(|v| v[0] > v[1])
                && c.colxs.windows(2).all(|v| v[0] < v[1])
        })
        .collect();
    let mut push = |line, owner: Option<usize>| {
        if let Some(i) = owner {
            groups[i].push(output.len());
        }
        owners.push(owner);
        output.push(line);
    };
    for l in lines {
        if cands.is_empty()
            || l.text.starts_with('\u{0}')
            || l.segs.is_empty()
            || !l.y.is_finite()
            || l.segs[0].2 != 0
            || l.segs.iter().any(|(x0, x1, offset, _)| {
                !x0.is_finite() || !x1.is_finite() || !l.text.is_char_boundary(*offset)
            })
            || !l.segs.windows(2).all(|s| s[0].2 <= s[1].2)
        {
            push(Cow::Borrowed(l), None);
            continue;
        }
        let owner = |x| {
            let mut hits = cands.iter().enumerate().filter(|(ci, c)| {
                valid[*ci] && grid_row(&c.rowys, l.y).is_some() && grid_col(&c.colxs, x).is_some()
            });
            let i = hits.next().map(|(ci, _)| ci);
            if hits.next().is_some() {
                None
            } else {
                i
            }
        };
        let choices: Vec<_> = l.segs.iter().map(|s| owner(s.0)).collect();
        if choices.iter().all(|&v| v == choices[0]) {
            push(Cow::Borrowed(l), choices[0]);
            continue;
        }
        // Only split contiguous fragments when the owner changes. Each byte of
        // the input is represented once; no guessed content or reordering.
        let mut start = 0;
        while start < choices.len() {
            let mut end = start + 1;
            while end < choices.len() && choices[end] == choices[start] {
                end += 1;
            }
            let lo = l.segs[start].2;
            let hi = l.segs.get(end).map_or(l.text.len(), |s| s.2);
            let text = l.text[lo..hi].to_owned();
            if !text.is_empty() {
                let segs = l.segs[start..end]
                    .iter()
                    .map(|&(x0, x1, off, bold)| (x0, x1, off - lo, bold))
                    .collect();
                push(
                    Cow::Owned(Line {
                        text,
                        size: l.size,
                        bold: l.bold,
                        y: l.y,
                        segs,
                    }),
                    choices[start],
                );
            }
            start = end;
        }
    }
    (output, owners, groups)
}

/// Emit the lines that fall inside a drawn grid as an HTML `<table>`: each text fragment is placed in
/// the cell whose row-band (between horizontal rules) holds its y and whose column-band (between
/// vertical rules) holds its x. The structure comes from the rules, the content from the text.
fn emit_grid_table<'a>(
    out: &mut String,
    lines: impl Iterator<Item = &'a Line>,
    rowys: &[f64],
    colxs: &[f64],
    topology: Option<&GridTopology>,
) {
    let (nr, nc) = (rowys.len() - 1, colxs.len() - 1);
    let mut cells = vec![vec![String::new(); nc]; nr];
    let mut maxx = vec![vec![f64::MIN; nc]; nr]; // per-cell rightmost text edge → colspan
    for l in lines {
        let r = grid_row(rowys, l.y);
        let Some(r) = r else { continue };
        for (si, &(sx, sex, soff, _)) in l.segs.iter().enumerate() {
            let send = l.segs.get(si + 1).map(|s| s.2).unwrap_or(l.text.len());
            let txt = l.text.get(soff..send).unwrap_or("").trim();
            if txt.is_empty() {
                continue;
            }
            // Ownership checked the same grid bounds before this renderer.
            // An out-of-grid fragment must never be invented as column zero.
            let Some(c) = grid_col(colxs, sx) else {
                continue;
            };
            if !cells[r][c].is_empty() {
                cells[r][c].push(' ');
            }
            cells[r][c].push_str(txt);
            maxx[r][c] = maxx[r][c].max(sex);
        }
    }
    if let Some(t) = topology {
        if let GridBasis::Occupied { source_rects } = &t.basis {
            debug_assert_eq!(source_rects.len(), nr * nc);
            debug_assert!(source_rects
                .iter()
                .enumerate()
                .all(|(i, ids)| ids.is_empty() || t.owner[i] == i));
        }
        // Transfer each source cell once, in stable row-major order, to its
        // proven rectangular owner. Existing text is neither copied nor lost.
        for k in 0..nr * nc {
            let j = t.owner[k];
            if j != k && !cells[k / nc][k % nc].is_empty() {
                let text = std::mem::take(&mut cells[k / nc][k % nc]);
                if !cells[j / nc][j % nc].is_empty() {
                    cells[j / nc][j % nc].push(' ')
                }
                cells[j / nc][j % nc].push_str(&text);
            }
        }
        out.push_str("<table>\n");
        for r in 0..nr {
            out.push_str("<tr>");
            for c in 0..nc {
                let k = r * nc + c;
                if t.owner[k] != k {
                    continue;
                }
                let (rs, cs) = t.spans[k];
                out.push_str("<td");
                if rs > 1 {
                    out.push_str(&format!(" rowspan=\"{rs}\""))
                }
                if cs > 1 {
                    out.push_str(&format!(" colspan=\"{cs}\""))
                }
                out.push('>');
                html_escape(out, &cells[r][c]);
                out.push_str("</td>");
            }
            out.push_str("</tr>\n");
        }
        out.push_str("</table>\n");
        return;
    }
    out.push_str("<table>\n");
    for r in 0..nr {
        out.push_str("<tr>");
        let mut c = 0;
        while c < nc {
            // colspan (pure geometry): the cell's text reaches PAST THE MIDPOINT of the next column(s),
            // and those columns are otherwise empty — the wide cell occupies them (a spanning header).
            // The empty-neighbour guard stops a real adjacent cell being swallowed; the midpoint guard
            // stops a legitimately-empty trailing column being absorbed.
            let mut span = 1;
            while c + span < nc
                && cells[r][c + span].is_empty()
                && maxx[r][c] > (colxs[c + span] + colxs[c + span + 1]) / 2.0
            {
                span += 1;
            }
            if span > 1 {
                out.push_str(&format!("<td colspan=\"{span}\">"));
            } else {
                out.push_str("<td>");
            }
            html_escape(out, &cells[r][c]);
            out.push_str("</td>");
            c += span;
        }
        out.push_str("</tr>\n");
    }
    out.push_str("</table>\n");
}

/// Geometric statistics of a candidate grid — the features both the hand-read gate and the region
/// SEED classify on. `multi_col_pct` (rows crossing ≥2 columns) separates a table from a 1-col flow;
/// `avg_cell` (chars per cell) separates a table's short cells from a prose layout's long ones.
struct RegionStats {
    nr: usize,
    nc: usize,
    fill_pct: usize,
    avg_cell: usize,
    multi_col_pct: usize,
    ruled: bool,
}

fn region_stats(lines: &[Line], rowys: &[f64], colxs: &[f64], ruled: bool) -> RegionStats {
    let (nr, nc) = (rowys.len().saturating_sub(1), colxs.len().saturating_sub(1));
    if nr == 0 || nc == 0 {
        return RegionStats {
            nr,
            nc,
            fill_pct: 0,
            avg_cell: 999,
            multi_col_pct: 0,
            ruled,
        };
    }
    let mut seen = vec![vec![false; nc]; nr];
    let mut per_row = vec![0usize; nr];
    let mut text_len = 0usize;
    for l in lines {
        if l.text.starts_with('\u{0}') {
            continue;
        }
        let Some(r) = grid_row(rowys, l.y) else {
            continue;
        };
        for (i, &(sx, _, off, _)) in l.segs.iter().enumerate() {
            let end = l.segs.get(i + 1).map_or(l.text.len(), |s| s.2);
            let Some(t) = l.text.get(off..end) else {
                continue;
            };
            if t.trim().is_empty() {
                continue;
            }
            if let Some(c) = grid_col(colxs, sx) {
                text_len += t.chars().count();
                if !seen[r][c] {
                    seen[r][c] = true;
                    per_row[r] += 1;
                }
            }
        }
    }
    let filled: usize = per_row.iter().sum();
    let rows_with_text = per_row.iter().filter(|&&c| c >= 1).count().max(1);
    let multi_col_rows = per_row.iter().filter(|&&c| c >= 2).count();
    RegionStats {
        nr,
        nc,
        fill_pct: filled * 100 / (nr * nc),
        avg_cell: text_len.checked_div(filled).unwrap_or(999),
        multi_col_pct: multi_col_rows * 100 / rows_with_text,
        ruled,
    }
}

/// The feature signature the region seed reads (the model-is-a-seed): each stat bucketed and packed
/// into one key. The seed folds `key → (table, ¬table)` counts; classify is one `get` — O(1).
fn featurize(s: &RegionStats) -> u64 {
    let bucket =
        |v: usize, edges: &[usize]| edges.iter().position(|&e| v < e).unwrap_or(edges.len()) as u64;
    bucket(s.nc, &[3, 4, 5, 7])
        | (bucket(s.nr, &[3, 5, 8, 14]) << 3)
        | (bucket(s.fill_pct, &[60, 75, 90]) << 6)
        | (bucket(s.avg_cell, &[6, 12, 20, 30, 45]) << 9)
        | (bucket(s.multi_col_pct, &[60, 80, 95]) << 12)
        | ((s.ruled as u64) << 15)
}

/// Emit one page in source reading order. Accepted tables consume their
/// own source fragments once; adjacent prose/tables do not share a y-only owner.
fn emit_lines(out: &mut String, source: &[Line], cands: &[Cand], body: f64) {
    let (lines, owners, groups) = own_table_fragments(source, cands);
    let mut emitted = vec![false; cands.len()];
    let geo = line_geometry(&lines);
    let mut cur: Option<Para> = None;
    let mut i = 0;
    while i < lines.len() {
        let l = &lines[i];
        if let Some(ci) = owners[i] {
            if !emitted[ci] {
                let c = &cands[ci];
                flush_paragraph(out, &mut cur);
                emit_grid_table(
                    out,
                    groups[ci].iter().map(|&j| lines[j].as_ref()),
                    &c.rowys,
                    &c.colxs,
                    c.topology.as_ref(),
                );
                emitted[ci] = true;
            }
            i += 1;
            continue;
        }
        if let Some(obj) = l.text.strip_prefix('\u{0}') {
            // an image marker (the Do position)
            flush_paragraph(out, &mut cur);
            out.push_str(&format!("![](img_{}.png)\n", obj));
            i += 1;
            continue;
        }
        // A contents entry (a title and its page number, set apart) is a line of a list, not a heading.
        let contents_entry = {
            let cells = cells_apart(l, 0.9);
            cells.len() >= 2 && cells.last().is_some_and(|c| is_page_number(c.2))
        };
        let heading = is_heading(&l.text, l.size, l.bold, body) && !contents_entry;
        // Lines of one paragraph (or one wrapped heading) are joined into one line of text. A word broken at
        // a line end (`compari-` / `son`) is one word: the hyphen is dropped and the next line continues it.
        let joined = match &mut cur {
            Some(c) if c.heading == heading && continues_paragraph(c, &lines, i, &geo, heading) => {
                if c.text.ends_with('-')
                    && c.text[..c.text.len() - 1].ends_with(|ch: char| ch.is_alphabetic())
                    && l.text.starts_with(|ch: char| ch.is_lowercase())
                {
                    c.text.pop();
                } else {
                    c.text.push(' ');
                }
                c.text.push_str(l.text.trim_start());
                c.last = i;
                c.left = c.left.min(geo[i].x0);
                true
            }
            _ => false,
        };
        if !joined {
            flush_paragraph(out, &mut cur);
            cur = Some(Para {
                text: l.text.clone(),
                heading,
                last: i,
                left: geo[i].x0,
            });
        }
        i += 1;
    }
    flush_paragraph(out, &mut cur);
}

/// The paragraph or heading being assembled by [`emit_lines`].
struct Para {
    text: String,
    heading: bool,
    /// Index of its last line, and the leftmost start among its lines.
    last: usize,
    left: f64,
}

fn flush_paragraph(out: &mut String, cur: &mut Option<Para>) {
    if let Some(p) = cur.take() {
        if p.heading {
            out.push_str("# ");
            out.push_str(&p.text);
            out.push('\n');
        } else {
            out.push_str(&p.text);
            out.push_str("\n\n");
        }
    }
}

/// A line's footprint: where it starts and ends, and the right edge of its column (the furthest right any
/// line that starts near it reaches), against which "this line runs to the margin" is judged.
struct Geo {
    x0: f64,
    x1: f64,
    col_right: f64,
}

fn line_geometry(lines: &[std::borrow::Cow<'_, Line>]) -> Vec<Geo> {
    use super::flow_geometry::{column_rights, LineExtent};
    let extents: Vec<_> = lines
        .iter()
        .map(|l| LineExtent {
            x0: l.segs.first().map_or(0.0, |s| s.0),
            x1: l.segs.iter().map(|s| s.1).fold(f64::MIN, f64::max),
            size: l.size,
        })
        .collect();
    let rights = column_rights(&extents);
    extents
        .into_iter()
        .zip(rights)
        .map(|(e, col_right)| Geo {
            x0: e.x0,
            x1: e.x1,
            col_right,
        })
        .collect()
}

/// Does line `i` continue the paragraph that ends at `cur.last`? Same kind (body or heading), the next
/// baseline about one leading down, a similar size; and for body text, the previous line either ran to the
/// column's right edge or did not end a sentence (ragged-right text wraps short), and the new line is not
/// a list item or a fresh indented paragraph after a finished sentence.
fn continues_paragraph(
    cur: &Para,
    lines: &[std::borrow::Cow<'_, Line>],
    i: usize,
    geo: &[Geo],
    heading: bool,
) -> bool {
    let p = cur.last;
    let (pl, l) = (&lines[p], &lines[i]);
    if p + 1 != i || l.text.starts_with('\u{0}') || pl.text.starts_with('\u{0}') {
        return false;
    }
    let size = pl.size.max(l.size).max(1.0);
    let dy = pl.y - l.y;
    if !(dy > 0.0 && dy <= 1.7 * size) || (pl.size - l.size).abs() > 0.15 * size {
        return false;
    }
    // Two lines that each hold cells set far apart (a key and its meaning in two columns, the rows of a
    // list that is not ruled) are two rows, not a wrapped line. Justified text has gaps too, but nothing
    // near two ems wide.
    let widest_gap = |ln: &Line| {
        ln.segs
            .windows(2)
            .map(|w| w[1].0 - w[0].1)
            .fold(0.0, f64::max)
    };
    if widest_gap(pl) > 2.0 * size && widest_gap(l) > 2.0 * size {
        return false;
    }
    if heading && wide_cells(l).len() >= 2 {
        return false; // a header row of a table (`Column 1  Column 2`, `Item  Matter`) under a title
    }
    if heading {
        // a wrapped title continues; a numbered section heading, or a heading line that ended a
        // sentence, starts a new heading
        let t = l.text.trim_start();
        return !is_section_heading(t)
            && !starts_numbering(t)
            && !cur.text.trim_end().ends_with(['.', ':']);
    }
    let (gp, gl) = (&geo[p], &geo[i]);
    if gl.x0 < gp.x0 - 4.0 * size || gl.x0 > gp.x0 + 8.0 * size {
        return false; // another column or block
    }
    let t = l.text.trim_start();
    let bullet = t.starts_with(['\u{2022}', '\u{25cf}', '\u{25aa}', '-', '\u{2013}', '*'])
        && t.chars().nth(1).is_some_and(char::is_whitespace);
    if bullet || starts_numbering(t) || starts_section_number(t) {
        return false;
    }
    if cur.text.contains(".....") {
        return false; // contents lines with dot leaders: one entry per line
    }
    let prev = cur.text.trim_end();
    let ends_sentence =
        prev.ends_with(['.', '!', '?', ':', '\u{201d}', '"', ';']) && !prev.ends_with("al.");
    let col_w = (gp.col_right - cur.left).max(1.0);
    let full = gp.col_right - gp.x1 <= (3.0 * size).max(0.12 * col_w);
    if ends_sentence && !full {
        return false; // a short last line of a paragraph
    }
    // a first-line indent after a finished sentence starts a new paragraph
    !(ends_sentence && gl.x0 > cur.left + 0.9 * size)
}

/// A section number then a capitalised word (`8A Transfer of`, `12 Publication`): the next entry of a
/// contents list or the next section of an Act, not a wrapped line.
fn starts_section_number(t: &str) -> bool {
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 || digits > 4 {
        return false;
    }
    let rest = &t[digits..];
    let letters = rest.chars().take_while(char::is_ascii_uppercase).count();
    let rest = &rest[letters..];
    letters <= 2 && rest.starts_with(' ') && rest.trim_start().starts_with(char::is_uppercase)
}

/// `(a)`, `(12)`, `1.`, `12)`, `iv.` at the start of a line: a numbered or lettered item.
fn starts_numbering(t: &str) -> bool {
    let (open, rest) = match t.strip_prefix('(') {
        Some(r) => (true, r),
        None => (false, t),
    };
    let label: String = rest.chars().take_while(|c| c.is_alphanumeric()).collect();
    let n = label.chars().count();
    if n == 0 || n > 4 {
        return false;
    }
    let after = &rest[label.len()..];
    let all_digits = label.chars().all(|c| c.is_ascii_digit());
    let roman_or_letter = label.chars().all(|c| c.is_ascii_lowercase())
        && (n == 1 || label.chars().all(|c| "ivxlc".contains(c)));
    let closes = after.starts_with(')') || (!open && after.starts_with('.'));
    closes && (all_digits || roman_or_letter) && after[1..].starts_with(char::is_whitespace)
}
/// PDF string bytes → text. Latin-1 for now (each byte a char); the CMap glyph→unicode is wave 3.
fn decode_str(s: &[u8]) -> String {
    s.iter().map(|&b| b as char).collect()
}

impl Document {
    /// PDF → markdown with the **geometric** table gate (no seed). No sort, no bsearch — reading order.
    pub fn markdown(&self) -> String {
        self.markdown_inner(None)
    }

    /// PDF → markdown with the **region seed** gating which candidate regions become tables (the
    /// model-is-a-seed, O(1) classify per candidate).
    pub fn markdown_seeded(&self, seed: &super::RegionSeed) -> String {
        self.markdown_inner(Some(seed))
    }

    /// One markdown string per page, in page order (the same layout as `markdown`). A page with no
    /// selectable text yields an empty or whitespace-only string.
    pub fn markdown_pages(&self) -> Vec<String> {
        self.markdown_pages_inner(None)
    }

    fn markdown_inner(&self, seed: Option<&super::RegionSeed>) -> String {
        self.markdown_pages_inner(seed).concat()
    }

    fn markdown_pages_inner(&self, seed: Option<&super::RegionSeed>) -> Vec<String> {
        self.prepare_layout().markdown_pages(seed)
    }
    /// Borrow-bound source layout, not a durable identity or complete ink model.
    pub(crate) fn prepare_layout(&self) -> PreparedLayout<'_> {
        PreparedLayout {
            document: self,
            pages: self.page_data(),
        }
    }
    pub(crate) fn prepare_layout_capture(
        &self,
        page: usize,
        max_runs: usize,
        max_bytes: usize,
    ) -> Result<
        (
            PreparedLayout<'_>,
            Vec<NativeTextRun>,
            NativePagePaintEvidence,
        ),
        NativeTextRunError,
    > {
        if max_runs == 0 || max_runs > 100_000 || max_bytes == 0 || max_bytes > 4_194_304 {
            return Err(NativeTextRunError::Budget);
        }
        let number = page
            .checked_sub(1)
            .and_then(|i| self.page_numbers().get(i).copied())
            .ok_or(NativeTextRunError::Page)?;
        let (pages, source) =
            self.page_data_capture(Some((number, SourceCapture::new(max_runs, max_bytes))));
        let source = source.ok_or(NativeTextRunError::Page)?;
        if let Some(error) = source.error {
            return Err(error);
        }
        let paint = pages
            .iter()
            .find(|p| p.page_object == number)
            .and_then(|p| p.paint.clone())
            .ok_or(NativeTextRunError::Page)?;
        Ok((
            PreparedLayout {
                document: self,
                pages,
            },
            source.runs,
            paint,
        ))
    }
}
pub(crate) struct PreparedLayout<'doc> {
    document: &'doc Document,
    pages: PageData,
}
impl PreparedLayout<'_> {
    pub(crate) fn markdown_pages(&self, seed: Option<&super::RegionSeed>) -> Vec<String> {
        let mut pages_out = Vec::new();
        let pdata = &self.pages;
        // The body font size = the char-weighted modal size (the THRONE of the size histogram); headings
        // are the off-throne lines, OR bold / section-numbered same-size lines.
        let mut hist: Table<i64, i64> = Table::new();
        for PageEvidence { lines, .. } in pdata {
            for l in lines {
                if l.size > 0.0 {
                    hist.add((l.size * 2.0).round() as i64, l.text.chars().count() as i64);
                }
            }
        }
        let body = hist
            .iter()
            .max_by_key(|(_, c)| **c)
            .map(|(k, _)| *k as f64 / 2.0)
            .unwrap_or(0.0);
        for PageEvidence { lines, rules, .. } in pdata {
            // generate candidates, then GATE by the seed (if given) or the geometric hand-read.
            let mut cands: Vec<Cand> = table_candidates(lines, rules)
                .into_iter()
                .filter(|c| match seed {
                    Some(s) => s.classify_or(c.feat, c.geo_ok),
                    None => c.geo_ok,
                })
                .collect();
            // Word tables without rules: they replace a smaller table that stops at the first wrapped
            // line of a cell, and are left out where a table that does not lie within them was accepted.
            for c in word_table_candidates(lines) {
                let overlaps = |o: &Cand| overlaps_grid(&c, o);
                let inside = |o: &Cand| o.topology.is_none() && contains_grid(&c, o);
                if cands.iter().all(|o| !overlaps(o) || inside(o)) {
                    cands.retain(|o| !overlaps(o));
                    cands.push(c);
                }
            }
            let mut out = String::new();
            emit_lines(&mut out, lines, &cands, body);
            out.push('\n'); // page break
            pages_out.push(out);
        }
        pages_out
    }
}
impl Document {
    /// Per page: the laid-out lines (document = reading order) + the drawn ruling lines. The shared
    /// prepare for markdown / training.
    fn page_data(&self) -> PageData {
        self.page_data_capture(None).0
    }
    fn page_data_capture(
        &self,
        mut capture: Option<(u32, SourceCapture)>,
    ) -> (PageData, Option<SourceCapture>) {
        let mut pages = Vec::new();
        if let Some(Object::Dict(cat)) = self.object(self.root) {
            let mut seen = super::Table::new();
            match cat.get(&"Pages".to_string()) {
                Some(Object::Ref(pr, pg)) => self.collect_pages(*pr, *pg, &mut pages, 0, &mut seen),
                _ => self.collect_pages(self.root, 0, &mut pages, 0, &mut seen),
            }
        }
        let mut pdata = Vec::new();
        let mut captured = None;
        let mut contents = ContentCache::new();
        for pnum in pages {
            if let Some(Object::Dict(page)) = self.object(pnum) {
                let fonts = self.page_fonts(page, &mut contents);
                let imgs = self.image_names(page);
                let (content, complete) = self.page_content_observed(page, &mut contents);
                let forms = self.form_texts(page, &mut contents);
                let mut rules = RuleFold::new();
                let source = if capture.as_ref().is_some_and(|(id, _)| *id == pnum) {
                    capture.take().map(|(_, cap)| cap)
                } else {
                    None
                };
                let mut paint = source
                    .as_ref()
                    .map(|_| PaintFold::new(pnum, content.len(), 4_000_000));
                if content.len() > 16 * 1024 * 1024 {
                    if let Some(p) = paint.as_mut() {
                        p.evidence.scan_complete = false
                    }
                }
                let (lines, source) = extract_text_collect(
                    &content,
                    &fonts,
                    &imgs,
                    &forms,
                    source,
                    Some(&mut rules),
                    paint.as_mut(),
                );
                let paint = paint.map(|mut p| {
                    p.evidence.scan_complete &= complete;
                    p.evidence
                });
                if source.is_some() {
                    captured = source
                }
                let lines = lines
                    .into_iter()
                    .filter(|l| !l.text.trim().is_empty())
                    .collect();
                pdata.push(PageEvidence {
                    page_object: pnum,
                    lines,
                    rules: rules.rules,
                    paint,
                });
            }
        }
        (pdata, captured)
    }

    /// The Form XObjects of a page's resources, decoded: each one's content and, when it has its own
    /// `/Resources`, its own fonts and images.
    fn form_texts(&self, page: &Dict, cache: &mut ContentCache) -> Table<String, FormText> {
        let mut out = Table::new();
        let Some(res) = self.as_dict(page.get(&"Resources".to_string())) else {
            return out;
        };
        let Some(xobjects) = self.as_dict(res.get(&"XObject".to_string())) else {
            return out;
        };
        for (name, r) in xobjects.iter() {
            let Object::Ref(n, g) = r else {
                continue;
            };
            let Some(Object::Stream(d, _)) = self.ref_object(*n, *g) else {
                continue;
            };
            if !matches!(d.get(&"Subtype".to_string()), Some(Object::Name(s)) if s == "Form") {
                continue;
            }
            let Some(content) = cache.stream(self, *n, *g) else {
                continue;
            };
            let own = if d.get(&"Resources".to_string()).is_some() {
                Some((self.page_fonts(d, cache), self.image_names(d)))
            } else {
                None
            };
            let matrix = form_matrix(d);
            out.put(
                name.clone(),
                FormText {
                    content,
                    own,
                    matrix,
                },
            );
        }
        out
    }

    /// Every candidate region's `(feature signature, geometric-verdict)` across the doc — for FOLDING
    /// the region seed. The geometric verdict lets the trainer label cleanly (a table doc's geo-ok
    /// candidate is a positive; a non-table doc's any candidate is a negative; the rest are ambiguous).
    pub fn table_candidate_feats(&self) -> Vec<(u64, bool)> {
        let mut out = Vec::new();
        for PageEvidence { lines, rules, .. } in &self.page_data() {
            for c in table_candidates(lines, rules) {
                out.push((c.feat, c.geo_ok));
            }
        }
        out
    }

    /// Per page, the positioned text **boxes** — `(text, x0, x1, y)` per run/segment — the native α=2D
    /// box layout the structure read (the `Web.sweep` edge-read) operates on. This is pdffold's
    /// content-stream lift exposed for the structure fold: the geometry is already here, no pixels.
    pub fn page_boxes(&self) -> Vec<Vec<(String, f64, f64, f64)>> {
        self.prepare_layout().page_boxes()
    }
}
impl PreparedLayout<'_> {
    pub(crate) fn page_boxes(&self) -> Vec<Vec<(String, f64, f64, f64)>> {
        debug_assert!(self
            .pages
            .iter()
            .all(|p| self.document.object(p.page_object).is_some()));
        let mut out = Vec::new();
        for PageEvidence { lines, .. } in &self.pages {
            let mut boxes = Vec::new();
            for l in lines {
                for (si, &(x0, x1, soff, _)) in l.segs.iter().enumerate() {
                    let send = l.segs.get(si + 1).map(|s| s.2).unwrap_or(l.text.len());
                    let txt = l.text.get(soff..send).unwrap_or("").trim().to_string();
                    if !txt.is_empty() {
                        boxes.push((txt, x0, x1, l.y));
                    }
                }
            }
            out.push(boxes);
        }
        out
    }
}
impl Document {
    /// Opt-in pre-layout native text-show records for a single 1-based page.
    /// No OCR, inferred superscript classification or ink box. The explicit
    /// limits apply to captured records and decoded output bytes.
    pub fn native_text_runs(
        &self,
        page: usize,
        max_runs: usize,
        max_bytes: usize,
    ) -> Result<Vec<NativeTextRun>, NativeTextRunError> {
        if max_runs == 0 || max_runs > 100_000 || max_bytes == 0 || max_bytes > 4_194_304 {
            return Err(NativeTextRunError::Budget);
        }
        let number = page
            .checked_sub(1)
            .and_then(|i| self.page_numbers().get(i).copied())
            .ok_or(NativeTextRunError::Page)?;
        let Some(Object::Dict(dict)) = self.object(number) else {
            return Err(NativeTextRunError::Page);
        };
        let mut cache = ContentCache::new();
        let fonts = self.page_fonts(dict, &mut cache);
        let imgs = self.image_names(dict);
        let content = self.page_content(dict, &mut cache);
        let forms = self.form_texts(dict, &mut cache);
        let (_, source) = extract_text_collect(
            &content,
            &fonts,
            &imgs,
            &forms,
            Some(SourceCapture::new(max_runs, max_bytes)),
            None,
            None,
        );
        let source = source.expect("requested capture");
        if let Some(error) = source.error {
            return Err(error);
        }
        Ok(source.runs)
    }

    /// Inspect directly decoded page-content paint operators before any line or image fold.
    /// This counts observed operators, not visible glyphs, painted pixel area, or text semantics.
    /// It deliberately does not descend Form XObjects or scan inline image binary data.
    pub fn native_page_paint_evidence(
        &self,
        page: usize,
        max_decoded_bytes: usize,
        max_tokens: usize,
    ) -> Result<NativePagePaintEvidence, NativePagePaintError> {
        if max_decoded_bytes == 0
            || max_decoded_bytes > 16 * 1024 * 1024
            || max_tokens == 0
            || max_tokens > 4_000_000
        {
            return Err(NativePagePaintError::Budget);
        }
        let object = page
            .checked_sub(1)
            .and_then(|i| self.page_numbers().get(i).copied())
            .ok_or(NativePagePaintError::Page)?;
        let Some(Object::Dict(dict)) = self.object(object) else {
            return Err(NativePagePaintError::Page);
        };
        // Unlike the legacy page walker, never silently skip a missing/unsupported content stream.
        let mut cache = ContentCache::new();
        cache.budget = max_decoded_bytes;
        let mut content = Vec::new();
        if let Some(value) = dict.get(&"Contents".to_string()) {
            let resolved = self
                .resolve(value)
                .ok_or(NativePagePaintError::ContentUnavailable)?;
            let items = match resolved {
                Object::Array(items) => items.as_slice(),
                Object::Stream(..) => std::slice::from_ref(value),
                _ => return Err(NativePagePaintError::ContentUnavailable),
            };
            for item in items {
                let Object::Ref(n, g) = item else {
                    return Err(NativePagePaintError::ContentUnavailable);
                };
                let part = cache
                    .stream(self, *n, *g)
                    .ok_or(NativePagePaintError::ContentUnavailable)?;
                if part.len() > max_decoded_bytes.saturating_sub(content.len()) {
                    return Err(NativePagePaintError::Budget);
                }
                content.extend_from_slice(&part);
            }
        }
        let images = self.image_names(dict);
        let mut paint = PaintFold::new(object, content.len(), max_tokens);
        let mut lex = Lex::new(&content);
        while paint.evidence.scan_complete {
            let Some(t) = lex.next() else { break };
            paint.push(&t, &images);
        }
        if paint.over_budget {
            return Err(NativePagePaintError::Budget);
        }
        Ok(paint.evidence)
    }

    /// Diagnostic: per page, the clustered horizontal-rule y's and vertical-rule x's (the drawn grid).
    pub fn rule_dump(&self) -> Vec<(Vec<f64>, Vec<f64>)> {
        let mut out = Vec::new();
        for PageEvidence { rules, .. } in &self.page_data() {
            let (h, v) = (&rules.h, &rules.v);
            out.push((
                cluster_coords(h.iter().map(|r| r.0).collect(), 3.0),
                cluster_coords(v.iter().map(|r| r.0).collect(), 3.0),
            ));
        }
        out
    }

    /// Diagnostic: per page with an hrule-bounded region, `(rule_cols, gutter_cols)` — does reading
    /// columns from the TEXT's whitespace gutters give the logical column count vs the raw rule count?
    pub fn gutter_vs_rule(&self) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for PageEvidence { lines, rules, .. } in &self.page_data() {
            let (h, v) = (&rules.h, &rules.v);
            let hys = cluster_coords(h.iter().map(|r| r.0).collect(), 3.0);
            let vxs = cluster_coords(v.iter().map(|r| r.0).collect(), 3.0);
            if hys.len() < 2 {
                continue;
            }
            let (ytop, ybot) = (
                hys.iter().cloned().fold(f64::MIN, f64::max),
                hys.iter().cloned().fold(f64::MAX, f64::min),
            );
            let region: Vec<&Line> = lines
                .iter()
                .filter(|l| l.y <= ytop + 2.0 && l.y >= ybot - 2.0)
                .collect();
            let gcols = columns_from_gutters(&region)
                .map(|c| c.len().saturating_sub(1))
                .unwrap_or(0);
            out.push((vxs.len().saturating_sub(1), gcols));
        }
        out
    }

    /// Diagnostic: per page, the raw candidate stats + rule counts — why a region did or didn't pass the
    /// gate. Each entry `(nr, nc, fill_pct, avg_cell, multi_col_pct, ruled, geo_ok, n_hrules, n_vrules)`;
    /// a page with no candidate emits one all-zero row carrying just the rule counts (ruled vs borderless).
    pub fn table_debug(&self) -> Vec<TableDebugRow> {
        let mut out = Vec::new();
        for PageEvidence { lines, rules, .. } in &self.page_data() {
            let (h, v) = (&rules.h, &rules.v);
            let nh = cluster_coords(h.iter().map(|r| r.0).collect(), 3.0).len();
            let nv = cluster_coords(v.iter().map(|r| r.0).collect(), 3.0).len();
            let cands = table_candidates(lines, rules);
            if cands.is_empty() {
                out.push((0, 0, 0, 0, 0, false, false, nh, nv));
                continue;
            }
            for c in cands {
                let st = region_stats(lines, &c.rowys, &c.colxs, (c.feat >> 15) & 1 == 1);
                out.push((
                    st.nr,
                    st.nc,
                    st.fill_pct,
                    st.avg_cell,
                    st.multi_col_pct,
                    st.ruled,
                    c.geo_ok,
                    nh,
                    nv,
                ));
            }
        }
        out
    }

    /// The page's image XObjects: `/Resources /XObject` name → object number, for the `Do` operator
    /// to resolve. Only `/Subtype /Image` entries (form XObjects are not images).
    fn image_names(&self, page: &Dict) -> Table<String, u32> {
        let mut m = Table::new();
        if let Some(res) = self.as_dict(page.get(&"Resources".to_string())) {
            if let Some(xo) = self.as_dict(res.get(&"XObject".to_string())) {
                for (name, r) in xo.iter() {
                    if let Object::Ref(n, g) = r {
                        if let Some(Object::Stream(d, _)) = self.ref_object(*n, *g) {
                            if matches!(d.get(&"Subtype".to_string()), Some(Object::Name(s)) if s == "Image")
                            {
                                m.put(name.clone(), *n);
                            }
                        }
                    }
                }
            }
        }
        m
    }

    /// The object numbers of the pages, in page-tree order.
    pub(crate) fn page_numbers(&self) -> Vec<u32> {
        let mut pages = Vec::new();
        if let Some(Object::Dict(cat)) = self.object(self.root) {
            let mut seen = super::Table::new();
            match cat.get(&"Pages".to_string()) {
                Some(Object::Ref(pr, pg)) => self.collect_pages(*pr, *pg, &mut pages, 0, &mut seen),
                _ => self.collect_pages(self.root, 0, &mut pages, 0, &mut seen),
            }
        }
        pages
    }

    /// Walk the page tree. Each node is visited once (`seen`), so a `/Kids` list that names a node
    /// twice, or names an ancestor, cannot multiply the walk; the depth bound stays as well.
    fn collect_pages(
        &self,
        num: u32,
        gen: u16,
        out: &mut Vec<u32>,
        depth: u32,
        seen: &mut super::Table<u32, bool>,
    ) {
        if depth > 64 || seen.has(&num) {
            return;
        }
        seen.put(num, true);
        let Some(Object::Dict(d)) = self.ref_object(num, gen) else {
            return;
        };
        match d.get(&"Type".to_string()) {
            Some(Object::Name(t)) if t == "Page" => out.push(num),
            _ => {
                if let Some(kids) = d.get(&"Kids".to_string()) {
                    // /Kids may itself be an indirect object (7.3.10): follow one reference to the array.
                    let kids = match self.resolve(kids) {
                        Some(Object::Array(a)) => a.clone(),
                        _ => return,
                    };
                    for k in &kids {
                        if let Object::Ref(n, g) = k {
                            self.collect_pages(*n, *g, out, depth + 1, seen);
                        }
                    }
                }
            }
        }
    }

    fn page_content(&self, page: &Dict, cache: &mut ContentCache) -> std::rc::Rc<Vec<u8>> {
        self.page_content_observed(page, cache).0
    }
    fn page_content_observed(
        &self,
        page: &Dict,
        cache: &mut ContentCache,
    ) -> (std::rc::Rc<Vec<u8>>, bool) {
        let mut bytes = Vec::new();
        let mut complete = true;
        let append_array =
            |a: &[Object], cache: &mut ContentCache, bytes: &mut Vec<u8>, complete: &mut bool| {
                for r in a {
                    if let Object::Ref(n, g) = r {
                        if let Some(b) = cache.stream(self, *n, *g) {
                            bytes.extend_from_slice(&b);
                            bytes.push(b'\n');
                        } else {
                            *complete = false
                        }
                    } else {
                        *complete = false
                    }
                }
            };
        match page.get(&"Contents".to_string()) {
            Some(Object::Ref(n, g)) => match self.ref_object(*n, *g) {
                Some(Object::Array(a)) => append_array(a, cache, &mut bytes, &mut complete),
                _ => {
                    if let Some(b) = cache.stream(self, *n, *g) {
                        return (b, true);
                    } else {
                        complete = false
                    }
                }
            },
            Some(Object::Array(a)) => append_array(a, cache, &mut bytes, &mut complete),
            None => {}
            _ => complete = false,
        }
        (std::rc::Rc::new(bytes), complete)
    }
}

/// Inflate budget for the page contents of one walk of the page tree.
const CONTENT_BUDGET: usize = 512 << 20;

/// The decoded content streams of one walk, by object number. A stream that several pages share
/// is inflated once, and the walk as a whole inflates at most `CONTENT_BUDGET` bytes: a failed
/// inflate is charged its cap, so repeated bombs cannot multiply the work.
pub(crate) struct ContentCache {
    decoded: super::Table<u32, Option<std::rc::Rc<Vec<u8>>>>,
    budget: usize,
}

impl ContentCache {
    fn new() -> Self {
        ContentCache {
            decoded: super::Table::new(),
            budget: CONTENT_BUDGET,
        }
    }

    /// The decoded bytes of the stream that `n g R` names, or `None` when the reference is stale,
    /// absent, or refuses. The generation is checked before the cache, so a stale reference never
    /// receives the bytes cached for the current object with the same number.
    fn stream(&mut self, doc: &Document, n: u32, g: u16) -> Option<std::rc::Rc<Vec<u8>>> {
        doc.ref_object(n, g)?;
        if let Some(done) = self.decoded.get(&n) {
            return done.clone();
        }
        let out = match doc.object(n) {
            Some(Object::Stream(d, raw)) => {
                let cap = self.budget.min(super::decode::MAX_DECODED);
                let resolved = super::decode::with_resolved_parms(d, &|pn, pg| {
                    doc.ref_object(pn, pg).cloned()
                });
                let out = super::decode::decode_within(&resolved, raw, cap);
                let charge = match &out {
                    Some(v) => v.len(),
                    None if super::decode::inflates(d) => cap,
                    None => 0,
                };
                self.budget = self.budget.saturating_sub(charge);
                out.map(std::rc::Rc::new)
            }
            _ => None,
        };
        self.decoded.put(n, out.clone());
        out
    }
}

/// The text-positioning state — the text matrix reduced to its h/v scale + pen position, the spacing
/// params, and the **previous run's end-x**. A space is emitted only when a run opens a real gap past
/// its predecessor (`x − end_x > ¼ em`): the radius-1 **edge read** (`os/.../Web.lean` `sweep`,   CITATION-EXEMPT: an elided path, not a real one — see `proof/Substrate/Algebra/Web/Web.lean`
/// `sweep_depth_is_radius`), NOT a pointwise per-operand guess (which provably dies). Newlines come
/// from genuine vertical moves. Each op O(1), each show O(run len) — no sort, no search.
/// One laid-out line — the joined text plus its font signals AND its **segments**: each positioned run
/// `(x, byte-offset into `text`)`. The segments are the cell candidates; a table is recovered by
/// clustering their x-positions into columns (the geometry's grid DAG, not a parse).
#[derive(Clone)]
struct Line {
    text: String,
    size: f64,
    bold: bool,
    y: f64,
    segs: Vec<(f64, f64, usize, bool)>,
}

/// A single native text-show string, before line coalescing or inserted layout spaces.
/// Text follows the existing native CMap decoder, not a promise of perfect encoding.
#[derive(Debug, Clone, PartialEq)]
pub struct NativeTextRun {
    pub ordinal: usize,
    pub text: String,
    /// True only if every complete code is represented by the existing font map.
    pub mapped: bool,
    /// Supported horizontal page-user-space placement; not an ink bounding box.
    pub placement: Option<NativeTextPlacement>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NativeTextPlacement {
    /// Page user coordinates before page display rotation and crop.
    /// Parser pen start; only explicit_x is directly positioned by a text operator.
    pub x: f64,
    /// Raised baseline (including Ts), not glyph top or bottom.
    pub baseline_y: f64,
    pub explicit_x: bool,
    pub font_size: f64,
    pub text_rise: f64,
    /// Text em scale in page user units, not glyph height.
    pub vertical_em: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeTextRunError {
    Page,
    Budget,
    UnsupportedForm,
}

struct SourceCapture {
    runs: Vec<NativeTextRun>,
    max_runs: usize,
    max_bytes: usize,
    bytes: usize,
    error: Option<NativeTextRunError>,
    rise: f64,
    axis_aligned: bool,
    inside_text: bool,
    explicit_x: bool,
    fresh_frame: bool,
    // Graphics-state fields legacy layout did not restore: font, size, Tc, Tw, Tz, TL, Ts.
    untrusted: u8,
}
impl SourceCapture {
    fn new(max_runs: usize, max_bytes: usize) -> Self {
        Self {
            runs: Vec::new(),
            max_runs,
            max_bytes,
            bytes: 0,
            error: None,
            rise: 0.,
            axis_aligned: true,
            inside_text: false,
            explicit_x: true,
            fresh_frame: true,
            untrusted: 0,
        }
    }
}

/// Direct PDF page-content observations. Even a complete token scan is not
/// proof of visible pixels, glyph ink bounds, or complete native extraction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativePagePaintEvidence {
    pub page_object: u32,
    pub decoded_content_bytes: usize,
    pub tokens: usize,
    pub vector_paint_ops: usize,
    pub curve_ops: usize,
    pub text_show_ops: usize,
    pub clip_ops: usize,
    pub shading_ops: usize,
    pub direct_image_ops: usize,
    pub unresolved_xobject_ops: usize,
    pub inline_image_encountered: bool,
    pub scan_complete: bool,
}
impl Default for NativePagePaintEvidence {
    fn default() -> Self {
        Self {
            page_object: 0,
            decoded_content_bytes: 0,
            tokens: 0,
            vector_paint_ops: 0,
            curve_ops: 0,
            text_show_ops: 0,
            clip_ops: 0,
            shading_ops: 0,
            direct_image_ops: 0,
            unresolved_xobject_ops: 0,
            inline_image_encountered: false,
            scan_complete: true,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativePagePaintError {
    Page,
    Budget,
    ContentUnavailable,
}

// The strict paint API and optional graph source capture use one observer,
// with no second scan of tokens when mounted in the native interpreter.
struct PaintFold {
    evidence: NativePagePaintEvidence,
    last_name: Option<String>,
    max_tokens: usize,
    over_budget: bool,
}
impl PaintFold {
    fn new(page_object: u32, decoded_content_bytes: usize, max_tokens: usize) -> Self {
        Self {
            evidence: NativePagePaintEvidence {
                page_object,
                decoded_content_bytes,
                ..Default::default()
            },
            last_name: None,
            max_tokens,
            over_budget: false,
        }
    }
    fn push(&mut self, tok: &Tok, images: &Table<String, u32>) {
        if !self.evidence.scan_complete {
            return;
        }
        let e = &mut self.evidence;
        e.tokens += 1;
        if e.tokens > self.max_tokens {
            self.over_budget = true;
            e.scan_complete = false;
            return;
        }
        match tok {
            Tok::Name(name) => self.last_name = Some(name.clone()),
            Tok::Kw(op) => {
                match op.as_str() {
                    "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" => {
                        e.vector_paint_ops += 1
                    }
                    "c" | "v" | "y" => e.curve_ops += 1,
                    "Tj" | "TJ" | "'" | "\"" => e.text_show_ops += 1,
                    "W" | "W*" => e.clip_ops += 1,
                    "sh" => e.shading_ops += 1,
                    "Do" => {
                        if self
                            .last_name
                            .as_ref()
                            .is_some_and(|n| images.get(n).is_some())
                        {
                            e.direct_image_ops += 1
                        } else {
                            e.unresolved_xobject_ops += 1
                        }
                    }
                    "BI" => {
                        e.inline_image_encountered = true;
                        e.scan_complete = false;
                    }
                    _ => {}
                }
                self.last_name = None;
            }
            _ => self.last_name = None,
        }
    }
}

struct Pen {
    source: Option<SourceCapture>,
    lines: Vec<Line>,
    cur: String,
    cur_size: f64,
    cur_bold_n: usize,
    cur_n: usize,
    cur_y: f64,
    cur_segs: Vec<(f64, f64, usize, bool)>,
    x: f64,
    y: f64,
    lx: f64,
    ly: f64,
    end_x: f64,
    last_y: f64,
    started: bool,
    fs: f64,
    a: f64,
    d: f64,
    tc: f64,
    tw: f64,
    tz: f64,
    leading: f64,
    /// The one-em scales of the previous run, horizontal and vertical (see `show`).
    last_sh: f64,
    last_sv: f64,
    /// A text object just opened on the line in progress: the previous run's end-x is not known to be
    /// exact across the break, so a font without widths gets a word space here.
    bt_break: bool,
    /// The CTM in force at the last `BT`, in full: `[a b c d e f]`. Text positions are moved into
    /// user space with it, so text drawn under a different `cm` translation sits where it does on the
    /// page — and so a page whose `cm` carries a rotation is placed rotated instead of flattened.
    bt: [f64; 6],
    /// `(cos θ, sin θ)` of the page's text rotation, applied *inverted* to every user-space point.
    ///
    /// A scanned page is routinely a few degrees off square and a landscape table is drawn rotated;
    /// with the rotation left in, every glyph's `y` drifts along the baseline, so one line lands on
    /// many `y` values and the row clustering interleaves it with its neighbours. Unrotating on the
    /// way in keeps everything downstream (rows, columns, tables) axis-aligned and unchanged code.
    /// θ is taken from the first `BT` that shows text: one page, one orientation.
    unrot: Option<(f64, f64)>,
}
impl Pen {
    fn new() -> Pen {
        Pen {
            source: None,
            lines: Vec::new(),
            cur: String::new(),
            cur_size: 0.0,
            cur_bold_n: 0,
            cur_n: 0,
            cur_y: 0.0,
            cur_segs: Vec::new(),
            x: 0.0,
            y: 0.0,
            lx: 0.0,
            ly: 0.0,
            end_x: 0.0,
            last_y: 0.0,
            started: false,
            fs: 1.0,
            a: 1.0,
            d: 1.0,
            tc: 0.0,
            tw: 0.0,
            tz: 1.0,
            leading: 0.0,
            last_sh: 0.0,
            last_sv: 0.0,
            bt_break: false,
            bt: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            unrot: None,
        }
    }
    /// Flush the line, carrying its font size (heading signal), bold flag, baseline y, and segments.
    fn flush(&mut self) {
        if !self.cur.is_empty() {
            let bold = self.cur_n > 0 && self.cur_bold_n * 2 >= self.cur_n;
            self.lines.push(Line {
                text: std::mem::take(&mut self.cur),
                size: self.cur_size,
                bold,
                y: self.cur_y,
                segs: std::mem::take(&mut self.cur_segs),
            });
        }
        self.cur_size = 0.0;
        self.cur_bold_n = 0;
        self.cur_n = 0;
        self.cur_segs.clear();
    }
    /// Show a run (`Tj` string, or `TJ` strings + kern numbers). Two edge signals, kept separate so
    /// width-estimate drift can't manufacture spaces:
    /// * **within a run** — the kern number is the *exact* inter-glyph displacement; `−k/1000 > ¼ em`
    ///   is a space (no width estimate involved).
    /// * **between runs** — at the run's first glyph, the gap `x − prev_end_x` (estimated end vs the
    ///   reposition's exact start) opens a space past a conservative threshold; one word's width error
    ///   is small, and long-run drift is never checked here (only the first glyph is).
    ///
    /// A text-space point in the page frame: through the CTM at `BT`, then un-rotated by the page's
    /// text rotation when it has one (see `unrot`). Identity for an unrotated page.
    fn page_point(&self, x: f64, y: f64) -> (f64, f64) {
        let m = &self.bt;
        let ux = m[0] * x + m[2] * y + m[4];
        let uy = m[1] * x + m[3] * y + m[5];
        match self.unrot {
            None => (ux, uy),
            Some((cos, sin)) => (ux * cos + uy * sin, -ux * sin + uy * cos),
        }
    }

    /// A vertical move since the last glyph is a newline. The pen advances by each glyph's `/Widths`.
    fn show(&mut self, elems: &[Tok], font: Option<&CMap>) {
        let sh = self.fs * self.a * self.tz; // one em → user-space (horizontal)
        let sv = self.fs * self.d; // one em → user-space (vertical), for the line-break test
                                   // A vertical move is a new line only past half the larger of this run's and the previous run's
                                   // em, so a raised label of a smaller size stays on its line.
        let line_em = 0.5 * sv.abs().max(self.last_sv.abs());
        self.last_sv = sv;
        // between-run gap: a word space. Exact widths leave little drift, and an interword space in
        // a 10pt Latin Modern font measures about 0.27 em (2.73 pt), so the bar is 0.15 em. The em is
        // the larger of this run's and the previous run's, so a small raised label (a 7pt exponent
        // after 10pt text) does not read a space it does not have.
        let thr = 0.15 * sh.abs().max(self.last_sh.abs()).max(1e-6);
        self.last_sh = sh;
        // The between-run width-gap is trustworthy only when this font declares its widths (`/Widths`,
        // or a Type0 font's `/W`), so end-x is exact. Without them the end-x would drift and fabricate
        // gaps; those fonts fall back to the exact signals (kern + explicit space).
        let has_w = font.is_some_and(|c| c.widths);
        let mut first = true; // first glyph of THIS run carries the between-run edge
        let mut pending = false; // an exact kern gap awaiting the next glyph
        for el in elems {
            match el {
                Tok::Num(k) => {
                    if let Some(source) = self.source.as_mut() {
                        source.explicit_x = false;
                    }
                    self.x += -(k / 1000.0) * sh; // +k moves left (tighter), −k opens a gap
                    if -(k / 1000.0) > 0.18 {
                        pending = true;
                    }
                }
                Tok::Str(s) => {
                    let mut big = false;
                    if self.started && first && (self.y - self.last_y).abs() > line_em {
                        self.flush(); // new line
                    } else if self.started && !self.cur.is_empty() && !self.cur.ends_with(' ') {
                        let gap = self.x - self.end_x;
                        if first && self.bt_break && !has_w {
                            self.cur.push(' ');
                        } else if first && has_w && gap > 0.45 * sh.abs() {
                            self.cur.push(' ');
                            big = true;
                        }
                        // COLUMN gap
                        else if (first && has_w && gap > thr) || pending {
                            self.cur.push(' ');
                        } // word gap
                    }
                    // A segment per positioned run (every Tj/TJ), flagged `big` if a column gap preceded
                    // it: the rules-grid path uses all positions, the text-column path only the big ones.
                    if first || self.cur_segs.is_empty() {
                        let (ux, _) = self.page_point(self.x, self.y);
                        self.cur_segs.push((ux, ux, self.cur.len(), big));
                    }
                    pending = false;
                    first = false;
                    self.bt_break = false;
                    let source_start = self.cur.len();
                    match font {
                        Some(c) => self.cur.push_str(&c.decode(s)),
                        None => self.cur.push_str(&decode_str(s)),
                    }
                    if let Some(source) = self.source.as_mut() {
                        if source.error.is_none() {
                            let text = &self.cur[source_start..];
                            if source.runs.len() >= source.max_runs
                                || text.len() > source.max_bytes.saturating_sub(source.bytes)
                            {
                                source.error = Some(NativeTextRunError::Budget);
                            } else {
                                let m = self.bt;
                                let y = self.y + self.d * source.rise;
                                let x = m[0] * self.x + m[4];
                                let baseline_y = m[3] * y + m[5];
                                let vertical_em = (m[3] * self.fs * self.d).abs();
                                let placement = (source.axis_aligned
                                    && source.inside_text
                                    && font.is_some_and(|f| f.horizontal)
                                    && source.fresh_frame
                                    && source.untrusted & (2 | 64) == 0
                                    && (source.explicit_x || source.untrusted & (4 | 8 | 16) == 0)
                                    && m[1] == 0.
                                    && m[2] == 0.
                                    && self.a != 0.
                                    && self.d != 0.
                                    && self.fs > 0.
                                    && vertical_em > 0.
                                    && [x, baseline_y, vertical_em, source.rise]
                                        .iter()
                                        .all(|v| v.is_finite()))
                                .then_some(NativeTextPlacement {
                                    x,
                                    baseline_y,
                                    explicit_x: source.explicit_x,
                                    font_size: self.fs,
                                    text_rise: source.rise,
                                    vertical_em,
                                });
                                let mapped = source.untrusted & 1 == 0
                                    && font.is_some_and(|c| c.all_codes_mapped(s));
                                source.bytes += text.len();
                                source.runs.push(NativeTextRun {
                                    ordinal: source.runs.len(),
                                    text: text.to_string(),
                                    mapped,
                                    placement,
                                });
                            }
                        }
                        source.explicit_x = false;
                    }
                    let (em, nch, nsp) = match font {
                        Some(c) => c.run_metrics(s),
                        None => {
                            let n = s.len();
                            (n as f64 * 0.5, n, 0)
                        }
                    };
                    self.x += em * sh
                        + nch as f64 * self.tc * self.a * self.tz
                        + nsp as f64 * self.tw * self.a * self.tz;
                    let (uend, _) = self.page_point(self.x, self.y);
                    if let Some(last) = self.cur_segs.last_mut() {
                        last.1 = uend;
                    } // the run's end-x (its extent)
                    self.cur_size = self.cur_size.max((self.fs * self.d).abs()); // the line's font size (heading signal)
                    self.cur_n += nch;
                    if font.is_some_and(|c| c.bold) {
                        self.cur_bold_n += nch;
                    } // bold fraction
                    self.end_x = self.x;
                    self.last_y = self.y;
                    self.cur_y = self.page_point(self.x, self.y).1;
                    self.started = true;
                }
                _ => {}
            }
        }
    }
}

/// The content-stream **text accumulator**, geometry-aware. Tracks the text matrix (`Tm`/`Td`/`TD`/
/// `T*`) and font/spacing state; `Tj`/`TJ`/`'`/`"` show runs through [`Pen::show`], which reads the
/// inter-run gap (the edge) to place spaces and the vertical move to break lines. Document order is
/// the stream order — no sort, no binary search.
/// A Form XObject a page paints with `Do`: its decoded content, and its own fonts and images when it
/// has `/Resources` (otherwise the page's are used).
struct FormText {
    content: std::rc::Rc<Vec<u8>>,
    own: Option<(Table<String, CMap>, Table<String, u32>)>,
    /// The form's `/Matrix` (form space to user space); the identity when absent or malformed.
    matrix: [f64; 6],
}

/// A `/Matrix` array of six numbers, or the identity when it is absent or not six numbers.
fn form_matrix(d: &Dict) -> [f64; 6] {
    const IDENTITY: [f64; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let Some(Object::Array(items)) = d.get(&"Matrix".to_string()) else {
        return IDENTITY;
    };
    let nums: Vec<f64> = items
        .iter()
        .filter_map(|o| match o {
            Object::Int(n) => Some(*n as f64),
            Object::Real(r) => Some(*r),
            _ => None,
        })
        .collect();
    match <[f64; 6]>::try_from(nums.as_slice()) {
        Ok(m) if m.iter().all(|v| v.is_finite()) => m,
        _ => IDENTITY,
    }
}

/// Map a form's lines from form space into the frame the page's own text is laid out in.
fn place_form_lines(lines: &mut [Line], m: &[f64; 6]) {
    for l in lines {
        let x0 = l.segs.first().map_or(0.0, |s| s.0);
        let y = l.y;
        l.y = m[1] * x0 + m[3] * y + m[5];
        for seg in &mut l.segs {
            seg.0 = m[0] * seg.0 + m[2] * y + m[4];
            seg.1 = m[0] * seg.1 + m[2] * y + m[4];
        }
    }
}

fn extract_text(
    content: &[u8],
    fonts: &Table<String, CMap>,
    imgs: &Table<String, u32>,
    forms: &Table<String, FormText>,
) -> Vec<Line> {
    extract_text_collect(content, fonts, imgs, forms, None, None, None).0
}
fn extract_text_collect(
    content: &[u8],
    fonts: &Table<String, CMap>,
    imgs: &Table<String, u32>,
    forms: &Table<String, FormText>,
    source: Option<SourceCapture>,
    mut rules: Option<&mut RuleFold>,
    mut paint: Option<&mut PaintFold>,
) -> (Vec<Line>, Option<SourceCapture>) {
    let mut p = Pen::new();
    p.source = source;
    let mut source_stack = Vec::new();
    // The CTM (`cm`/`q`/`Q`), tracked only to place Form XObjects: page text is laid out in text
    // space, so a form's lines are mapped relative to the CTM in force at the last `BT`.
    let mut ctm = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut ctm_stack: Vec<[f64; 6]> = Vec::new();
    let mut text_ctm = ctm;
    let mut font: Option<&CMap> = None; // the current font's CMap, set by Tf (the Map face)
    let mut ops: Vec<Tok> = Vec::new();
    let mut nums: Vec<f64> = Vec::new();
    let mut lex = Lex::new(content);
    while let Some(t) = lex.next() {
        if let Some(r) = rules.as_deref_mut() {
            r.push(&t)
        }
        if let Some(paint) = paint.as_deref_mut() {
            paint.push(&t, imgs)
        }

        if let Tok::Kw(op) = &t {
            nums.clear();
            nums.extend(ops.iter().filter_map(num));
            let last_str = || ops.iter().rev().find(|t| matches!(t, Tok::Str(_)));
            if let Some(source) = p.source.as_mut() {
                source.fresh_frame = ctm == text_ctm;
            }
            match op.as_str() {
                "cm" if nums.len() >= 6 => {
                    let n = nums.len();
                    ctm = matmul(
                        &[
                            nums[n - 6],
                            nums[n - 5],
                            nums[n - 4],
                            nums[n - 3],
                            nums[n - 2],
                            nums[n - 1],
                        ],
                        &ctm,
                    );
                }
                "q" => {
                    ctm_stack.push(ctm);
                    if let Some(source) = p.source.as_ref() {
                        source_stack.push((
                            source.rise,
                            p.fs,
                            p.tc,
                            p.tw,
                            p.tz,
                            p.leading,
                            font.map(|f| f as *const CMap),
                            source.untrusted,
                        ));
                    }
                }
                "Q" => {
                    if let Some(c) = ctm_stack.pop() {
                        ctm = c;
                    }
                    if let Some(source) = p.source.as_mut() {
                        if let Some((rise, fs, tc, tw, tz, leading, saved_font, untrusted)) =
                            source_stack.pop()
                        {
                            // Existing layout parser doesn't restore these text parameters: refuse placement
                            // if that omission would change source geometry or its decoded font identity.
                            source.untrusted = untrusted
                                | u8::from(saved_font != font.map(|f| f as *const CMap))
                                | (u8::from(fs != p.fs) << 1)
                                | (u8::from(tc != p.tc) << 2)
                                | (u8::from(tw != p.tw) << 3)
                                | (u8::from(tz != p.tz) << 4)
                                | (u8::from(leading != p.leading) << 5);
                            source.rise = rise;
                        } else {
                            source.untrusted = 127;
                        }
                    }
                }
                "BT" => {
                    // Writers that wrap every span in its own BT..ET (tagged PDF, Word, Acrobat) put one
                    // line in many text objects. A text object that opens under the same CTM as the last
                    // one continues the line: the pen keeps it, and the baseline test in `show` decides
                    // whether this run starts a new one. A different CTM is a different frame, so the
                    // line ends here.
                    if ctm != text_ctm {
                        p.flush();
                        p.started = false;
                    }
                    p.bt_break = p.started;
                    text_ctm = ctm;
                    p.bt = ctm;
                    if p.unrot.is_none() && (ctm[1].abs() > 1e-9 || ctm[2].abs() > 1e-9) {
                        // The baseline direction of the text this CTM will draw.
                        let theta = ctm[1].atan2(ctm[0]);
                        p.unrot = Some((theta.cos(), theta.sin()));
                    }
                    p.x = 0.0;
                    p.y = 0.0;
                    p.lx = 0.0;
                    p.ly = 0.0;
                    p.a = 1.0;
                    p.d = 1.0;
                    if let Some(source) = p.source.as_mut() {
                        source.axis_aligned = true;
                        source.inside_text = true;
                        source.explicit_x = true;
                        source.fresh_frame = true;
                    }
                }
                "ET" => {
                    if let Some(source) = p.source.as_mut() {
                        source.inside_text = false;
                    }
                }
                "Tf" => {
                    if let Some(Tok::Name(n)) = ops.iter().find(|t| matches!(t, Tok::Name(_))) {
                        font = fonts.get(n);
                        if let Some(source) = p.source.as_mut() {
                            source.untrusted &= !1;
                        }
                    }
                    if let Some(sz) = nums.last() {
                        p.fs = *sz;
                        if let Some(source) = p.source.as_mut() {
                            source.untrusted &= !2;
                        }
                    }
                }
                "Tc" => {
                    if let Some(v) = nums.last() {
                        p.tc = *v;
                        if let Some(source) = p.source.as_mut() {
                            source.untrusted &= !4;
                        }
                    }
                }
                "Tw" => {
                    if let Some(v) = nums.last() {
                        p.tw = *v;
                        if let Some(source) = p.source.as_mut() {
                            source.untrusted &= !8;
                        }
                    }
                }
                "Tz" => {
                    if let Some(v) = nums.last() {
                        p.tz = *v / 100.0;
                        if let Some(source) = p.source.as_mut() {
                            source.untrusted &= !16;
                        }
                    }
                }
                "TL" => {
                    if let Some(v) = nums.last() {
                        p.leading = *v;
                        if let Some(source) = p.source.as_mut() {
                            source.untrusted &= !32;
                        }
                    }
                }
                "Ts" => {
                    // Record explicit text rise for source runs only. Never change legacy layout.
                    if let Some(source) = p.source.as_mut() {
                        if nums.len() == 1 && nums[0].is_finite() {
                            source.rise = nums[0];
                            source.untrusted &= !64;
                        } else {
                            source.untrusted |= 64;
                        }
                    }
                }
                "Tm" => {
                    if nums.len() >= 6 {
                        p.a = nums[0];
                        p.d = nums[3];
                        p.lx = nums[4];
                        p.ly = nums[5];
                        p.x = nums[4];
                        p.y = nums[5];
                        if let Some(source) = p.source.as_mut() {
                            source.axis_aligned = nums.len() == 6
                                && nums[1] == 0.
                                && nums[2] == 0.
                                && nums.iter().all(|v| v.is_finite());
                            source.explicit_x = true;
                        }
                    } else if let Some(source) = p.source.as_mut() {
                        source.axis_aligned = false;
                    }
                }
                "Td" | "TD" => {
                    if nums.len() >= 2 {
                        let (tx, ty) = (nums[nums.len() - 2], nums[nums.len() - 1]);
                        p.lx += p.a * tx;
                        p.ly += p.d * ty;
                        p.x = p.lx;
                        p.y = p.ly;
                        if let Some(source) = p.source.as_mut() {
                            source.explicit_x = true;
                        }
                        if op.as_str() == "TD" {
                            p.leading = -ty;
                            if let Some(source) = p.source.as_mut() {
                                source.untrusted &= !32;
                            }
                        }
                    } else if let Some(source) = p.source.as_mut() {
                        source.axis_aligned = false;
                    }
                }
                "T*" => {
                    if let Some(source) = p.source.as_mut() {
                        source.explicit_x = true;
                    }
                    if let Some(source) = p.source.as_mut() {
                        if source.untrusted & 32 != 0 {
                            source.axis_aligned = false;
                        }
                    }
                    p.ly += p.d * (-p.leading);
                    p.x = p.lx;
                    p.y = p.ly;
                }
                "Tj" => {
                    if let Some(s) = last_str() {
                        p.show(std::slice::from_ref(s), font);
                    }
                }
                "TJ" => {
                    p.show(&ops, font);
                }
                "'" => {
                    if let Some(source) = p.source.as_mut() {
                        source.explicit_x = true;
                    }
                    if let Some(source) = p.source.as_mut() {
                        if source.untrusted & 32 != 0 {
                            source.axis_aligned = false;
                        }
                    }
                    p.ly += p.d * (-p.leading);
                    p.x = p.lx;
                    p.y = p.ly;
                    if let Some(s) = last_str() {
                        p.show(std::slice::from_ref(s), font);
                    }
                }
                "\"" => {
                    if let Some(source) = p.source.as_mut() {
                        source.explicit_x = true;
                    }
                    if nums.len() >= 2 {
                        p.tw = nums[0];
                        p.tc = nums[1];
                        if let Some(source) = p.source.as_mut() {
                            source.untrusted &= !(4 | 8);
                        }
                    }
                    if let Some(source) = p.source.as_mut() {
                        if source.untrusted & 32 != 0 {
                            source.axis_aligned = false;
                        }
                    }
                    p.ly += p.d * (-p.leading);
                    p.x = p.lx;
                    p.y = p.ly;
                    if let Some(s) = last_str() {
                        p.show(std::slice::from_ref(s), font);
                    }
                }
                // Do: paint an XObject. If it names an image, drop an image marker at THIS point in the
                // document flow (the picture's reading-order position) — markdown() renders it `![](…)`.
                "Do" => {
                    if let Some(Tok::Name(n)) = ops.iter().rev().find(|t| matches!(t, Tok::Name(_)))
                    {
                        if let Some(form) = forms.get(n) {
                            if let Some(source) = p.source.as_mut() {
                                source.error = Some(NativeTextRunError::UnsupportedForm);
                            }
                            // A form's text is laid out at its paint point, with its own fonts (or the
                            // page's). Forms are not nested: the empty table ends the recursion.
                            let (ff, fi) = match &form.own {
                                Some((f, i)) => (f, i),
                                None => (fonts, imgs),
                            };
                            p.flush();
                            let mut inner = extract_text(&form.content, ff, fi, &Table::new());
                            // Form space -> user space at this paint point -> the page-text frame.
                            let user = matmul(&form.matrix, &ctm);
                            place_form_lines(&mut inner, &user);
                            p.lines.extend(inner);
                            p.started = false;
                        } else if let Some(obj) = imgs.get(n) {
                            p.flush();
                            p.lines.push(Line {
                                text: format!("\u{0}{}", obj),
                                size: 0.0,
                                bold: false,
                                y: p.page_point(p.x, p.y).1,
                                segs: Vec::new(),
                            });
                            p.started = false;
                        }
                    }
                }
                _ => {}
            }
            ops.clear();
        } else {
            ops.push(t);
        }
    }
    p.flush();
    (p.lines, p.source)
}

// ── the glyph→unicode decode: the font's /ToUnicode CMap IS the Map face (code → unicode), O(1) get.
//    `meaningOf` with the cmap as the applicative — no per-format branch, just another `get`. ──

use super::Table;

/// cp1252's 0x80–0x9F block: the only range where `/WinAnsiEncoding` differs from Latin-1. Every
/// other byte is its own code point, which the Latin-1 fallback already handles.
const WIN_ANSI_HIGH: [(u32, &str); 27] = [
    (0x80, "\u{20AC}"),
    (0x82, "\u{201A}"),
    (0x83, "\u{0192}"),
    (0x84, "\u{201E}"),
    (0x85, "\u{2026}"),
    (0x86, "\u{2020}"),
    (0x87, "\u{2021}"),
    (0x88, "\u{02C6}"),
    (0x89, "\u{2030}"),
    (0x8A, "\u{0160}"),
    (0x8B, "\u{2039}"),
    (0x8C, "\u{0152}"),
    (0x8E, "\u{017D}"),
    (0x91, "\u{2018}"),
    (0x92, "\u{2019}"),
    (0x93, "\u{201C}"),
    (0x94, "\u{201D}"),
    (0x95, "\u{2022}"),
    (0x96, "\u{2013}"),
    (0x97, "\u{2014}"),
    (0x98, "\u{02DC}"),
    (0x99, "\u{2122}"),
    (0x9A, "\u{0161}"),
    (0x9B, "\u{203A}"),
    (0x9C, "\u{0153}"),
    (0x9E, "\u{017E}"),
    (0x9F, "\u{0178}"),
];

/// `/StandardEncoding`'s departures from Latin-1 that matter for extraction: the quote glyphs (where
/// 0x27/0x60 are `quoteright`/`quoteleft`) and the punctuation at 0xA4–0xD0. The accent glyphs in
/// that block are combining marks in this encoding and are left to the fallback on purpose.
const STANDARD_DIFF: [(u32, &str); 10] = [
    (0x27, "\u{2019}"),
    (0x60, "\u{2018}"),
    (0xA4, "\u{2044}"),
    (0xA6, "\u{0192}"),
    (0xAA, "\u{201C}"),
    (0xB1, "\u{2013}"),
    (0xB7, "\u{2022}"),
    (0xBA, "\u{201D}"),
    (0xBC, "\u{2026}"),
    (0xD0, "\u{2014}"),
];

/// A font's code→unicode decode: two Map faces (the `/ToUnicode` cmap and the `/Encoding /Differences`
/// glyph map) + the code byte-width. Decode is `get` per code (O(1)): ToUnicode first, then Encoding.
pub struct CMap {
    map: Table<u32, String>,
    enc: Table<u32, String>,
    /// The `/Encoding` **base face**, the third map and the one under `enc`: a `/WinAnsiEncoding` or
    /// `/StandardEncoding` name is the table a code decodes through when neither `/ToUnicode` nor
    /// `/Differences` speaks for it. Built once per font from the same `put`/`get` table as the other
    /// two, so the decode stays one `get` per code.
    base: Table<u32, String>,
    width: usize,
    /// code → glyph advance (1000-em units), the `/Widths` Map face — built once, `get` per code.
    /// This is what makes a run's **end-x** real, so the inter-run gap (the edge) can be read.
    adv: Table<u32, i64>,
    dw: i64,
    /// Whether the font declares widths (`/Widths` or a CIDFont `/W`), so `adv` gives end-x exactly.
    widths: bool,
    /// Source-run placement qualified only for simple horizontal or Identity-H fonts.
    horizontal: bool,
    /// is this a bold font? (BaseFont name or FontDescriptor ForceBold/FontWeight) — a heading signal.
    bold: bool,
}
impl CMap {
    fn all_codes_mapped(&self, bytes: &[u8]) -> bool {
        let w = self.width.max(1);
        bytes.len() % w == 0
            && w <= 4
            && bytes.chunks_exact(w).all(|raw| {
                let code = raw.iter().fold(0u32, |acc, &b| (acc << 8) | u32::from(b));
                self.map.get(&code).is_some()
                    || self.enc.get(&code).is_some()
                    || self.base.get(&code).is_some()
            })
    }
    /// Decode a PDF text string by reading `width`-byte codes and `get`-ing each (O(1) per code).
    fn decode(&self, bytes: &[u8]) -> String {
        let w = self.width.max(1);
        let mut out = String::new();
        let mut i = 0;
        while i < bytes.len() {
            let mut code = 0u32;
            for j in 0..w {
                if i + j < bytes.len() {
                    code = (code << 8) | bytes[i + j] as u32;
                }
            }
            i += w;
            match self
                .map
                .get(&code)
                .or_else(|| self.enc.get(&code))
                .or_else(|| self.base.get(&code))
            {
                Some(s) => out.push_str(s),
                None => {
                    if w == 1 && code >= 0x20 {
                        out.push(code as u8 as char); // fallback: Latin-1 (printable only)
                    }
                }
            }
        }
        out
    }

    /// **Run metrics for the edge read:** sum the glyph advances (in em units, `Σ width/1000`) and
    /// count chars + spaces. The caller scales by `fs·a·tz` (+ `tc`/`tw` spacing) to get the run's
    /// user-space width, hence its **end-x** — so the gap to the next run can be measured. `get` per
    /// code against the `/Widths` Map face (O(1)/code); empty widths fall back to a half-em default.
    fn run_metrics(&self, bytes: &[u8]) -> (f64, usize, usize) {
        let w = self.width.max(1);
        let (mut em, mut nchars, mut nspaces) = (0.0f64, 0usize, 0usize);
        let mut i = 0;
        while i < bytes.len() {
            let mut code = 0u32;
            for j in 0..w {
                if i + j < bytes.len() {
                    code = (code << 8) | bytes[i + j] as u32;
                }
            }
            i += w;
            let gw = *self.adv.get(&code).unwrap_or(&self.dw);
            em += gw as f64 / 1000.0;
            nchars += 1;
            if code == 32 {
                nspaces += 1;
            }
        }
        (em, nchars, nspaces)
    }
}

/// glyph name → unicode, the **Adobe Glyph List algorithm**. Try the whole name (`base_glyph`); else
/// the name is a ligature/variant: split on `_` into components, strip each component's `.variant`
/// suffix (`.oldstyle`/`.sc`/`.a` — oldstyle figures, small caps, alternates), map each base, join.
/// So `f_l`→"fl", `five.oldstyle`→"5", `T_h`→"Th", `f_f_i`→"ffi". Resolution is per glyph name at the
/// one-time `encoding_map` build (the prepare); the result fills the `enc` Map face, decode stays `get`.
fn glyph_to_unicode(name: &str) -> Option<String> {
    if let Some(s) = base_glyph(name) {
        return Some(s);
    }
    let mut out = String::new();
    let mut any = false;
    for comp in name.split('_') {
        let core = comp.split('.').next().unwrap_or(comp); // drop the .variant suffix
        if let Some(s) = base_glyph(core) {
            out.push_str(&s);
            any = true;
        }
    }
    if any {
        Some(out)
    } else {
        None
    }
}

/// The base glyph-name lookup: `/uniXXXX`, single ASCII letters (the name IS the char), digit names,
/// and the standard punctuation/ligature/accent names. The `/Encoding /Differences` Map value side.
fn base_glyph(name: &str) -> Option<String> {
    if let Some(h) = name.strip_prefix("uni") {
        if h.len() >= 4 {
            if let Ok(cp) = u32::from_str_radix(&h[..4], 16) {
                return char::from_u32(cp).map(|c| c.to_string());
            }
        }
    }
    if let Some(h) = name.strip_prefix('u') {
        if (4..=6).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_hexdigit()) {
            if let Ok(cp) = u32::from_str_radix(h, 16) {
                return char::from_u32(cp).map(|c| c.to_string());
            }
        }
    }
    if name.len() == 1 {
        let c = name.as_bytes()[0];
        if c.is_ascii_graphic() {
            return Some((c as char).to_string());
        }
    }
    let s: &str = match name {
        "zero" => "0",
        "one" => "1",
        "two" => "2",
        "three" => "3",
        "four" => "4",
        "five" => "5",
        "six" => "6",
        "seven" => "7",
        "eight" => "8",
        "nine" => "9",
        "space" => " ",
        "period" => ".",
        "comma" => ",",
        "colon" => ":",
        "semicolon" => ";",
        "exclam" => "!",
        "question" => "?",
        "quotesingle" => "'",
        "quotedbl" => "\"",
        "grave" => "`",
        "hyphen" | "minus" | "sfthyphen" => "-",
        "underscore" => "_",
        "slash" => "/",
        "backslash" => "\\",
        "parenleft" => "(",
        "parenright" => ")",
        "bracketleft" => "[",
        "bracketright" => "]",
        "braceleft" => "{",
        "braceright" => "}",
        "bar" => "|",
        "asciitilde" => "~",
        "asciicircum" => "^",
        "at" => "@",
        "numbersign" => "#",
        "dollar" => "$",
        "percent" => "%",
        "ampersand" => "&",
        "asterisk" => "*",
        "plus" => "+",
        "equal" => "=",
        "less" => "<",
        "greater" => ">",
        "quoteleft" => "\u{2018}",
        "quoteright" => "\u{2019}",
        "quotedblleft" => "\u{201C}",
        "quotedblright" => "\u{201D}",
        "endash" => "\u{2013}",
        "emdash" => "\u{2014}",
        "bullet" => "\u{2022}",
        "ellipsis" => "\u{2026}",
        "periodcentered" => "\u{00B7}",
        "dagger" => "\u{2020}",
        "daggerdbl" => "\u{2021}",
        "section" => "\u{00A7}",
        "paragraph" => "\u{00B6}",
        "degree" => "\u{00B0}",
        "trademark" => "\u{2122}",
        "copyright" => "\u{00A9}",
        "registered" => "\u{00AE}",
        "currency" => "\u{00A4}",
        "cent" => "\u{00A2}",
        "sterling" => "\u{00A3}",
        "euro" => "\u{20AC}",
        "yen" => "\u{00A5}",
        "guilsinglleft" => "\u{2039}",
        "guilsinglright" => "\u{203A}",
        "guillemotleft" => "\u{00AB}",
        "guillemotright" => "\u{00BB}",
        "fi" => "fi",
        "fl" => "fl",
        "ff" => "ff",
        "ffi" => "ffi",
        "ffl" => "ffl",
        "eacute" => "é",
        "egrave" => "è",
        "ecircumflex" => "ê",
        "edieresis" => "ë",
        "agrave" => "à",
        "aacute" => "á",
        "acircumflex" => "â",
        "adieresis" => "ä",
        "atilde" => "ã",
        "aring" => "å",
        "ae" => "æ",
        "ccedilla" => "ç",
        "iacute" => "í",
        "igrave" => "ì",
        "icircumflex" => "î",
        "idieresis" => "ï",
        "ntilde" => "ñ",
        "oacute" => "ó",
        "ograve" => "ò",
        "ocircumflex" => "ô",
        "odieresis" => "ö",
        "otilde" => "õ",
        "oslash" => "ø",
        "uacute" => "ú",
        "ugrave" => "ù",
        "ucircumflex" => "û",
        "udieresis" => "ü",
        "yacute" => "ý",
        "ydieresis" => "ÿ",
        "germandbls" => "ß",
        "Eacute" => "É",
        "Egrave" => "È",
        "Agrave" => "À",
        "Aacute" => "Á",
        "Adieresis" => "Ä",
        "Ccedilla" => "Ç",
        "Ntilde" => "Ñ",
        "Oacute" => "Ó",
        "Odieresis" => "Ö",
        "Uacute" => "Ú",
        "Udieresis" => "Ü",
        _ => return None,
    };
    Some(s.to_string())
}

fn be_code(b: &[u8]) -> u32 {
    b.iter().fold(0u32, |a, &x| (a << 8) | x as u32)
}
fn utf16be(b: &[u8]) -> String {
    let mut u = Vec::new();
    let mut i = 0;
    while i + 1 < b.len() {
        u.push(((b[i] as u16) << 8) | b[i + 1] as u16);
        i += 2;
    }
    String::from_utf16_lossy(&u)
}

/// Parse a /ToUnicode CMap: `beginbfchar`/`bfrange` blocks → the code→unicode Table. The whole CMap
/// is the Map face built once; the text decode is then `get` per code.
fn parse_cmap(bytes: &[u8]) -> CMap {
    let mut map: Table<u32, String> = Table::new();
    let mut width = 1usize;
    let mut lex = Lex::new(bytes);
    let mut toks = Vec::new();
    while let Some(t) = lex.next() {
        toks.push(t);
    }
    let mut i = 0;
    while i < toks.len() {
        if let Tok::Kw(k) = &toks[i] {
            match k.as_str() {
                "begincodespacerange" => {
                    if let Some(Tok::Str(lo)) = toks.get(i + 1) {
                        width = lo.len().max(1);
                    }
                }
                "beginbfchar" => {
                    let mut j = i + 1;
                    while j + 1 < toks.len() {
                        if matches!(&toks[j], Tok::Kw(e) if e == "endbfchar") {
                            break;
                        }
                        if let (Tok::Str(src), Tok::Str(dst)) = (&toks[j], &toks[j + 1]) {
                            map.put(be_code(src), utf16be(dst));
                            j += 2;
                        } else {
                            j += 1;
                        }
                    }
                }
                "beginbfrange" => {
                    let mut j = i + 1;
                    while j + 2 < toks.len() {
                        if matches!(&toks[j], Tok::Kw(e) if e == "endbfrange") {
                            break;
                        }
                        if let (Tok::Str(lo), Tok::Str(hi), Tok::Str(dst)) =
                            (&toks[j], &toks[j + 1], &toks[j + 2])
                        {
                            let (lo_c, hi_c, base) = (be_code(lo), be_code(hi), be_code(dst));
                            for c in lo_c..=hi_c.min(lo_c.saturating_add(65535)) {
                                if let Some(ch) = char::from_u32(base + (c - lo_c)) {
                                    map.put(c, ch.to_string());
                                }
                            }
                            j += 3;
                        } else {
                            j += 1;
                        }
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    CMap {
        map,
        enc: Table::new(),
        // A `/ToUnicode` CMap is authoritative for every code it names; the base face only decides
        // the codes it does not, and this constructor is only reached when there is a ToUnicode.
        base: Table::new(),
        width,
        adv: Table::new(),
        dw: 500,
        widths: false,
        horizontal: false,
        bold: false,
    }
}

impl Document {
    /// Resolve a ref-or-dict to its dictionary (one O(1) hop).
    fn as_dict<'a>(&'a self, o: Option<&'a Object>) -> Option<&'a Dict> {
        match o.map(|x| self.resolve(x)) {
            Some(Some(Object::Dict(d))) => Some(d),
            _ => None,
        }
    }
    /// Build the page's fonts: name → CMap (the two Map faces — `/ToUnicode` + `/Encoding /Differences`).
    /// Built for EVERY font, not just ones with ToUnicode (the subset headers live in `/Encoding`).
    /// The fonts of a page's resources. A `/ToUnicode` CMap is decoded through the walk's cache, so a
    /// CMap shared by many pages is inflated once.
    pub(crate) fn page_fonts(&self, page: &Dict, cache: &mut ContentCache) -> Table<String, CMap> {
        let mut fonts = Table::new();
        if let Some(res) = self.as_dict(page.get(&"Resources".to_string())) {
            if let Some(fd) = self.as_dict(res.get(&"Font".to_string())) {
                for (name, fref) in fd.iter() {
                    if let Some(font) = self.as_dict(Some(fref)) {
                        // /ToUnicode (if present) is the first Map face
                        let mut cm = match font.get(&"ToUnicode".to_string()) {
                            Some(Object::Ref(tn, tg)) => {
                                cache.stream(self, *tn, *tg).map(|b| parse_cmap(&b))
                            }
                            _ => None,
                        }
                        .unwrap_or(CMap {
                            map: Table::new(),
                            enc: Table::new(),
                            base: Table::new(),
                            width: 1,
                            adv: Table::new(),
                            dw: 500,
                            widths: false,
                            horizontal: false,
                            bold: false,
                        });
                        // simple fonts are 1-byte; only Type0 (CID) is multi-byte
                        let type0 = matches!(font.get(&"Subtype".to_string()), Some(Object::Name(s)) if s == "Type0");
                        if !type0 {
                            cm.width = 1;
                        }
                        cm.horizontal = !type0
                            || matches!(font.get(&"Encoding".to_string()), Some(Object::Name(name)) if name == "Identity-H");
                        // /Encoding /Differences is the second Map face (code → glyph name → unicode)
                        cm.enc = self.encoding_map(font);
                        // ... and the /Encoding *name* is the base face under both (cp1252 etc.).
                        // Only simple fonts have one; a Type0 font's codes are CIDs, not bytes.
                        if !type0 {
                            cm.base = self.base_encoding(font);
                        }
                        // /Widths (+ /FirstChar) → the advance Map face (code → width), for the edge read
                        self.load_widths(font, &mut cm);
                        cm.bold = self.font_is_bold(font); // BaseFont name / descriptor — the heading signal
                        fonts.put(name.clone(), cm);
                    }
                }
            }
        }
        fonts
    }

    /// The font's `/Encoding /Differences`: code → glyph name → unicode (the second Map face).
    fn encoding_map(&self, font: &Dict) -> Table<u32, String> {
        let mut m = Table::new();
        if let Some(ed) = self.as_dict(font.get(&"Encoding".to_string())) {
            if let Some(Object::Array(diffs)) = ed.get(&"Differences".to_string()) {
                let mut code = 0u32;
                for it in diffs {
                    match it {
                        Object::Int(n) => code = *n as u32,
                        Object::Name(nm) => {
                            if let Some(u) = glyph_to_unicode(nm) {
                                m.put(code, u);
                            }
                            code += 1;
                        }
                        _ => {}
                    }
                }
            }
        }
        m
    }

    /// The font's base encoding as a map face: `/Encoding /WinAnsiEncoding` (cp1252) or
    /// `/StandardEncoding` laid out code → unicode. `/MacRomanEncoding` is a different table and is
    /// deliberately left to the Latin-1 fallback rather than guessed at.
    fn base_encoding(&self, font: &Dict) -> Table<u32, String> {
        let mut m = Table::new();
        let Some(Object::Name(name)) = font.get(&"Encoding".to_string()) else {
            return m;
        };
        let pairs: &[(u32, &str)] = match name.as_str() {
            "WinAnsiEncoding" => &WIN_ANSI_HIGH,
            "StandardEncoding" => &STANDARD_DIFF,
            _ => return m,
        };
        for (code, s) in pairs {
            m.put(*code, s.to_string());
        }
        m
    }

    /// The CIDFont of a Type0 font: the first entry of its `/DescendantFonts`.
    fn descendant_font<'a>(&'a self, font: &'a Dict) -> Option<&'a Dict> {
        match self.resolve(font.get(&"DescendantFonts".to_string())?)? {
            Object::Array(a) => match self.resolve(a.first()?)? {
                Object::Dict(d) => Some(d),
                _ => None,
            },
            _ => None,
        }
    }

    /// The CIDFont widths of a Type0 font (§9.7.4.3): `/DW` (default 1000) and `/W`, whose entries are
    /// `c [w1 w2 …]` or `cfirst clast w`. Each CID's advance goes into the advance Map face, keyed
    /// by the code (Identity-H codes are CIDs). A range is bounded, so a hostile `/W` cannot size
    /// the table.
    fn cid_widths(&self, font: &Dict, cm: &mut CMap) {
        let Some(desc) = self.descendant_font(font) else {
            return;
        };
        let num = |o: &Object| match self.resolve(o) {
            Some(Object::Int(n)) => Some(*n),
            Some(Object::Real(r)) => Some(*r as i64),
            _ => None,
        };
        cm.dw = desc.get(&"DW".to_string()).and_then(num).unwrap_or(1000);
        let Some(Object::Array(w)) = desc.get(&"W".to_string()).and_then(|o| self.resolve(o))
        else {
            return;
        };
        cm.widths = true;
        let mut budget = 1usize << 20;
        let mut i = 0usize;
        while i < w.len() {
            let Some(c0) = num(&w[i]) else { break };
            match w.get(i + 1).and_then(|o| self.resolve(o)) {
                Some(Object::Array(list)) => {
                    for (k, o) in list.iter().enumerate() {
                        if let (Some(cid), Some(v)) = (u32::try_from(c0 + k as i64).ok(), num(o)) {
                            if budget > 0 {
                                budget -= 1;
                                cm.adv.put(cid, v);
                            }
                        }
                    }
                    i += 2;
                }
                _ => {
                    let (Some(c1), Some(v)) =
                        (w.get(i + 1).and_then(num), w.get(i + 2).and_then(num))
                    else {
                        break;
                    };
                    let mut cid = c0;
                    while cid <= c1 && budget > 0 {
                        if let Ok(c) = u32::try_from(cid) {
                            cm.adv.put(c, v);
                        }
                        budget -= 1;
                        cid += 1;
                    }
                    i += 3;
                }
            }
        }
    }

    /// Load the font's `/Widths` (indexed from `/FirstChar`) into the advance Map face (code → width).
    /// `/MissingWidth` from the descriptor (or a half-em) is the default. The one-time prepare; the
    /// per-run advance is then `get` per code — so a run's end-x is known and the gap is measurable.
    /// A Type0 font takes its widths from its CIDFont instead (`cid_widths`).
    fn load_widths(&self, font: &Dict, cm: &mut CMap) {
        if matches!(font.get(&"Subtype".to_string()), Some(Object::Name(s)) if s == "Type0") {
            self.cid_widths(font, cm);
            return;
        }
        let first = match font.get(&"FirstChar".to_string()).map(|o| self.resolve(o)) {
            Some(Some(Object::Int(n))) => *n as u32,
            _ => 0,
        };
        // A Type 3 font's widths are in glyph space: its `/FontMatrix` gives the scale to 1/1000 em.
        let scale = if matches!(font.get(&"Subtype".to_string()), Some(Object::Name(s)) if s == "Type3")
        {
            match font
                .get(&"FontMatrix".to_string())
                .and_then(|o| self.resolve(o))
            {
                Some(Object::Array(m)) => match m.first().and_then(|o| self.resolve(o)) {
                    Some(Object::Int(a)) if *a != 0 => *a as f64 * 1000.0,
                    Some(Object::Real(a)) if *a != 0.0 => *a * 1000.0,
                    _ => 1.0,
                },
                _ => 1.0,
            }
        } else {
            1.0
        };
        if let Some(Object::Array(ws)) = font
            .get(&"Widths".to_string())
            .and_then(|o| self.resolve(o))
        {
            for (i, w) in ws.iter().enumerate() {
                let v = match self.resolve(w) {
                    Some(Object::Int(n)) => (*n as f64 * scale).round() as i64,
                    Some(Object::Real(r)) => (*r * scale).round() as i64,
                    _ => continue,
                };
                if v != 0 {
                    cm.adv.put(first + i as u32, v);
                }
            }
            cm.widths = true;
        }
        // default width: descriptor /MissingWidth, else keep the half-em fallback
        if let Some(fdesc) = self.as_dict(font.get(&"FontDescriptor".to_string())) {
            match fdesc.get(&"MissingWidth".to_string()) {
                Some(Object::Int(n)) => cm.dw = (*n as f64 * scale).round() as i64,
                Some(Object::Real(r)) => cm.dw = (*r * scale).round() as i64,
                _ => {}
            }
        }
    }

    /// Is this font bold? — the BaseFont subset name (`...-Bold`/`Black`/`Heavy`/`Semibold`), or the
    /// descriptor's ForceBold flag (bit 18) / `/FontWeight ≥ 600` / high `/StemV`. For Type0 the
    /// descriptor lives in the descendant font. A heading signal where size alone doesn't separate.
    fn font_is_bold(&self, font: &Dict) -> bool {
        if let Some(Object::Name(bf)) = font.get(&"BaseFont".to_string()) {
            let b = bf.to_ascii_lowercase();
            if [
                "bold", "black", "heavy", "semibold", "demibold", "-bd", "extrab",
            ]
            .iter()
            .any(|k| b.contains(k))
            {
                return true;
            }
        }
        // descend to the descriptor (Type0 keeps it on the descendant font)
        let desc = self
            .as_dict(font.get(&"FontDescriptor".to_string()))
            .or_else(|| {
                match font
                    .get(&"DescendantFonts".to_string())
                    .and_then(|o| self.resolve(o))
                {
                    Some(Object::Array(a)) => self
                        .as_dict(a.first())
                        .and_then(|df| self.as_dict(df.get(&"FontDescriptor".to_string()))),
                    _ => None,
                }
            });
        if let Some(fd) = desc {
            if let Some(Object::Int(flags)) = fd.get(&"Flags".to_string()) {
                if flags & (1 << 18) != 0 {
                    return true;
                }
            }
            match fd.get(&"FontWeight".to_string()) {
                Some(Object::Int(w)) if *w >= 600 => return true,
                _ => {}
            }
            match fd.get(&"StemV".to_string()) {
                Some(Object::Int(v)) if *v >= 140 => return true,
                Some(Object::Real(v)) if *v >= 140.0 => return true,
                _ => {}
            }
        }
        false
    }
}

// ── page profiles: what a page is made of, for the "does this page need OCR" decision ──

/// What one page is made of, as far as the OCR decision is concerned (see `crate::pdf::page_profile`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageGeometry {
    /// Page width and height in points (the inherited `/MediaBox`; US Letter when absent).
    pub width: f64,
    pub height: f64,
    /// Share of the page area painted by image XObjects invoked from the page's own content
    /// stream (the sum of the drawn parallelograms, capped at 1.0). Images inside form XObjects
    /// and inline images are not counted.
    pub image_coverage: f64,
}

/// Image area painted by a content stream: tracks the CTM through `cm`/`q`/`Q` and adds the area of
/// the unit square under the CTM (`|a*d - b*c|`, in square points) for every `Do` of a named image.
fn image_area(content: &[u8], images: &Table<String, u32>) -> f64 {
    let mut ctm = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut stack: Vec<[f64; 6]> = Vec::new();
    let mut nums: Vec<f64> = Vec::new();
    let mut name: Option<String> = None;
    let mut area = 0.0;
    let mut lex = Lex::new(content);
    while let Some(t) = lex.next() {
        match t {
            Tok::Num(x) => nums.push(x),
            Tok::Name(n) => name = Some(n),
            Tok::Kw(op) => {
                let n = nums.len();
                match op.as_str() {
                    "cm" if n >= 6 => {
                        ctm = matmul(
                            &[
                                nums[n - 6],
                                nums[n - 5],
                                nums[n - 4],
                                nums[n - 3],
                                nums[n - 2],
                                nums[n - 1],
                            ],
                            &ctm,
                        )
                    }
                    "q" => stack.push(ctm),
                    "Q" => {
                        if let Some(s) = stack.pop() {
                            ctm = s;
                        }
                    }
                    "Do" if name.as_ref().is_some_and(|n| images.get(n).is_some()) => {
                        let a = (ctm[0] * ctm[3] - ctm[1] * ctm[2]).abs();
                        if a.is_finite() {
                            area += a;
                        }
                    }
                    _ => {}
                }
                nums.clear();
                name = None;
            }
            _ => {}
        }
    }
    area
}

impl Document {
    /// The `/MediaBox` size of a page, walking up `/Parent` for an inherited box.
    fn page_size(&self, page: &Dict) -> (f64, f64) {
        const LETTER: (f64, f64) = (612.0, 792.0);
        let number = |o: &Object| match self.resolve(o) {
            Some(Object::Int(n)) => Some(*n as f64),
            Some(Object::Real(r)) => Some(*r),
            _ => None,
        };
        let mut node = page;
        for _ in 0..16 {
            if let Some(Some(Object::Array(b))) =
                node.get(&"MediaBox".to_string()).map(|o| self.resolve(o))
            {
                let v: Vec<f64> = b.iter().filter_map(number).collect();
                if let [x0, y0, x1, y1] = v[..] {
                    let (w, h) = ((x1 - x0).abs(), (y1 - y0).abs());
                    if w.is_finite() && h.is_finite() && w >= 1.0 && h >= 1.0 {
                        return (w, h);
                    }
                }
                return LETTER;
            }
            match self.as_dict(node.get(&"Parent".to_string())) {
                Some(parent) => node = parent,
                None => break,
            }
        }
        LETTER
    }

    /// One `PageGeometry` per page, in the order and with the page set of `markdown_pages`.
    pub fn page_geometry(&self) -> Vec<PageGeometry> {
        let mut out = Vec::new();
        let mut contents = ContentCache::new();
        for pnum in self.page_numbers() {
            if let Some(Object::Dict(page)) = self.object(pnum) {
                let (width, height) = self.page_size(page);
                let images = self.image_names(page);
                let area = if images.is_empty() {
                    0.0
                } else {
                    image_area(&self.page_content(page, &mut contents), &images)
                };
                out.push(PageGeometry {
                    width,
                    height,
                    image_coverage: (area / (width * height)).clamp(0.0, 1.0),
                });
            }
        }
        out
    }
}

#[cfg(test)]
mod review_tests {
    use super::*;

    fn form(content: &str, matrix: [f64; 6]) -> FormText {
        FormText {
            content: std::rc::Rc::new(content.as_bytes().to_vec()),
            own: None,
            matrix,
        }
    }

    /// A form painted at two places lands at two places: its lines are mapped by the CTM at
    /// each `Do` (and by its own `/Matrix`), not left in form space.
    #[test]
    fn form_lines_follow_the_invocation_transform() {
        let mut forms = Table::new();
        forms.put(
            "Fm".to_string(),
            form(
                "BT /F1 12 Tf 10 20 Td (Stamp) Tj ET",
                [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            ),
        );
        let page = b"q 1 0 0 1 0 100 cm /Fm Do Q q 1 0 0 1 50 400 cm /Fm Do Q";
        let lines = extract_text(page, &Table::new(), &Table::new(), &forms);
        let ys: Vec<f64> = lines.iter().map(|l| l.y).collect();
        assert_eq!(ys, vec![120.0, 420.0], "lines: {:?}", ys);
        assert_eq!(lines[1].segs[0].0, 60.0);

        // The form's own /Matrix composes with the CTM.
        let mut scaled = Table::new();
        scaled.put(
            "Fm".to_string(),
            form(
                "BT /F1 12 Tf 10 20 Td (Stamp) Tj ET",
                [2.0, 0.0, 0.0, 2.0, 0.0, 0.0],
            ),
        );
        let lines = extract_text(b"/Fm Do", &Table::new(), &Table::new(), &scaled);
        assert_eq!(lines[0].y, 40.0);
    }

    /// A hyphenated line before a detected table is not joined to the table's first row.
    #[test]
    fn dehyphenation_does_not_reach_into_a_table() {
        let line = |text: &str, y: f64| Line {
            text: text.to_string(),
            size: 10.0,
            bold: false,
            y,
            segs: vec![(0.0, 50.0, 0, false)],
        };
        let lines = vec![line("intro-", 300.0), line("alpha beta", 200.0)];
        let cands = vec![Cand {
            ytop: 205.0,
            ybot: 195.0,
            rowys: vec![205.0, 195.0],
            colxs: vec![0.0, 25.0, 50.0],
            feat: 0,
            geo_ok: true,
            topology: None,
        }];
        let mut out = String::new();
        emit_lines(&mut out, &lines, &cands, 10.0);
        assert!(out.starts_with("intro-\n"), "markdown: {out:?}");

        // Ordinary text one line below it still joins the word.
        let lines = vec![line("intro-", 300.0), line("alpha beta", 288.0)];
        let mut out = String::new();
        emit_lines(&mut out, &lines, &[], 10.0);
        assert!(out.starts_with("introalpha"), "markdown: {out:?}");
    }
}

#[cfg(test)]
mod table_fragment_ownership_tests {
    use super::*;
    fn line(y: f64, fragments: &[(f64, f64, &str)]) -> Line {
        let mut text = String::new();
        let mut segs = Vec::new();
        for &(x0, x1, part) in fragments {
            segs.push((x0, x1, text.len(), false));
            text.push_str(part);
        }
        Line {
            text,
            size: 10.,
            bold: false,
            y,
            segs,
        }
    }
    fn grid(left: f64, right: f64) -> Cand {
        Cand {
            ytop: 110.,
            ybot: 70.,
            rowys: vec![110., 90., 70.],
            colxs: vec![left, (left + right) / 2., right],
            feat: 0,
            geo_ok: true,
            topology: None,
        }
    }
    #[test]
    fn same_y_adjacent_tables_and_prose_own_only_their_source_fragments() {
        let lines = vec![
            line(
                100.,
                &[
                    (10., 20., "L1 "),
                    (60., 70., "L2 "),
                    (130., 140., "R1 "),
                    (180., 190., "R2 "),
                    (250., 270., "Caption"),
                ],
            ),
            line(
                80.,
                &[
                    (10., 20., "L3 "),
                    (60., 70., "L4 "),
                    (130., 140., "R3 "),
                    (180., 190., "R4 "),
                    (250., 270., "Outside"),
                ],
            ),
        ];
        let mut out = String::new();
        emit_lines(&mut out, &lines, &[grid(0., 100.), grid(120., 220.)], 10.);
        assert_eq!(out.matches("<table>").count(), 2, "{out}");
        let parts: Vec<_> = out.split("</table>").collect();
        assert!(
            parts[0].contains("<tr><td>L1</td><td>L2</td></tr>"),
            "{out}"
        );
        assert!(
            parts[0].contains("<tr><td>L3</td><td>L4</td></tr>"),
            "{out}"
        );
        assert!(
            !parts[0].contains("R1") && !parts[0].contains("Caption"),
            "{out}"
        );
        assert!(
            parts[1].contains("<tr><td>R1</td><td>R2</td></tr>"),
            "{out}"
        );
        assert!(
            parts[1].contains("<tr><td>R3</td><td>R4</td></tr>"),
            "{out}"
        );
        for t in [
            "L1", "L2", "L3", "L4", "R1", "R2", "R3", "R4", "Caption", "Outside",
        ] {
            assert_eq!(out.matches(t).count(), 1, "{t}: {out}");
        }
    }
    #[test]
    fn out_of_grid_and_ambiguous_fragments_remain_prose() {
        let lines = vec![line(
            100.,
            &[
                (10., 20., "A"),
                (60., 70., "Overlap"),
                (130., 140., "B"),
                (250., 270., "Outside"),
            ],
        )];
        let mut out = String::new();
        emit_lines(&mut out, &lines, &[grid(0., 100.), grid(50., 200.)], 10.);
        assert_eq!(out.matches("<table>").count(), 2, "{out}");
        assert!(
            !out.contains("<td>Overlap") && !out.contains("<td>Outside"),
            "{out}"
        );
        for t in ["Overlap", "Outside"] {
            assert_eq!(out.matches(t).count(), 1, "{out}");
        }
    }
    #[test]
    fn source_fragment_partition_is_lossless_and_unknown_geometry_is_borrowed() {
        let mixed = line(
            100.,
            &[(10., 20., "é "), (130., 140., "Ж "), (250., 270., "外")],
        );
        let regular = line(80., &[(10., 20., "single")]);
        let mut invalid = line(80., &[(10., 20., "é"), (60., 70., "wrong")]);
        invalid.segs[1].2 = 1; // byte inside é; retain source whole, don't guess.
        let lines = vec![mixed, regular, invalid];
        let (fragments, owners, groups) =
            own_table_fragments(&lines, &[grid(0., 100.), grid(120., 220.)]);
        assert_eq!(
            fragments
                .iter()
                .map(|x| x.text.as_str())
                .collect::<String>(),
            lines.iter().map(|x| x.text.as_str()).collect::<String>()
        );
        assert_eq!(owners, [Some(0), Some(1), None, Some(0), None]);
        assert_eq!(groups, [vec![0, 3], vec![1]]);
        assert!(matches!(fragments[3], std::borrow::Cow::Borrowed(_)));
        assert!(matches!(fragments[4], std::borrow::Cow::Borrowed(_)));
        assert_eq!(fragments[1].segs[0].2, 0);
    }
    #[test]
    fn binary_band_lookup_preserves_geometric_ties() {
        let ys = [110., 90., 70., 50.];
        let xs = [0., 25., 50., 55., 100.];
        for k in -100..=500 {
            let p = f64::from(k) / 4.;
            assert_eq!(
                grid_row(&ys, p),
                (0..ys.len() - 1).find(|&r| p <= ys[r] + 2. && p >= ys[r + 1] - 2.)
            );
            assert_eq!(
                grid_col(&xs, p),
                (0..xs.len() - 1).find(|&c| p >= xs[c] - 2. && p < xs[c + 1] + 2.)
            );
        }
    }
    #[test]
    fn multiline_cell_preserves_content_and_html_escape() {
        let lines = vec![
            line(105., &[(10., 25., "alpha & "), (60., 70., "beta")]),
            line(100., &[(10., 30., "gamma <delta>")]),
            line(80., &[(10., 20., "x"), (60., 70., "y")]),
        ];
        let mut out = String::new();
        emit_lines(&mut out, &lines, &[grid(0., 100.)], 10.);
        assert!(
            out.contains("<td>alpha &amp; gamma &lt;delta&gt;</td><td>beta</td>"),
            "{out}"
        );
        assert!(out.contains("<td>x</td><td>y</td>"), "{out}");
    }
}

#[cfg(test)]
mod drawn_grid_regressions {
    use super::*;

    fn pdf(stream: &str) -> Vec<u8> {
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>".to_owned(),
            format!("<< /Length {} >> stream\n{}\nendstream", stream.len(), stream),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
        ];
        let mut bytes = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            offsets.push(bytes.len());
            bytes
                .extend_from_slice(format!("{} 0 obj\n{}\nendobj\n", index + 1, object).as_bytes());
        }
        let xref = bytes.len();
        bytes.extend_from_slice(b"xref\n0 6\n0000000000 65535 f \n");
        for offset in offsets {
            bytes.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        bytes.extend_from_slice(
            format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
        );
        bytes
    }
    fn text(stream: &mut String, x: i32, y: i32, t: &str) {
        stream.push_str(&format!(" BT /F1 10 Tf 1 0 0 1 {x} {y} Tm ({t}) Tj ET "));
    }
    fn grid(stream: &mut String, x: i32, y: i32, header_merge: bool) {
        for dy in [0, 25, 50] {
            stream.push_str(&format!(" {x} {} m {} {} l S ", y + dy, x + 100, y + dy));
        }
        for dx in [0, 50, 100] {
            let y1 = if header_merge && dx == 50 {
                y + 25
            } else {
                y + 50
            };
            stream.push_str(&format!(" {} {y} m {} {y1} l S ", x + dx, x + dx));
        }
    }
    #[test]
    fn actual_pdf_distinct_drawn_lattices_and_same_y_prose() {
        let mut stream = String::from(" 0 0 612 792 re W n ");
        grid(&mut stream, 30, 300, false);
        grid(&mut stream, 210, 300, false);
        for (i, y) in [335, 310].iter().copied().enumerate() {
            for (x, p) in [
                (35, "A"),
                (85, "B"),
                (215, "C"),
                (265, "D"),
                (400, "Outside"),
            ] {
                text(&mut stream, x, y, &format!("{p}{i}"));
            }
        }
        let (h, v) = extract_rules(stream.as_bytes());
        assert_eq!((h.len(), v.len()), (6, 6));
        let doc = Document::parse(&pdf(&stream)).unwrap();
        let md = doc.markdown();
        assert_eq!(md.matches("<table>").count(), 2, "{md}");
        for t in [
            "A0", "A1", "B0", "B1", "C0", "C1", "D0", "D1", "Outside0", "Outside1",
        ] {
            assert_eq!(md.matches(t).count(), 1, "{md}");
        }
        assert!(md.contains("<td>A0</td><td>B0</td>"), "{md}");
        assert!(md.contains("<td>C0</td><td>D0</td>"), "{md}");
        assert!(!md.contains("<td>Outside"), "{md}");
    }
    fn filled_row(stream: &mut String, y: i32, edges: &[i32]) {
        for w in edges.windows(2) {
            stream.push_str(&format!(" {} {y} {} 25 re f ", w[0], w[1] - w[0]));
        }
    }
    #[test]
    fn occupied_cell_rows_preserve_source_incidence_and_match_ruled_topology() {
        let mut a = String::from("0 0 612 792 re f");
        // Two independently painted three-cell rows, a true two-region
        // spanning header and a full-width decorative area above.
        filled_row(&mut a, 300, &[30, 80, 130, 180]);
        filled_row(&mut a, 325, &[30, 80, 130, 180]);
        filled_row(&mut a, 350, &[30, 130, 180]);
        filled_row(&mut a, 400, &[30, 180]);
        text(&mut a, 35, 410, "Decorative");
        text(&mut a, 35, 360, "Merged");
        text(&mut a, 135, 360, "Right");
        for (r, y) in [335, 310].iter().copied().enumerate() {
            for (c, x) in [35, 85, 135].iter().copied().enumerate() {
                text(&mut a, x, y, &format!("R{r}C{c}"));
            }
        }
        let d = Document::parse(&pdf(&a)).unwrap();
        let data = d.page_data();
        let rules = &data[0].rules;
        assert!(rules.h.is_empty() && rules.v.is_empty()); // no fictitious physical separators
        let cands = table_candidates(&data[0].lines, rules);
        let c = cands
            .iter()
            .find(|c| {
                c.topology
                    .as_ref()
                    .is_some_and(|t| matches!(t.basis, GridBasis::Occupied { .. }))
            })
            .unwrap();
        let t = c.topology.as_ref().unwrap();
        assert_eq!((c.rowys.len() - 1, c.colxs.len() - 1), (3, 3));
        assert_eq!(t.owner, vec![0, 0, 2, 3, 4, 5, 6, 7, 8]);
        let GridBasis::Occupied { source_rects } = &t.basis else {
            panic!()
        };
        assert_eq!(source_rects.iter().flatten().count(), 8);
        assert!(source_rects[1].is_empty());
        assert_eq!(t.spans[0], (1, 2));
        let md = d.markdown();
        assert!(
            md.contains("<td colspan=\"2\">Merged</td><td>Right</td>"),
            "{md}"
        );
        assert_eq!(md.matches("Decorative").count(), 1);
        assert!(!md.contains("<td>Decorative"), "{md}");
        // Equivalent actual ruled grid exposes the same table cells.
        let mut b=String::from("30 300 m 180 300 l S 30 325 m 180 325 l S 30 350 m 180 350 l S 30 375 m 180 375 l S 30 300 m 30 375 l S 80 300 m 80 350 l S 130 300 m 130 375 l S 180 300 m 180 375 l S");
        text(&mut b, 35, 360, "Merged");
        text(&mut b, 135, 360, "Right");
        for (r, y) in [335, 310].iter().copied().enumerate() {
            for (c, x) in [35, 85, 135].iter().copied().enumerate() {
                text(&mut b, x, y, &format!("R{r}C{c}"));
            }
        }
        let md2 = Document::parse(&pdf(&b)).unwrap().markdown();
        let table = |m: &str| {
            m.split("<table>")
                .nth(1)
                .unwrap()
                .split("</table>")
                .next()
                .unwrap()
                .to_owned()
        };
        assert_eq!(table(&md), table(&md2));
    }
    #[test]
    fn alternating_occupied_rows_join_only_with_aligned_intervening_text() {
        let mut a = String::new();
        filled_row(&mut a, 300, &[30, 80, 130, 180]);
        filled_row(&mut a, 350, &[30, 80, 130, 180]);
        filled_row(&mut a, 500, &[30, 80, 130, 180]);
        filled_row(&mut a, 525, &[30, 80, 130, 180]);
        for (r, y) in [535, 510, 360, 335, 310].iter().copied().enumerate() {
            for (c, x) in [35, 85, 135].iter().copied().enumerate() {
                text(&mut a, x, y, &format!("R{r}C{c}"));
            }
        }
        let d = Document::parse(&pdf(&a)).unwrap();
        let p = d.page_data();
        let c = occupied_candidates(
            &p[0].lines,
            &p[0].rules.h,
            p[0].rules.fills.as_ref().unwrap(),
        );
        assert_eq!(c.len(), 2);
        let lower = c.iter().find(|c| c.ybot < 400.).unwrap();
        assert_eq!((lower.rowys.len() - 1, lower.colxs.len() - 1), (3, 3));
        let t = lower.topology.as_ref().unwrap();
        let GridBasis::Occupied { source_rects } = &t.basis else {
            panic!()
        };
        assert!(source_rects[3..6].iter().all(Vec::is_empty)); // inferred plain row, no paint
        let md = d.markdown();
        assert_eq!(md.matches("<table>").count(), 2, "{md}");
        for r in 0..5 {
            for c in 0..3 {
                assert_eq!(md.matches(&format!("R{r}C{c}")).count(), 1)
            }
        }
    }
    #[test]
    fn actual_pdf_open_lattice_uses_supported_endpoints_without_fake_spans() {
        let mut a = String::from(
            "30 325 m 180 325 l S 30 350 m 180 350 l S 80 300 m 80 375 l S 130 300 m 130 375 l S",
        );
        for (r, y) in [360, 335, 310].iter().copied().enumerate() {
            for (c, x) in [35, 85, 135].iter().copied().enumerate() {
                text(&mut a, x, y, &format!("R{r}C{c}"));
            }
        }
        let md = Document::parse(&pdf(&a)).unwrap().markdown();
        assert_eq!(md.matches("<table>").count(), 1, "{md}");
        assert_eq!(md.matches("<td>").count(), 9, "{md}");
        assert!(!md.contains("span="), "{md}");
        for r in 0..3 {
            for c in 0..3 {
                assert_eq!(md.matches(&format!("R{r}C{c}")).count(), 1)
            }
        }
        // A single decorative extension has no second independent endpoint.
        assert_eq!(
            outer_axes(vec![30., 80., 130.], &[(10., 0., 130.), (20., 30., 130.)]),
            vec![30., 80., 130.]
        );
    }
    #[test]
    fn actual_pdf_partial_divider_proves_span_but_overflow_does_not() {
        let mut a = String::new();
        grid(&mut a, 30, 300, true);
        text(&mut a, 35, 335, "Short title");
        text(&mut a, 35, 310, "left");
        text(&mut a, 85, 310, "right");
        let md = Document::parse(&pdf(&a)).unwrap().markdown();
        assert!(md.contains("<td colspan=\"2\">Short title</td>"), "{md}");
        let mut b = String::new();
        grid(&mut b, 30, 300, false);
        text(&mut b, 35, 335, "very long overflowing title");
        text(&mut b, 35, 310, "left");
        text(&mut b, 85, 310, "right");
        let md = Document::parse(&pdf(&b)).unwrap().markdown();
        assert!(!md.contains("colspan"), "{md}");
        assert!(
            md.contains("<td>very long overflowing title</td><td></td>"),
            "{md}"
        );
    }
    #[test]
    fn actual_pdf_horizontal_partial_separator_proves_rowspan() {
        let mut a=String::from("30 300 m 130 300 l S 80 325 m 130 325 l S 30 350 m 130 350 l S 30 300 m 30 350 l S 80 300 m 80 350 l S 130 300 m 130 350 l S");
        text(&mut a, 35, 335, "Vertical");
        text(&mut a, 85, 335, "top");
        text(&mut a, 85, 310, "bottom");
        let md = Document::parse(&pdf(&a)).unwrap().markdown();
        assert!(
            md.contains("<td rowspan=\"2\">Vertical</td><td>top</td>"),
            "{md}"
        );
        assert!(md.contains("<tr><td>bottom</td></tr>"), "{md}");
    }
    #[test]
    fn nonrectangular_or_partly_drawn_components_cannot_authorize_merges() {
        let rows = [50., 25., 0.];
        let cols = [0., 50., 100.];
        let h = [(0., 0., 100.), (50., 0., 100.), (25., 50., 100.)];
        let v = [(0., 0., 50.), (100., 0., 50.), (50., 0., 25.)];
        let t = drawn_topology(&rows, &cols, &h, &v);
        assert_eq!(t.owner, vec![0, 1, 2, 3]); // missing top vertical + left horizontal = L.
        let h = [(0., 0., 100.), (50., 0., 100.), (25., 0., 100.)];
        let v = [
            (0., 0., 50.),
            (100., 0., 50.),
            (50., 0., 25.),
            (50., 30., 40.),
        ];
        let t = drawn_topology(&rows, &cols, &h, &v);
        assert_eq!(t.owner, vec![0, 1, 2, 3]); // partial observed top divider.
    }
    #[test]
    fn clipping_paths_are_not_painted_and_close_paint_is() {
        let (h, v) = extract_rules(b"0 0 200 200 re W n 0 0 m 50 0 l 50 50 l s");
        assert_eq!(h, vec![(0., 0., 50.)]);
        assert_eq!(v, vec![(50., 0., 50.)]);
    }
}

#[cfg(test)]
mod paint_rule_regressions {
    use super::*;
    #[test]
    fn pure_area_fill_is_not_outline_and_thin_stripe_is_one_rule() {
        let (h,v)=extract_rules(b"10 10 80 20 re f 12 12 76 16 re f* 10 10 80 0.5 re 90 10 0.5 20 re f* 10 30 80 20 re B");
        assert_eq!(h, vec![(10.25, 10., 90.), (30., 10., 90.), (50., 10., 90.)]);
        assert_eq!(v, vec![(90.25, 10., 30.), (90., 30., 50.), (10., 30., 50.)]);
    }
    #[test]
    fn bevel_stripe_reads_actual_centerline_not_bounding_outline() {
        let (h, v) = extract_rules(
            b"10 10 m 100 10 l 99 11 l 11 11 l h f 20 10 m 20 90 l 21 89 l 21 11 l h f",
        );
        assert_eq!(h, vec![(10.5, 10.5, 99.5)]);
        assert_eq!(v, vec![(20.5, 10.5, 89.5)]);
        let (h, v) =
            extract_rules(b"10 10 m 100 10 l 90 11 l 20 11 l h f 0 0 m 100 0 l 40 1 l h f");
        assert!(h.is_empty() && v.is_empty());
        let (h, v) = extract_rules(
            b"10 10 80 0.5 re h f 10 20 m 100 20 l 100 21 l 10 21 l 9 21 9 20 10 20 c f",
        );
        assert_eq!(h, vec![(10.25, 10., 90.)]);
        assert!(v.is_empty());
    }
    #[test]
    fn implicit_fill_close_and_nonrectangular_path() {
        let (h, v) = extract_rules(b"10 10 m 100 10 l 100 11 l 10 11 l f 0 0 m 20 0 l 10 1 l f");
        assert_eq!(h, vec![(10.5, 10., 100.)]);
        assert!(v.is_empty());
    }
    #[test]
    fn collinear_inner_fragment_joins_its_observed_separator() {
        let rules = [
            (30., 0., 10.),
            (30., 10.5, 20.),
            (30., 20., 30.),
            (50., 0., 30.),
        ];
        let mut d = RuleSets::new(rules.len());
        let mut pairs = 0;
        assert!(join_collinear(&rules, 0, &mut d, &mut pairs));
        assert_eq!(d.find(0), d.find(2));
        assert_ne!(d.find(0), d.find(3));
        let iv = axis_intervals(&rules, &[30., 50.]);
        assert!(matches!(
            interval_separator(&iv[0], 0., 30.),
            Separator::Full
        ));
        assert!(matches!(
            interval_separator(&iv[0], 35., 45.),
            Separator::Missing
        ));
        assert!(matches!(
            interval_separator(&iv[0], 20., 40.),
            Separator::Partial
        ));
    }
    #[test]
    fn indexed_interval_coverage_independent_of_rule_order_and_duplicate() {
        let a = [
            (10., 0., 8.),
            (10., 8.5, 20.),
            (10., 30., 40.),
            (20., 0., 40.),
        ];
        let b = [a[3], a[2], a[0], a[1], a[0], a[3]];
        let axes = [10., 20.];
        let x = axis_intervals(&a, &axes);
        let y = axis_intervals(&b, &axes);
        assert_eq!(x, y);
        for i in 0..2 {
            for lo in 0..40 {
                for hi in lo + 5..=45 {
                    assert!(
                        interval_separator(&x[i], lo as f64, hi as f64)
                            == interval_separator(&y[i], lo as f64, hi as f64)
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod preparation_tests {
    use super::*;
    #[test]
    fn shared_page_tokens_preserve_independent_operand_rules_and_text() {
        let bytes=b"q 1 0 0 1 10 20 cm 0 0 20 10 re S 100 /irrelevant 1 2 m 9 2 l S BT /F1 12 Tf 0 0 Td (Hello) Tj ET Q";
        let fonts = Table::new();
        let images = Table::new();
        let forms = Table::new();
        let independent = extract_text(bytes, &fonts, &images, &forms);
        let mut rules = RuleFold::new();
        let combined =
            extract_text_collect(bytes, &fonts, &images, &forms, None, Some(&mut rules), None).0;
        assert_eq!(
            independent.iter().map(|l| &l.text).collect::<Vec<_>>(),
            combined.iter().map(|l| &l.text).collect::<Vec<_>>()
        );
        assert_eq!(
            rules.rules.h,
            vec![(20., 10., 30.), (30., 10., 30.), (22., 11., 19.)]
        );
        assert_eq!(rules.rules.v, vec![(30., 20., 30.), (10., 20., 30.)]);
    }
    #[test]
    fn direct_page_stream_borrows_and_indirect_arrays_keep_separators() {
        let mut doc = Document::default();
        doc.set_object(1, Object::Stream(Dict::new(), b"BT".to_vec()));
        doc.set_object(2, Object::Stream(Dict::new(), b"ET".to_vec()));
        doc.set_object(3, Object::Array(vec![Object::Ref(1, 0), Object::Ref(2, 0)]));
        doc.gens.put(1, 0);
        doc.gens.put(2, 0);
        doc.gens.put(3, 0);
        let mut page = Dict::new();
        page.put("Contents".into(), Object::Ref(1, 0));
        let mut cache = ContentCache::new();
        let one = doc.page_content(&page, &mut cache);
        assert!(std::rc::Rc::ptr_eq(
            &one,
            &cache.stream(&doc, 1, 0).unwrap()
        ));
        page.put("Contents".into(), Object::Ref(3, 0));
        assert_eq!(doc.page_content(&page, &mut cache).as_slice(), b"BT\nET\n");
        page.put("Contents".into(), Object::Ref(1, 1));
        assert!(doc.page_content(&page, &mut cache).is_empty());
        assert!(!doc.page_content_observed(&page, &mut cache).1);
        page.put(
            "Contents".into(),
            Object::Array(vec![Object::Ref(1, 0), Object::Ref(2, 1)]),
        );
        let (partial, complete) = doc.page_content_observed(&page, &mut cache);
        assert_eq!(partial.as_slice(), b"BT\n");
        assert!(!complete);
    }
}
#[cfg(test)]
mod prepared_layout_tests {
    use super::*;
    #[test]
    fn prepared_layout_matches_separate_projections_for_existing_fixtures() {
        for name in ["reportlab-invoice.pdf", "borderless-table.pdf"] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures")
                .join(name);
            let bytes = std::fs::read(path).unwrap();
            let doc = Document::parse(&bytes).unwrap();
            let prepared = doc.prepare_layout();
            assert!(std::ptr::eq(prepared.document, &doc));
            assert_eq!(
                prepared
                    .pages
                    .iter()
                    .map(|p| p.page_object)
                    .collect::<Vec<_>>(),
                doc.page_numbers()
            );
            assert_eq!(prepared.page_boxes(), doc.page_boxes());
            assert_eq!(prepared.markdown_pages(None), doc.markdown_pages());
        }
    }
}
// A deliberately narrow direct paint admission, not a page renderer.
pub(crate) struct NativeRaster {
    pub object: u32,
    pub generation: u16,
    pub width: u32,
    pub height: u32,
    pub channels: u8,
    pub ctm: [f64; 6],
    pub pixels: Vec<u8>,
}

impl Document {
    pub(crate) fn native_raster(
        &self,
        pnum: u32,
        max_pixels: usize,
    ) -> Result<NativeRaster, &'static str> {
        let page = self.as_dict(self.object(pnum)).ok_or("page_missing")?;
        let mut node = page;
        let mut media = None;
        let mut resources = None;
        let mut ended = false;
        for _ in 0..16 {
            if let Some(rotation) = node.get(&"Rotate".to_string()) {
                if !matches!(self.resolve(rotation), Some(Object::Int(0))) {
                    return Err("unsupported_page_transform");
                }
            }
            for key in ["UserUnit", "CropBox"] {
                if node.get(&key.to_string()).is_some() {
                    return Err("unsupported_page_transform");
                }
            }
            media = media.or_else(|| node.get(&"MediaBox".to_string()));
            resources = resources.or_else(|| node.get(&"Resources".to_string()));
            match node.get(&"Parent".to_string()) {
                None => {
                    ended = true;
                    break;
                }
                Some(o) => node = self.as_dict(Some(o)).ok_or("page_parent")?,
            }
        }
        if !ended {
            return Err("page_parent_depth");
        }
        let number = |o: &Object| match self.resolve(o) {
            Some(Object::Int(i)) => Some(*i as f64),
            Some(Object::Real(f)) if f.is_finite() => Some(*f),
            _ => None,
        };
        let media = self.resolve(media.ok_or("media_box")?).ok_or("media_box")?;
        let Object::Array(a) = media else {
            return Err("media_box");
        };
        let [x0, y0, w, h] = a.as_slice() else {
            return Err("media_box");
        };
        let (x0, y0, w, h) = (number(x0), number(y0), number(w), number(h));
        let (Some(0.0), Some(0.0), Some(w), Some(h)) = (x0, y0, w, h) else {
            return Err("media_box_origin");
        };
        if !(w > 0.0 && h > 0.0) {
            return Err("media_box");
        }
        let resources = self.as_dict(resources).ok_or("no_image")?;
        let xs = self
            .as_dict(resources.get(&"XObject".to_string()))
            .ok_or("no_image")?;
        if xs.len() != 1 {
            return Err(if xs.is_empty() {
                "no_image"
            } else {
                "multiple_xobjects"
            });
        }
        let (name, reference) = xs.iter().next().ok_or("no_image")?;
        let Object::Ref(obj, generation) = reference else {
            return Err("image_reference");
        };
        let Object::Stream(d, raw) = self
            .ref_object(*obj, *generation)
            .ok_or("image_reference")?
        else {
            return Err("image_reference");
        };
        if !matches!(d.get(&"Subtype".to_string()), Some(Object::Name(s)) if s=="Image") {
            return Err("unsupported_xobject");
        }
        for key in [
            "ImageMask",
            "Mask",
            "SMask",
            "Decode",
            "DecodeParms",
            "Alternates",
            "OPI",
        ] {
            if d.get(&key.to_string()).is_some() {
                return Err("unsupported_image_encoding");
            }
        }
        let int = |k: &str| match d.get(&k.to_string()).and_then(|o| self.resolve(o)) {
            Some(Object::Int(i)) => u32::try_from(*i).ok(),
            _ => None,
        };
        let width = int("Width").filter(|n| *n > 0).ok_or("image_width")?;
        let height = int("Height").filter(|n| *n > 0).ok_or("image_height")?;
        if int("BitsPerComponent") != Some(8) {
            return Err("unsupported_image_encoding");
        }
        let channels = match d.get(&"ColorSpace".to_string()) {
            Some(Object::Name(s)) if s == "DeviceGray" => 1,
            Some(Object::Name(s)) if s == "DeviceRGB" => 3,
            _ => return Err("unsupported_image_encoding"),
        };
        let count = (width as usize)
            .checked_mul(height as usize)
            .filter(|n| *n <= max_pixels)
            .ok_or("raster_limit")?;
        let expected = count.checked_mul(channels as usize).ok_or("raster_limit")?;
        let mut content = Vec::new();
        let contents = self
            .resolve(page.get(&"Contents".to_string()).ok_or("no_paint")?)
            .ok_or("no_paint")?;
        let append = |o: &Object, content: &mut Vec<u8>| -> Result<(), &'static str> {
            let Object::Stream(dict, raw) = self.resolve(o).ok_or("content_reference")? else {
                return Err("content_reference");
            };
            if dict.get(&"DecodeParms".to_string()).is_some() {
                return Err("content_encoding");
            }
            let cap = (2usize << 20)
                .checked_sub(content.len() + 1)
                .ok_or("content_limit")?;
            let bytes = native_ocr_stream(dict, raw, cap).ok_or("content_encoding")?;
            content.extend(bytes);
            content.push(b'\n');
            Ok(())
        };
        match contents {
            Object::Array(a) => {
                for o in a {
                    append(o, &mut content)?;
                }
            }
            o => append(o, &mut content)?,
        }
        // Paint-only subset. No forms, clipping, alpha, text, inline image, or other operator.
        // Rejecting mixed paint does not discard the native text on the page.
        let mut ctm = [1., 0., 0., 1., 0., 0.];
        let mut stack = Vec::new();
        let mut operands = Vec::new();
        let mut image_name = None;
        let mut paint = None;
        let mut in_text_preamble = false;
        for word in content.split(|b| is_ws(*b)).filter(|w| !w.is_empty()) {
            let word = std::str::from_utf8(word).map_err(|_| "unsupported_page_paint")?;
            let t = if let Some(n) = word.strip_prefix("/") {
                if n.is_empty()
                    || !n
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
                {
                    return Err("unsupported_page_paint");
                }
                Tok::Name(n.into())
            } else if word
                .bytes()
                .all(|b| b.is_ascii_digit() || b == b'.' || b == b'+' || b == b'-')
            {
                Tok::Num(word.parse::<f64>().map_err(|_| "graphics_matrix")?)
            } else {
                Tok::Kw(word.into())
            };
            match t {
                Tok::Num(x)
                    if x.is_finite()
                        && operands.len() < 6
                        && (image_name.is_none() || in_text_preamble) =>
                {
                    operands.push(x)
                }
                Tok::Name(n) if image_name.is_none() && operands.is_empty() => image_name = Some(n),
                Tok::Kw(op) if in_text_preamble => match op.as_str() {
                    "Tf" if image_name.take().is_some() && operands.len() == 1 => operands.clear(),
                    "TL" if image_name.is_none() && operands.len() == 1 => operands.clear(),
                    "ET" if image_name.is_none() && operands.is_empty() => in_text_preamble = false,
                    _ => return Err("unsupported_page_paint"),
                },
                Tok::Kw(op) => match op.as_str() {
                    "BT" if operands.is_empty() && image_name.is_none() => in_text_preamble = true,
                    "q" if operands.is_empty() && image_name.is_none() && stack.len() < 64 => {
                        stack.push(ctm)
                    }
                    "Q" if operands.is_empty() && image_name.is_none() => {
                        ctm = stack.pop().ok_or("graphics_stack")?
                    }
                    "cm" if operands.len() == 6 && image_name.is_none() => {
                        ctm = matmul(
                            operands
                                .as_slice()
                                .try_into()
                                .map_err(|_| "graphics_matrix")?,
                            &ctm,
                        );
                        operands.clear();
                    }
                    "Do" if operands.is_empty() && image_name.take().as_ref() == Some(name) => {
                        if paint.replace(ctm).is_some() {
                            return Err("multiple_paints");
                        }
                    }
                    _ => return Err("unsupported_page_paint"),
                },
                _ => return Err("unsupported_page_paint"),
            }
        }
        if in_text_preamble || !stack.is_empty() || !operands.is_empty() || image_name.is_some() {
            return Err("graphics_stack");
        }
        let ctm = paint.ok_or("no_paint")?;
        let [a, b, c, d0, e, f] = ctm;
        if !ctm.iter().all(|x| x.is_finite())
            || a <= 0.
            || d0 <= 0.
            || b != 0.
            || c != 0.
            || e < 0.
            || f < 0.
            || e + a > w
            || f + d0 > h
        {
            return Err("unsupported_page_transform");
        }
        let pixels = if matches!(d.get(&"Filter".to_string()), Some(Object::Name(s)) if s == "DCTDecode") {
            #[cfg(feature = "images")]
            {
                super::native_jpeg::decode(raw, width, height, channels)
                    .ok_or("unsupported_image_encoding")?
            }
            #[cfg(not(feature = "images"))]
            {
                return Err("unsupported_image_encoding");
            }
        } else {
            native_ocr_stream(d, raw, expected).ok_or("unsupported_image_encoding")?
        };
        if pixels.len() != expected {
            return Err("image_sample_count");
        }
        Ok(NativeRaster {
            object: *obj,
            generation: *generation,
            width,
            height,
            channels,
            ctm,
            pixels,
        })
    }
}

// PDF FlateDecode is RFC1950 (zlib), not raw RFC1951. Admit only the exact
// direct sample/stream encodings, verify zlib header and Adler32, no predictors.
fn native_ocr_stream(dict: &Dict, raw: &[u8], cap: usize) -> Option<Vec<u8>> {
    let decode_zlib = |b: &[u8]| {
        if b.len() < 6
            || b[0] & 0x0f != 8
            || b[0] >> 4 > 7
            || ((b[0] as u16) * 256 + b[1] as u16) % 31 != 0
            || b[1] & 0x20 != 0
        {
            return None;
        }
        let out = super::inflate::inflate_capped(&b[2..b.len() - 4], cap)?;
        let (mut a, mut z) = (1u32, 0u32);
        for &byte in &out {
            a = (a + byte as u32) % 65521;
            z = (z + a) % 65521;
        }
        let actual = u32::from_be_bytes(b[b.len() - 4..].try_into().ok()?);
        if (z << 16 | a) != actual {
            return None;
        }
        Some(out)
    };
    match dict.get(&"Filter".to_string()) {
        None if raw.len() <= cap => Some(raw.to_vec()),
        Some(Object::Name(s)) if s == "FlateDecode" => decode_zlib(raw),
        Some(Object::Array(a)) if matches!(a.as_slice(),[Object::Name(x),Object::Name(y)] if x=="ASCII85Decode"&&y=="FlateDecode") =>
        {
            // The intermediate compressed stream is separately capped.
            let ascii = super::ascii_filters::ascii85_capped(
                raw,
                cap.saturating_add(1 << 20).min(64 << 20),
            )?;
            decode_zlib(&ascii)
        }
        _ => None,
    }
}
