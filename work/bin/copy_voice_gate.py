#!/usr/bin/env python3
"""Copy voice gate - refuses the hedged, self-disclaiming copy style.

Section-aware scan of Markdown and HTML. Selling sections (hero, benefit,
feature, nav) may not carry inline hedges. A page may carry ONE plainly
stated evidence sentence, in a section marked as evidence/status. Legal,
pricing and terms paths are suppressed by a list, never by weakening a rule.

  copy_voice_gate.py PATH [PATH ...]
  copy_voice_gate.py --patterns work/copy-voice/patterns.txt out/ README.md

Exit 0 clean, 1 hits, 2 config error.

Files:
  work/copy-voice/patterns.txt   refused phrases and regex families
  work/copy-voice/suppress.txt   path globs out of scope
"""
import argparse
import fnmatch
import json
import re
import sys
from collections import Counter
from dataclasses import dataclass, field
from html.parser import HTMLParser
from pathlib import Path

HERE = Path(__file__).resolve().parent
DEFAULT_PATTERNS = HERE.parent / "copy-voice" / "patterns.txt"
DEFAULT_SUPPRESS = HERE.parent / "copy-voice" / "suppress.txt"
EXTENSIONS = (".md", ".mdx", ".markdown", ".html", ".htm")
EVIDENCE_BUDGET = 1


class ConfigError(Exception):
    """Bad input: missing pattern list, unreadable path, empty pattern list."""


# --------------------------------------------------------------------------- model
@dataclass
class Pattern:
    kind: str  # phrase | regex | regex_benefit
    value: str
    label: str
    rx: re.Pattern | None = None


@dataclass
class Section:
    kind: str  # hero | benefit | nav | evidence
    heading: str
    line: int
    blocks: list = field(default_factory=list)  # (line, text)
    level: int = 0


@dataclass
class Hit:
    path: str
    line: int
    section: str
    kind: str
    label: str
    text: str

    def as_dict(self):
        return {"path": self.path, "line": self.line, "section": self.section,
                "kind": self.kind, "label": self.label, "text": self.text}


def normalize(text):
    return re.sub(r"\s+", " ", text).strip()


EVIDENCE_LABEL = re.compile(r"^\s*(?:the\s+)?(evidence|status)\b", re.I)


def designates_evidence(text):
    """A label that names the evidence/status section, not a headline that
    happens to contain the word ("Archives as evidence" is a title)."""
    return bool(EVIDENCE_LABEL.match(text))


def heading_kind(text):
    return "evidence" if designates_evidence(text) else None


def parent_of(stack, level):
    """Nearest open section with a shallower heading level."""
    for lvl, sec in reversed(stack):
        if lvl < level:
            return sec
    return None


def is_nav_heading(text):
    return bool(re.search(r"\b(navigation|nav|menu|footer|breadcrumb|links)\b", text, re.I))


def split_sentences(text):
    parts = re.split(r"(?<=[.!?])\s+", normalize(text))
    return [p.strip() for p in parts if p.strip()]


# --------------------------------------------------------------------------- patterns
def load_patterns(path):
    try:
        raw = Path(path).read_text(encoding="utf-8")
    except OSError as exc:
        raise ConfigError(f"cannot read pattern list {path}: {exc}") from exc
    rows = []
    for n, line in enumerate(raw.splitlines(), 1):
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        parts = line.split("\t")
        if len(parts) < 2 or not parts[1].strip():
            raise ConfigError(f"{path}:{n}: expected kind<TAB>value<TAB>label")
        kind, value = parts[0].strip(), parts[1]
        label = parts[2].strip() if len(parts) > 2 and parts[2].strip() else kind
        if kind not in ("phrase", "regex", "regex_benefit"):
            raise ConfigError(f"{path}:{n}: unknown kind {kind!r} (phrase, regex, regex_benefit)")
        if kind == "phrase":
            rows.append(Pattern(kind, normalize(value).lower(), label))
        else:
            try:
                rx = re.compile(value, re.I)
            except re.error as exc:
                raise ConfigError(f"{path}:{n}: bad regex {value!r}: {exc}") from exc
            rows.append(Pattern(kind, value, label, rx))
    if not rows:
        raise ConfigError(f"pattern list {path} is empty; refusing to pass everything")
    return rows


def load_suppress(path):
    try:
        raw = Path(path).read_text(encoding="utf-8")
    except OSError as exc:
        raise ConfigError(f"cannot read suppression list {path}: {exc}") from exc
    return [line.strip() for line in raw.splitlines()
            if line.strip() and not line.lstrip().startswith("#")]


def match_patterns(sentence, section_kind, patterns):
    """Longest match wins; a specific sentence beats the fragment it contains."""
    low = normalize(sentence).lower()
    best = None
    for pat in patterns:
        if pat.kind == "phrase":
            idx = low.find(pat.value)
            if idx < 0:
                continue
            span = len(pat.value)
        else:
            if pat.kind == "regex_benefit" and section_kind != "benefit":
                continue
            m = pat.rx.search(sentence)
            if not m or not m.group(0):
                continue
            span = len(m.group(0))
        if best is None or span > best[0]:
            best = (span, pat)
    return best[1] if best else None


# --------------------------------------------------------------------------- HTML sections
class HtmlSectionParser(HTMLParser):
    """Turns an HTML document into sections: headings open them, nav/footer
    containers force nav, dt opens a card, comments mark evidence."""

    SKIP = {"script", "style", "svg", "head", "noscript", "template", "iframe", "object"}
    NAV = {"nav", "footer"}
    HEADINGS = {"h1": 1, "h2": 2, "h3": 3, "h4": 4, "h5": 5, "h6": 6}
    BLOCK = {"p", "div", "li", "ul", "ol", "section", "article", "dl", "dd", "dt",
             "table", "tr", "td", "th", "thead", "tbody", "figure", "figcaption",
             "blockquote", "pre", "hr", "br", "main", "aside", "summary", "details"}
    INLINE_ATTRS = ("alt", "aria-label", "title")

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.sections = []
        self.current = None
        self.skip = 0
        self.stack = []          # (level, section) for heading nesting
        self.nav_stack = []      # (tag, previous section, stack depth)
        self.pending = None      # kind forced by an HTML comment
        self.heading = None      # {"tag", "level", "text": [], "line"}
        self.para = []
        self.para_line = None

    # -- helpers
    def _line(self):
        return self.getpos()[0]

    def _flush(self):
        text = normalize("".join(self.para))
        if text and self.current is not None:
            self.current.blocks.append((self.para_line or self._line(), text))
        self.para, self.para_line = [], None

    def _open(self, kind, heading, level, line):
        self._flush()
        sec = Section(kind=kind, heading=heading, line=line, level=level)
        self.sections.append(sec)
        self.current = sec
        if level:
            while self.stack and self.stack[-1][0] >= level:
                self.stack.pop()
            self.stack.append((level, sec))
            self.pending = None

    def _classify(self, text, level):
        if self.pending:
            return self.pending
        if self.nav_stack:
            return "nav"
        marked = heading_kind(text)
        if marked:
            return marked
        if is_nav_heading(text):
            return "nav"
        parent = parent_of(self.stack, level)
        if parent is not None and parent.kind == "evidence":
            return "evidence"
        if level == 1:
            return "hero"
        return "benefit"

    # -- parser callbacks
    def handle_starttag(self, tag, attrs):
        line = self._line()
        if tag in self.SKIP:
            self.skip += 1
            return
        if self.skip:
            return
        if self.heading is not None:
            return
        if tag in self.NAV:
            self._flush()
            self.nav_stack.append((tag, self.current, len(self.stack)))
            self._open("nav", tag, 0, line)
            return
        if tag in self.HEADINGS:
            self._flush()
            self.heading = {"tag": tag, "level": self.HEADINGS[tag], "text": [], "line": line}
            return
        if tag == "dt":
            self._flush()
            self.heading = {"tag": "dt", "level": 7, "text": [], "line": line}
            return
        if tag in self.BLOCK:
            self._flush()
        for name, value in attrs:
            if name in self.INLINE_ATTRS and value and self.current is not None:
                self.current.blocks.append((line, normalize(value)))
            elif name in ("id", "data-section") and value \
                    and re.search(r"\b(evidence|status)\b", value, re.I):
                self.pending = "evidence"

    def handle_endtag(self, tag):
        if tag in self.SKIP:
            self.skip = max(0, self.skip - 1)
            return
        if self.skip:
            return
        if self.heading is not None:
            if tag == self.heading["tag"]:
                text = normalize("".join(self.heading["text"]))
                level = self.heading["level"]
                kind = self._classify(text, level)
                self._open(kind, text, level, self.heading["line"])
                self.heading = None
            return
        if tag in self.NAV and self.nav_stack and self.nav_stack[-1][0] == tag:
            self._flush()
            _tag, previous, depth = self.nav_stack.pop()
            self.current = previous
            del self.stack[depth:]
            return
        if tag in self.BLOCK:
            self._flush()

    def handle_data(self, data):
        if self.skip:
            return
        if self.heading is not None:
            self.heading["text"].append(data)
            return
        if self.current is None:
            self._open("hero", "", 0, self._line())
        if self.para_line is None and data.strip():
            self.para_line = self._line()
        self.para.append(data)

    def handle_comment(self, data):
        if self.skip or not re.search(r"\b(evidence|status)\b", data, re.I):
            return
        if self.current is not None and not self.current.blocks and self.heading is None:
            self.current.kind = "evidence"
        else:
            self.pending = "evidence"

    def close(self):
        super().close()
        self._flush()


# --------------------------------------------------------------------------- Markdown sections
COMMENT = re.compile(r"<!--(.*?)-->", re.S)


def markdown_sections(text):
    preamble = Section("hero", "", 1)
    sections = [preamble]
    state = {"current": preamble, "stack": [], "pending": None}

    def open_section(kind, heading, level, line):
        flush()
        sec = Section(kind=kind, heading=heading, line=line, level=level)
        sections.append(sec)
        state["current"] = sec
        stack = state["stack"]
        while stack and stack[-1][0] >= level:
            stack.pop()
        if level:
            stack.append((level, sec))
        state["pending"] = None

    buf, buf_line = [], [None]

    def flush():
        joined = normalize(" ".join(buf))
        if joined and state["current"] is not None:
            state["current"].blocks.append((buf_line[0] or 1, joined))
        buf.clear()
        buf_line[0] = None

    in_fence = None
    lines = text.splitlines()
    start = 0
    if lines and lines[0].strip() == "---":
        for i in range(1, len(lines)):
            if lines[i].strip() in ("---", "..."):
                start = i + 1
                break
    for n in range(start, len(lines)):
        line = lines[n]
        lineno = n + 1
        fence = re.match(r"^\s*(`{3,}|~{3,})", line)
        if fence:
            flush()
            marker = fence.group(1)[0]
            in_fence = None if in_fence == marker else marker
            continue
        if in_fence:
            continue
        comment = COMMENT.search(line)
        if comment:
            flush()
            if re.search(r"\b(evidence|status)\b", comment.group(1), re.I):
                if state["current"] is not None and not state["current"].blocks:
                    state["current"].kind = "evidence"
                else:
                    state["pending"] = "evidence"
            line = COMMENT.sub(" ", line)
            if not line.strip():
                continue
        heading = re.match(r"^\s{0,3}(#{1,6})\s+(.*?)\s*#*\s*$", line)
        if heading:
            text_ = normalize(heading.group(2))
            level = len(heading.group(1))
            pending = state["pending"]
            if pending:
                kind = pending
            elif is_nav_heading(text_):
                kind = "nav"
            elif heading_kind(text_):
                kind = heading_kind(text_)
            elif parent_of(state["stack"], level) is not None \
                    and parent_of(state["stack"], level).kind == "evidence":
                kind = "evidence"
            elif level == 1 or state["current"] is None:
                kind = "hero"
            else:
                kind = "benefit"
            open_section(kind, text_, level, lineno)
            continue
        if not line.strip():
            flush()
            continue
        if re.match(r"^\s*([-*+]|\d+[.)])\s+", line) or line.lstrip().startswith((">", "|")) \
                or re.match(r"^\s*([-*_])\s*\1\s*\1", line):
            flush()
            stripped = re.sub(r"^\s*([-*+]|\d+[.)])\s+", "", line)
            stripped = re.sub(r"^\s*>\s?", "", stripped)
            buf_line[0] = lineno
            buf.append(stripped)
            flush()
            continue
        if buf_line[0] is None:
            buf_line[0] = lineno
        buf.append(line.strip())
    flush()
    return sections


# --------------------------------------------------------------------------- evidence scope
def marker(text):
    """A short eyebrow like "Evidence, with its scope" designates its section."""
    return len(text.split()) <= 8 and designates_evidence(text)


def apply_evidence_scope(sections):
    """Designate evidence sections: a short label ("Evidence, with its scope")
    either opens its section or, trailing, designates the next one; evidence
    then covers its sub-sections (h3 cards under an evidence h2)."""
    designate = {i + 1 for i, sec in enumerate(sections)
                 if sec.kind not in ("nav", "evidence") and sec.blocks
                 and marker(sec.blocks[-1][1])}
    for sec in sections:
        if sec.kind not in ("nav", "evidence") and sec.blocks and marker(sec.blocks[0][1]):
            sec.kind = "evidence"
    stack = []
    pending = False
    for i, sec in enumerate(sections):
        if sec.kind == "nav":
            continue
        if i in designate:
            pending = True
        if pending:
            sec.kind = "evidence"
            pending = False
        if sec.level <= 0:
            if stack and stack[-1][1]:
                sec.kind = "evidence"
            stack.append((0, sec.kind == "evidence"))
            continue
        while stack and stack[-1][0] >= sec.level:
            stack.pop()
        if stack and stack[-1][1]:
            sec.kind = "evidence"
        stack.append((sec.level, sec.kind == "evidence"))


# --------------------------------------------------------------------------- scanning
def analyze(sections, patterns, path, budget):
    hits = []
    evidence = []
    for sec in sections:
        for line, block in sec.blocks:
            for sentence in split_sentences(block):
                if sec.kind == "evidence":
                    if len(sentence.split()) >= 3 and re.search(r"[.!?]$", sentence):
                        evidence.append((line, sentence, sec))
                    continue
                pat = match_patterns(sentence, sec.kind, patterns)
                if pat:
                    hits.append(Hit(path, line, sec.heading or sec.kind, sec.kind, pat.label, sentence))
    for line, sentence, sec in evidence[budget:]:
        hits.append(Hit(path, line, sec.heading or sec.kind, sec.kind, "evidence-overflow", sentence))
    return hits, len(evidence)


def suppressed(path, globs):
    probe = str(path).replace("\\", "/")
    return any(fnmatch.fnmatch(probe, g) for g in globs)


def collect_paths(args):
    files = []
    for arg in args:
        p = Path(arg)
        if p.is_dir():
            files.extend(sorted(f for f in p.rglob("*") if f.is_file() and f.suffix.lower() in EXTENSIONS))
        elif p.is_file():
            files.append(p)
        else:
            raise ConfigError(f"no such file or directory: {arg}")
    return files


def scan(path, patterns, budget):
    text = path.read_text(encoding="utf-8", errors="replace")
    if path.suffix.lower() in (".html", ".htm"):
        parser = HtmlSectionParser()
        parser.feed(text)
        parser.close()
        sections = parser.sections
    else:
        sections = markdown_sections(text)
    apply_evidence_scope(sections)
    hits, evidence = analyze(sections, patterns, str(path), budget)
    return hits, evidence


def run(argv):
    ap = argparse.ArgumentParser(prog="copy_voice_gate.py", description=__doc__.splitlines()[0])
    ap.add_argument("paths", nargs="+", help="files or directories (Markdown and HTML)")
    ap.add_argument("--patterns", default=str(DEFAULT_PATTERNS), help="pattern list")
    ap.add_argument("--suppress", default=str(DEFAULT_SUPPRESS), help="path globs out of scope")
    ap.add_argument("--no-suppress", action="store_true", help="police every path")
    ap.add_argument("--scope", metavar="FILE",
                    help="only police paths matching these globs, one per line (a page list)")
    ap.add_argument("--evidence-budget", type=int, default=EVIDENCE_BUDGET,
                    help=f"evidence sentences allowed per page (default {EVIDENCE_BUDGET})")
    ap.add_argument("--json", action="store_true", help="machine-readable result on stdout")
    ap.add_argument("--quiet", action="store_true", help="hits only, no summary")
    args = ap.parse_args(argv)
    patterns = load_patterns(args.patterns)
    globs = [] if args.no_suppress else load_suppress(args.suppress)
    scope = load_suppress(args.scope) if args.scope else None
    files = collect_paths(args.paths)
    if not files:
        raise ConfigError("no Markdown or HTML files found in the given paths")
    if args.evidence_budget < 0:
        raise ConfigError("--evidence-budget must be 0 or more")

    hits, suppressed_files, clean = [], 0, 0
    out_of_scope = 0
    evidence_total = 0
    for f in files:
        if suppressed(f, globs):
            suppressed_files += 1
            continue
        if scope is not None and not suppressed(f, scope):
            out_of_scope += 1
            continue
        file_hits, evidence = scan(f, patterns, args.evidence_budget)
        evidence_total += evidence
        hits.extend(file_hits)
        if not file_hits:
            clean += 1

    by_pattern = Counter(h.label for h in hits)
    by_section = Counter(h.kind for h in hits)
    result = {
        "files": len(files), "suppressed": suppressed_files, "out_of_scope": out_of_scope,
        "clean": clean, "evidence_sentences": evidence_total,
        "hits": [h.as_dict() for h in hits],
        "by_pattern": dict(by_pattern), "by_section": dict(by_section),
    }
    if args.json:
        print(json.dumps(result, indent=1))
    else:
        for h in hits:
            print(f"{h.path}:{h.line}: [{h.kind}: {h.section}] {h.label}: {h.text}")
        if not args.quiet:
            print(f"copy-voice: {len(hits)} hits in {len(files) - suppressed_files - out_of_scope - clean} of "
                  f"{len(files)} files ({suppressed_files} suppressed, {out_of_scope} out of scope, "
                  f"{clean} clean, {evidence_total} evidence sentences)", file=sys.stderr)
            print(f"  by pattern: {dict(by_pattern)}", file=sys.stderr)
            print(f"  by section: {dict(by_section)}", file=sys.stderr)
    return 1 if hits else 0


def main(argv=None):
    try:
        return run(sys.argv[1:] if argv is None else argv)
    except ConfigError as exc:
        print(f"copy-voice: config error: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
