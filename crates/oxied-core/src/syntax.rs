//! Colors for languages, a line at a time. All that a line has to know of
//! those before it is a [`State`], so work can go on at any line whose state
//! is known. The rules are those that matter for reading, not a grammar.

use std::ops::Range;

/// What a part of a line is; the rest is plain text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Comment,
    Keyword,
    String,
    /// Numbers, constants and names of attributes.
    Constant,
    /// Functions and sections.
    Entity,
    Tag,
    /// Variables and keys.
    Variable,
    Heading,
    Error,
}

impl Kind {
    pub const ALL: [Self; 9] = [
        Self::Comment,
        Self::Keyword,
        Self::String,
        Self::Constant,
        Self::Entity,
        Self::Tag,
        Self::Variable,
        Self::Heading,
        Self::Error,
    ];
}

/// What a line starts in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum State {
    #[default]
    Plain,
    Comment,
    /// A text that goes on after the end of a line, by what ends it.
    Quoted(char),
    /// The same with three of them, or a here-string of PowerShell.
    Long(char),
    /// Lines that are indented more than this belong to a text.
    Block(u32),
    /// Code between lines with so many of a character.
    Fence(char, u32),
    /// Until a line with a word that has this hash; tabs before it may count.
    Here(u64, bool),
    /// Inside of a tag, and the quote of a value.
    Tag(Option<char>),
    Data,
    Instruction,
}

pub type Span = (Range<usize>, Kind);

/// Colors a line without its line break. `language` is a name in
/// [`crate::languages::LANGUAGES`]. Ranges are in characters and in order.
pub fn line(language: &str, state: State, line: &[char], out: &mut Vec<Span>) -> State {
    let mut scan = Scan {
        line,
        at: 0,
        out,
        state,
    };
    match language {
        "EditorConfig" | "INI" => scan.ini(),
        "Git Ignore" => scan.ignore(),
        "JSON" => scan.json(),
        "Markdown" => scan.markdown(),
        "PowerShell" => scan.powershell(),
        "Shell Script" => scan.shell(),
        "TOML" => scan.toml(),
        "XML" => scan.xml(),
        "YAML" => scan.yaml(),
        _ => scan.state = State::Plain,
    }
    scan.state
}

struct Scan<'a> {
    line: &'a [char],
    at: usize,
    out: &'a mut Vec<Span>,
    state: State,
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

const POWERSHELL: &[&str] = &[
    "begin",
    "break",
    "catch",
    "class",
    "continue",
    "data",
    "do",
    "dynamicparam",
    "else",
    "elseif",
    "end",
    "enum",
    "exit",
    "filter",
    "finally",
    "for",
    "foreach",
    "from",
    "function",
    "hidden",
    "if",
    "in",
    "param",
    "process",
    "return",
    "static",
    "switch",
    "throw",
    "trap",
    "try",
    "until",
    "using",
    "while",
];

const SHELL: &[&str] = &[
    "alias", "break", "case", "continue", "declare", "do", "done", "elif", "else", "esac", "eval",
    "exec", "exit", "export", "fi", "for", "function", "if", "in", "local", "readonly", "return",
    "select", "set", "shift", "source", "then", "trap", "unset", "until", "while",
];

/// Whether a value without quotes is a number, a date or a constant.
fn constant(text: &[char]) -> bool {
    let text: String = text.iter().take(40).collect();
    let word = text.to_ascii_lowercase();
    if [
        "true", "false", "null", "yes", "no", "on", "off", "inf", "nan", "~", "unset",
    ]
    .contains(&word.as_str())
    {
        return true;
    }
    let number = word.trim_start_matches(['+', '-', '.']);
    number.starts_with(|c: char| c.is_ascii_digit())
        && word
            .chars()
            .all(|c| c.is_ascii_hexdigit() || "+-_.:xotz ".contains(c))
}

fn hash(word: impl Iterator<Item = char>) -> u64 {
    word.fold(0xCBF2_9CE4_8422_2325, |hash, c| {
        (hash ^ u64::from(u32::from(c))).wrapping_mul(0x0100_0000_01B3)
    })
}

impl Scan<'_> {
    fn peek(&self, by: usize) -> Option<char> {
        self.line.get(self.at + by).copied()
    }

    fn done(&self) -> bool {
        self.at >= self.line.len()
    }

    fn starts(&self, text: &str) -> bool {
        text.chars()
            .enumerate()
            .all(|(i, c)| self.peek(i) == Some(c))
    }

    fn mark(&mut self, from: usize, kind: Kind) {
        if from < self.at {
            self.out.push((from..self.at, kind));
        }
    }

    /// Goes on for as long as this holds.
    fn skip(&mut self, holds: impl Fn(char) -> bool) {
        while self.peek(0).is_some_and(&holds) {
            self.at += 1;
        }
    }

    fn blanks(&mut self) {
        self.skip(char::is_whitespace);
    }

    fn rest(&mut self, kind: Kind) {
        let from = self.at;
        self.at = self.line.len();
        self.mark(from, kind);
    }

    /// Goes behind the next place with this text; to the end without one.
    fn past(&mut self, text: &str) -> bool {
        while !self.done() {
            if self.starts(text) {
                self.at += text.chars().count();
                return true;
            }
            self.at += 1;
        }
        false
    }

    /// The rest of a text in quotes. `false` when it does not end here.
    fn quoted(&mut self, quote: char, escape: Option<char>) -> bool {
        while let Some(c) = self.peek(0) {
            self.at += 1;
            if Some(c) == escape {
                self.at = (self.at + 1).min(self.line.len());
            } else if c == quote {
                return true;
            }
        }
        false
    }

    /// A comment from here to `end`, which may be on another line.
    fn comment(&mut self, from: usize, end: &str) {
        self.state = if self.past(end) {
            State::Plain
        } else {
            State::Comment
        };
        self.mark(from, Kind::Comment);
    }

    fn slice(&self, from: usize) -> &[char] {
        &self.line[from..self.at]
    }

    fn ini(&mut self) {
        self.blanks();
        match self.peek(0) {
            None => return,
            Some('#' | ';') => return self.rest(Kind::Comment),
            Some('[') => {
                let from = self.at;
                // A name can have brackets, as `[*.{rs,[ch]}]` does.
                let last = self.line.iter().rposition(|&c| c == ']');
                self.at = last
                    .filter(|&at| at > from)
                    .map_or(self.line.len(), |at| at + 1);
                let kind = if last > Some(from) {
                    Kind::Entity
                } else {
                    Kind::Error
                };
                return self.mark(from, kind);
            }
            _ => {}
        }
        let from = self.at;
        self.skip(|c| c != '=' && c != ':');
        if self.done() {
            return;
        }
        self.mark(from, Kind::Variable);
        self.at += 1;
        self.blanks();
        let from = self.at;
        match self.peek(0) {
            Some('"' | '\'') => {
                let quote = self.line[from];
                self.at += 1;
                if self.quoted(quote, None) {
                    self.mark(from, Kind::String);
                }
            }
            _ => {
                // What follows ` ;` is a remark for most programs.
                while !self.done() && !(self.starts(" ;") || self.starts(" #")) {
                    self.at += 1;
                }
                if constant(self.slice(from)) {
                    self.mark(from, Kind::Constant);
                }
            }
        }
        self.blanks();
        if matches!(self.peek(0), Some(';' | '#')) {
            self.rest(Kind::Comment);
        }
    }

    fn ignore(&mut self) {
        if self.peek(0) == Some('#') {
            return self.rest(Kind::Comment);
        }
        if self.peek(0) == Some('!') {
            self.at = 1;
            self.mark(0, Kind::Keyword);
        }
        while let Some(c) = self.peek(0) {
            let from = self.at;
            self.at += 1;
            match c {
                '\\' => self.at = (self.at + 1).min(self.line.len()),
                '*' | '?' => self.mark(from, Kind::Constant),
                '[' if self.line[from..].contains(&']') => {
                    self.past("]");
                    self.mark(from, Kind::Constant);
                }
                _ => {}
            }
        }
    }

    fn json(&mut self) {
        if self.state == State::Comment {
            self.comment(0, "*/");
        }
        while let Some(c) = self.peek(0) {
            let from = self.at;
            match c {
                '"' => {
                    self.at += 1;
                    let ended = self.quoted('"', Some('\\'));
                    let to = self.at;
                    self.blanks();
                    let key = self.peek(0) == Some(':');
                    self.at = to;
                    let kind = match (ended, key) {
                        (false, _) => Kind::Error,
                        (_, true) => Kind::Variable,
                        _ => Kind::String,
                    };
                    self.mark(from, kind);
                }
                // Settings of many programs have them.
                '/' if self.peek(1) == Some('/') => self.rest(Kind::Comment),
                '/' if self.peek(1) == Some('*') => {
                    self.at += 2;
                    self.comment(from, "*/");
                }
                _ if word(c) || c == '-' || c == '+' => {
                    self.skip(|c| word(c) || "+-.".contains(c));
                    let text: String = self.slice(from).iter().take(6).collect();
                    let known = ["true", "false", "null"].contains(&text.as_str());
                    let number = text.trim_start_matches('-');
                    let number = number.starts_with(|c: char| c.is_ascii_digit());
                    let kind = if known || number {
                        Kind::Constant
                    } else {
                        Kind::Error
                    };
                    self.mark(from, kind);
                }
                _ => self.at += 1,
            }
        }
    }

    fn toml(&mut self) {
        if let State::Long(quote) = self.state {
            self.long(0, quote);
        }
        self.blanks();
        if self.at == self.line.iter().take_while(|c| c.is_whitespace()).count() {
            // A table, but not the line of an array: that has a comma or ends.
            let table = self.line.iter().rposition(|&c| c == ']');
            let name = |c: &char| word(*c) || " .-\"'[]:/@*+".contains(*c);
            if self.peek(0) == Some('[')
                && let Some(end) = table
                && self.line[self.at..end].iter().all(name)
                && self.line.get(self.at + 1).is_some_and(|c| *c != ']')
                && !self.line[self.at + 1..end].starts_with(&['"'])
            {
                let from = self.at;
                self.at = end + 1;
                self.mark(from, Kind::Entity);
            }
        }
        while let Some(c) = self.peek(0) {
            let from = self.at;
            match c {
                '#' => self.rest(Kind::Comment),
                '"' | '\'' if self.peek(1) == Some(c) && self.peek(2) == Some(c) => {
                    self.at += 3;
                    self.long(from, c);
                }
                '"' | '\'' => {
                    self.at += 1;
                    let ended = self.quoted(c, (c == '"').then_some('\\'));
                    let kind = match (ended, self.before_equals()) {
                        (false, _) => Kind::Error,
                        (_, true) => Kind::Variable,
                        _ => Kind::String,
                    };
                    self.mark(from, kind);
                }
                _ if word(c) || c == '-' || c == '+' => {
                    self.skip(|c| word(c) || "+-.:".contains(c));
                    // The last dot may be before a name in quotes.
                    let dotted = self.line[self.at - 1] == '.';
                    let kind = if dotted || self.before_equals() {
                        Kind::Variable
                    } else {
                        Kind::Constant
                    };
                    if kind == Kind::Variable || constant(self.slice(from)) {
                        self.mark(from, kind);
                    }
                }
                _ => self.at += 1,
            }
        }
    }

    /// Whether `=` or `.` comes next, as after the name of a key.
    fn before_equals(&self) -> bool {
        let mut rest = self.line[self.at..].iter().filter(|c| !c.is_whitespace());
        matches!(rest.next(), Some('=' | '.'))
    }

    /// The rest of a text that ends with three quotes.
    fn long(&mut self, from: usize, quote: char) {
        let escape = (quote == '"').then_some('\\');
        self.state = State::Long(quote);
        while let Some(c) = self.peek(0) {
            if [0, 1, 2].iter().all(|&by| self.peek(by) == Some(quote)) {
                // It can end with one or two of them.
                self.skip(|c| c == quote);
                self.state = State::Plain;
                break;
            }
            self.at = (self.at + 1 + usize::from(Some(c) == escape)).min(self.line.len());
        }
        self.mark(from, Kind::String);
    }

    fn yaml(&mut self) {
        let indent = self.line.iter().take_while(|&&c| c == ' ').count();
        match self.state {
            State::Block(outer) => {
                if indent >= self.line.len() || indent as u32 > outer {
                    return self.rest(Kind::String);
                }
                self.state = State::Plain;
            }
            State::Quoted(quote) => {
                if !self.quoted(quote, (quote == '"').then_some('\\')) {
                    return self.mark(0, Kind::String);
                }
                self.state = State::Plain;
                self.mark(0, Kind::String);
            }
            _ => {}
        }
        if self.at == 0 {
            if self.starts("---") || self.starts("...") {
                self.at = 3;
                self.mark(0, Kind::Keyword);
            } else if self.peek(0) == Some('%') {
                return self.rest(Kind::Keyword);
            }
        }
        // The deepest `- ` or key before a text is what it is indented from.
        let mut outer = indent;
        while let Some(c) = self.peek(0) {
            let from = self.at;
            let first = from == 0 || self.line[from - 1].is_whitespace();
            match c {
                _ if c.is_whitespace() => self.blanks(),
                '#' if first => self.rest(Kind::Comment),
                '-' | '?' if first && self.peek(1).is_none_or(char::is_whitespace) => {
                    self.at += 1;
                    self.blanks();
                    let key = self.line[self.at..].windows(2).any(|w| w == [':', ' ']);
                    if key || self.line.last() == Some(&':') {
                        outer = self.at;
                    }
                }
                '"' | '\'' => {
                    self.at += 1;
                    let ended = self.quoted(c, (c == '"').then_some('\\'));
                    if !ended {
                        self.state = State::Quoted(c);
                    }
                    let key = self.peek(0) == Some(':');
                    self.mark(from, if key { Kind::Variable } else { Kind::String });
                }
                '&' | '*' | '!' if first => {
                    self.skip(|c| !c.is_whitespace() && !",]}".contains(c));
                    self.mark(from, Kind::Entity);
                }
                '|' | '>' if first => {
                    self.skip(|c| "|>+-0123456789".contains(c));
                    self.mark(from, Kind::Keyword);
                    self.blanks();
                    if self.done() || self.peek(0) == Some('#') {
                        self.state = State::Block(outer as u32);
                    }
                }
                ',' | '[' | ']' | '{' | '}' | ':' => self.at += 1,
                _ => self.yaml_word(from),
            }
        }
    }

    /// A key, or a value without quotes.
    fn yaml_word(&mut self, from: usize) {
        while let Some(c) = self.peek(0) {
            let next = self.peek(1);
            if c == ':' && next.is_none_or(char::is_whitespace) {
                return self.mark(from, Kind::Variable);
            }
            if ",]}".contains(c) || c == ' ' && next == Some('#') {
                break;
            }
            self.at += 1;
        }
        let text = self.slice(from);
        let len = text.len() - text.iter().rev().take_while(|c| c.is_whitespace()).count();
        if constant(&text[..len]) {
            self.out.push((from..from + len, Kind::Constant));
        }
    }

    fn xml(&mut self) {
        loop {
            let from = self.at;
            match self.state {
                State::Comment => self.comment(from, "-->"),
                State::Data => {
                    if self.past("]]>") {
                        self.state = State::Plain;
                    }
                    self.mark(from, Kind::String);
                }
                State::Instruction => {
                    if self.past(">") {
                        self.state = State::Plain;
                    }
                    self.mark(from, Kind::Keyword);
                }
                State::Tag(Some(quote)) => {
                    if self.quoted(quote, None) {
                        self.state = State::Tag(None);
                    }
                    self.mark(from, Kind::String);
                }
                State::Tag(None) => self.xml_tag(),
                _ => {}
            }
            if self.done() {
                return;
            }
            if self.state != State::Plain {
                continue;
            }
            self.skip(|c| c != '<' && c != '&');
            let from = self.at;
            if self.starts("<!--") {
                self.at += 4;
                self.comment(from, "-->");
            } else if self.starts("<![CDATA[") {
                self.state = State::Data;
            } else if self.starts("<?") || self.starts("<!") {
                self.state = State::Instruction;
            } else if self.starts("<") {
                self.at += 1;
                self.skip(|c| c == '/');
                self.skip(|c| word(c) || ":.-".contains(c));
                if self.at > from + 1 {
                    self.mark(from, Kind::Tag);
                    self.state = State::Tag(None);
                }
            } else if self.starts("&") {
                self.at += 1;
                self.skip(|c| word(c) || c == '#');
                if self.peek(0) == Some(';') {
                    self.at += 1;
                    self.mark(from, Kind::Constant);
                }
            }
        }
    }

    fn xml_tag(&mut self) {
        while let Some(c) = self.peek(0) {
            let from = self.at;
            match c {
                '>' => {
                    self.at += 1;
                    self.state = State::Plain;
                    return self.mark(from, Kind::Tag);
                }
                '"' | '\'' => {
                    self.at += 1;
                    if !self.quoted(c, None) {
                        self.state = State::Tag(Some(c));
                    }
                    self.mark(from, Kind::String);
                }
                '/' => {
                    self.at += 1;
                    self.mark(from, Kind::Tag);
                }
                // The one before was never closed.
                '<' => {
                    self.state = State::Plain;
                    return;
                }
                _ if word(c) => {
                    self.skip(|c| word(c) || ":.-".contains(c));
                    self.mark(from, Kind::Constant);
                }
                _ => self.at += 1,
            }
        }
    }

    fn markdown(&mut self) {
        let indent = self.line.iter().take_while(|&&c| c == ' ').count();
        let fence = |c: char| self.line[indent..].iter().take_while(|&&d| d == c).count();
        match self.state {
            State::Fence(c, count) => {
                let same = fence(c);
                let only = self.line[indent + same..].iter().all(|c| c.is_whitespace());
                if same >= count as usize && only {
                    self.state = State::Plain;
                }
                return self.rest(Kind::String);
            }
            State::Comment => self.comment(0, "-->"),
            _ => {}
        }
        if self.at == 0 {
            for c in ['`', '~'] {
                let count = fence(c);
                // Code within a line can have three of them, too.
                let info = self.line[indent + count..].contains(&'`');
                if count >= 3 && !(c == '`' && info) {
                    self.state = State::Fence(c, count as u32);
                    return self.rest(Kind::String);
                }
            }
            self.at = indent;
            let level = fence('#');
            let after = self.line.get(indent + level);
            if (1..=6).contains(&level) && indent < 4 && after.is_none_or(|c| c.is_whitespace()) {
                return self.rest(Kind::Heading);
            }
            let from = self.at;
            if self.peek(0) == Some('>') {
                self.skip(|c| c == '>' || c == ' ');
                self.mark(from, Kind::Comment);
            }
            let from = self.at;
            let rule = self.line[from..].iter().filter(|c| !c.is_whitespace());
            let rule: Vec<char> = rule.take(200).copied().collect();
            if rule.len() >= 3 && "-*_=".contains(rule[0]) && rule.iter().all(|c| *c == rule[0]) {
                return self.rest(Kind::Keyword);
            }
            self.skip(|c| c.is_ascii_digit());
            let number = self.at > from && matches!(self.peek(0), Some('.' | ')'));
            let sign = self.at == from && matches!(self.peek(0), Some('-' | '*' | '+'));
            if (number || sign) && self.peek(1) == Some(' ') {
                self.at += 1;
                self.mark(from, Kind::Keyword);
            }
        }
        while let Some(c) = self.peek(0) {
            let from = self.at;
            match c {
                '\\' => self.at = (self.at + 2).min(self.line.len()),
                '`' => {
                    self.skip(|c| c == '`');
                    let ticks = "`".repeat(self.at - from);
                    if self.past(&ticks) {
                        self.mark(from, Kind::String);
                    }
                }
                '<' if self.starts("<!--") => {
                    self.at += 4;
                    self.comment(from, "-->");
                }
                ']' if self.peek(1) == Some('(') => {
                    self.at += 2;
                    let from = self.at;
                    self.skip(|c| c != ')');
                    self.mark(from, Kind::Constant);
                }
                'h' if self.starts("https://") || self.starts("http://") => {
                    self.skip(|c| !c.is_whitespace() && !"<>()[]\"".contains(c));
                    self.mark(from, Kind::Constant);
                }
                _ => self.at += 1,
            }
        }
    }

    /// `$name`, `${name}` and `$env:name`; `$` is at `from`.
    fn variable(&mut self, from: usize, scopes: bool) -> bool {
        self.at = from + 1;
        match self.peek(0) {
            Some('{') => {
                self.past("}");
            }
            Some(c) if word(c) => {
                self.skip(word);
                if scopes && self.peek(0) == Some(':') && self.peek(1).is_some_and(word) {
                    self.at += 1;
                    self.skip(word);
                }
            }
            Some('?' | '$' | '!' | '#' | '@' | '*' | '^' | '-') => self.at += 1,
            _ => return false,
        }
        self.mark(from, Kind::Variable);
        true
    }

    /// The rest of a text in double quotes, with the variables in it.
    fn expanded(&mut self, mut from: usize, escape: char, scopes: bool) {
        self.state = State::Quoted('"');
        while let Some(c) = self.peek(0) {
            if c == escape {
                self.at = (self.at + 2).min(self.line.len());
            } else if c == '"' {
                self.at += 1;
                self.state = State::Plain;
                break;
            } else if c == '$' && self.peek(1).is_some_and(|c| word(c) || c == '{') {
                self.mark(from, Kind::String);
                self.variable(self.at, scopes);
                from = self.at;
            } else {
                self.at += 1;
            }
        }
        self.mark(from, Kind::String);
    }

    fn single(&mut self, from: usize) {
        self.state = if self.quoted('\'', None) {
            State::Plain
        } else {
            State::Quoted('\'')
        };
        self.mark(from, Kind::String);
    }

    fn powershell(&mut self) {
        match self.state {
            State::Comment => self.comment(0, "#>"),
            State::Quoted('"') => self.expanded(0, '`', true),
            State::Quoted(_) => self.single(0),
            State::Long(quote) => {
                // Only at the start of a line.
                if self.starts(&format!("{quote}@")) {
                    self.at = 2;
                    self.state = State::Plain;
                    self.mark(0, Kind::String);
                } else {
                    return self.rest(Kind::String);
                }
            }
            _ => {}
        }
        // `function` or `class` was just before.
        let mut naming = false;
        while let Some(c) = self.peek(0) {
            let from = self.at;
            let before = from.checked_sub(1).map(|at| self.line[at]);
            match c {
                '<' if self.peek(1) == Some('#') => {
                    self.at += 2;
                    self.comment(from, "#>");
                }
                '#' if !before.is_some_and(word) => self.rest(Kind::Comment),
                '`' => self.at = (self.at + 2).min(self.line.len()),
                '@' if matches!(self.peek(1), Some('"' | '\''))
                    && self.line[from + 2..].iter().all(|c| c.is_whitespace()) =>
                {
                    self.state = State::Long(self.line[from + 1]);
                    self.rest(Kind::String);
                }
                '"' => {
                    self.at += 1;
                    self.expanded(from, '`', true);
                }
                '\'' => {
                    self.at += 1;
                    self.single(from);
                }
                '$' | '@' => {
                    if !(c == '$' || self.peek(1).is_some_and(word)) || !self.variable(from, true) {
                        self.at = from + 1;
                    }
                }
                '[' => {
                    self.at += 1;
                    self.skip(|c| word(c) || ".[]".contains(c));
                    let name = self.slice(from + 1);
                    let named = name.first().is_some_and(|c| c.is_alphabetic());
                    // An index comes right after what it belongs to.
                    if named && name.contains(&']') && !before.is_some_and(|c| word(c) || c == ')')
                    {
                        self.mark(from, Kind::Constant);
                    } else {
                        self.at = from + 1;
                    }
                }
                '-' if before.is_none_or(|c| !word(c))
                    && self.peek(1).is_some_and(char::is_alphabetic) =>
                {
                    self.at += 1;
                    self.skip(word);
                    self.mark(from, Kind::Keyword);
                }
                _ if word(c) => {
                    self.skip(|c| word(c) || c == '-');
                    let text: String = self.slice(from).iter().take(80).collect();
                    let text = text.to_ascii_lowercase();
                    let member = before == Some('.') || before == Some(':');
                    if std::mem::take(&mut naming) {
                        self.mark(from, Kind::Entity);
                    } else if member {
                    } else if POWERSHELL.contains(&text.as_str()) {
                        naming = ["function", "filter", "class", "enum"].contains(&text.as_str());
                        self.mark(from, Kind::Keyword);
                    } else if c.is_ascii_digit() {
                        self.mark(from, Kind::Constant);
                    } else if text.contains('-') {
                        self.mark(from, Kind::Entity);
                    }
                }
                _ => self.at += 1,
            }
        }
    }

    fn shell(&mut self) {
        match self.state {
            State::Quoted('"') => self.expanded(0, '\\', false),
            State::Quoted(_) => self.single(0),
            State::Here(end, tabs) => {
                let skipped = self.line.iter().take_while(|&&c| tabs && c == '\t').count();
                if hash(self.line[skipped..].iter().copied()) == end {
                    self.state = State::Plain;
                }
                return self.rest(Kind::String);
            }
            _ => {}
        }
        let mut here = None;
        while let Some(c) = self.peek(0) {
            let from = self.at;
            let before = from.checked_sub(1).map(|at| self.line[at]);
            match c {
                '\\' => self.at = (self.at + 2).min(self.line.len()),
                '#' if before.is_none_or(|c| c.is_whitespace() || c == ';') => {
                    self.rest(Kind::Comment);
                }
                '"' => {
                    self.at += 1;
                    self.expanded(from, '\\', false);
                }
                '\'' => {
                    self.at += 1;
                    self.single(from);
                }
                '$' => {
                    if !self.variable(from, false) {
                        self.at = from + 1;
                    }
                }
                '<' if self.starts("<<<") => self.at += 3,
                '<' if self.starts("<<") => {
                    self.at += 2;
                    let tabs = self.peek(0) == Some('-');
                    self.at += usize::from(tabs);
                    self.blanks();
                    let name = self.at;
                    self.skip(|c| word(c) || "'\"\\-.".contains(c));
                    let quotes = |c: &char| !"'\"\\".contains(*c);
                    let word: Vec<char> = self.slice(name).iter().copied().filter(quotes).collect();
                    if word.first().is_some_and(|c| !c.is_ascii_digit()) {
                        here = Some(State::Here(hash(word.into_iter()), tabs));
                        self.mark(from, Kind::Keyword);
                    }
                }
                _ if word(c) => {
                    self.skip(|c| word(c) || c == '-');
                    let text: String = self.slice(from).iter().take(12).collect();
                    let alone = before.is_none_or(|c| c.is_whitespace() || ";&|(".contains(c));
                    if !alone {
                    } else if self.starts("()") {
                        self.mark(from, Kind::Entity);
                    } else if self.peek(0) == Some('=') {
                        self.mark(from, Kind::Variable);
                    } else if SHELL.contains(&text.as_str()) {
                        self.mark(from, Kind::Keyword);
                    }
                }
                _ => self.at += 1,
            }
        }
        if let (Some(here), State::Plain) = (here, self.state) {
            self.state = here;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::languages::LANGUAGES;

    /// The colored parts of a text, a letter for each kind.
    fn colors(language: &str, text: &str) -> Vec<String> {
        let (mut state, mut all) = (State::Plain, Vec::new());
        for one in text.lines() {
            let chars: Vec<char> = one.chars().collect();
            let mut spans = Vec::new();
            state = line(language, state, &chars, &mut spans);
            let mut last = 0;
            for (range, kind) in spans {
                assert!(range.start >= last && range.end <= chars.len(), "{one}");
                last = range.end;
                let text: String = chars[range].iter().collect();
                all.push(format!("{}:{text}", &format!("{kind:?}")[..2]));
            }
        }
        all
    }

    #[test]
    fn settings_have_sections_and_keys() {
        assert_eq!(
            colors(
                "INI",
                "; hi\n[a b]\nname = text ; no\nn=0x1F\nq=\"x\"\nplain"
            ),
            [
                "Co:; hi", "En:[a b]", "Va:name ", "Co:; no", "Va:n", "Co:0x1F", "Va:q", "St:\"x\""
            ]
        );
        assert_eq!(
            colors("EditorConfig", "[*.{rs,[ch]}]\nindent_size = 4"),
            ["En:[*.{rs,[ch]}]", "Va:indent_size ", "Co:4"]
        );
        assert_eq!(
            colors("Git Ignore", "# x\n!a/*.[ch]\n\\#b"),
            ["Co:# x", "Ke:!", "Co:*", "Co:[ch]"]
        );
    }

    #[test]
    fn toml_has_tables_and_long_texts() {
        let text = "[a.\"b c\"] # x\n[[bin]]\nk.\"l\" = [1, 'x']\nd = 1979-05-27T07:32:00Z\n\
                    t = \"\"\"one\n# two\n\"\"\" # end\nl = [\n  \"x\", true,\n]\nbad = \"x";
        assert_eq!(
            colors("TOML", text),
            [
                "En:[a.\"b c\"]",
                "Co:# x",
                "En:[[bin]]",
                "Va:k.",
                "Va:\"l\"",
                "Co:1",
                "St:'x'",
                "Va:d",
                "Co:1979-05-27T07:32:00Z",
                "Va:t",
                "St:\"\"\"one",
                "St:# two",
                "St:\"\"\"",
                "Co:# end",
                "Va:l",
                "St:\"x\"",
                "Co:true",
                "Va:bad",
                "Er:\"x",
            ]
        );
    }

    #[test]
    fn json_tells_keys_from_texts() {
        assert_eq!(
            colors(
                "JSON",
                "{\"a\\\"\" : \"b\", \"c\":[-1.5e3,true,no]} // x\n/* 1\n2 */ null"
            ),
            [
                "Va:\"a\\\"\"",
                "St:\"b\"",
                "Va:\"c\"",
                "Co:-1.5e3",
                "Co:true",
                "Er:no",
                "Co:// x",
                "Co:/* 1",
                "Co:2 */",
                "Co:null",
            ]
        );
    }

    #[test]
    fn yaml_has_blocks() {
        let text = "%YAML 1.2\n---\na: 1 # x\nurl: http://x#y\nb: |\n  text: no\n\n  more\nc: \"d\n  e\"\n\
                    - &n k: >-\n    in\n  l: *n\n- [yes, no way]";
        assert_eq!(
            colors("YAML", text),
            [
                "Ke:%YAML 1.2",
                "Ke:---",
                "Va:a",
                "Co:1",
                "Co:# x",
                "Va:url",
                "Va:b",
                "Ke:|",
                "St:  text: no",
                "St:  more",
                "Va:c",
                "St:\"d",
                "St:  e\"",
                "En:&n",
                "Va:k",
                "Ke:>-",
                "St:    in",
                "Va:l",
                "En:*n",
                "Co:yes",
            ]
        );
    }

    #[test]
    fn xml_goes_over_lines() {
        let text = "<?xml version=\"1\"?>\n<a:b c=\"d\n e\" f='g'/>x &amp; y < z\n<!-- <i>\n --><i>\
                    <![CDATA[<b>\n]]></i>";
        assert_eq!(
            colors("XML", text),
            [
                "Ke:<?xml version=\"1\"?>",
                "Ta:<a:b",
                "Co:c",
                "St:\"d",
                "St: e\"",
                "Co:f",
                "St:'g'",
                "Ta:/",
                "Ta:>",
                "Co:&amp;",
                "Co:<!-- <i>",
                "Co: -->",
                "Ta:<i",
                "Ta:>",
                "St:<![CDATA[<b>",
                "St:]]>",
                "Ta:</i",
                "Ta:>",
            ]
        );
    }

    #[test]
    fn markdown_has_fences() {
        let text = "# Title\n#no\n- a `b` [c](d)\n> q\n***\n```sh\n# x\n```\n1. see https://x.y\n\
                    <!-- a\nb --> c";
        assert_eq!(
            colors("Markdown", text),
            [
                "He:# Title",
                "Ke:-",
                "St:`b`",
                "Co:d",
                "Co:> ",
                "Ke:***",
                "St:```sh",
                "St:# x",
                "St:```",
                "Ke:1.",
                "Co:https://x.y",
                "Co:<!-- a",
                "Co:b -->",
            ]
        );
    }

    #[test]
    fn powershell_has_here_strings() {
        let text = "<# a\nb #> function Get-It([string]$x) {\n  if ($env:A -eq \"b $x`\"\") { @'\n\
                    $no\n '@\n'@ }\n} # end";
        assert_eq!(
            colors("PowerShell", text),
            [
                "Co:<# a",
                "Co:b #>",
                "Ke:function",
                "En:Get-It",
                "Co:[string]",
                "Va:$x",
                "Ke:if",
                "Va:$env:A",
                "Ke:-eq",
                "St:\"b ",
                "Va:$x",
                "St:`\"\"",
                "St:@'",
                "St:$no",
                "St: '@",
                "St:'@",
                "Co:# end",
            ]
        );
    }

    #[test]
    fn shell_has_here_documents() {
        let text = "#!/bin/sh\nA=1 # x\nif [ \"$A\" ]; then cat <<-'END'\nfi $A\n\tEND\nfi\n\
                    go() { echo 'a\nb' a#b ${A}; }";
        assert_eq!(
            colors("Shell Script", text),
            [
                "Co:#!/bin/sh",
                "Va:A",
                "Co:# x",
                "Ke:if",
                "St:\"",
                "Va:$A",
                "St:\"",
                "Ke:then",
                "Ke:<<-'END'",
                "St:fi $A",
                "St:\tEND",
                "Ke:fi",
                "En:go",
                "St:'a",
                "St:b'",
                "Va:${A}",
            ]
        );
    }

    #[test]
    fn nonsense_is_no_problem_for_any_language() {
        // Every state meets every sign, also at the end of a line.
        let signs: Vec<char> = "\"'`#<>!-=[]{}()$@\\/*&|~:;,.%?x1é \t".chars().collect();
        let mut random = 7u64;
        for language in &LANGUAGES {
            let mut state = State::Plain;
            for _ in 0..20_000 {
                let mut one = Vec::new();
                random ^= random << 13;
                random ^= random >> 7;
                random ^= random << 17;
                let mut bits = random;
                for _ in 0..random % 12 {
                    one.push(signs[(bits % signs.len() as u64) as usize]);
                    bits = bits.rotate_left(9) ^ random >> 3;
                }
                let mut spans = Vec::new();
                state = line(language.name, state, &one, &mut spans);
                let mut last = 0;
                for (range, _) in spans {
                    assert!(range.start >= last && range.start < range.end, "{one:?}");
                    assert!(range.end <= one.len(), "{one:?}");
                    last = range.end;
                }
            }
        }
    }
}
