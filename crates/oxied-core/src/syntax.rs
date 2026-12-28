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
    /// A long text of Python that shows values, by its quote.
    Format(char),
    /// What a part of JavaScript is in: a quote, `*` for a comment or a blank
    /// for code. The number has a byte for each template around it, with how
    /// many braces are open there.
    Nested(char, u64),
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
        "Batch" => scan.batch(),
        "EditorConfig" | "INI" => scan.ini(),
        "Git Ignore" => scan.ignore(),
        "JavaScript" => scan.script(false),
        "JSON" => scan.json(),
        "Lua" => scan.lua(),
        "Markdown" => scan.markdown(),
        "PowerShell" => scan.powershell(),
        "Python" => scan.python(),
        "Shell Script" => scan.shell(),
        "SQL" => scan.sql(),
        "TOML" => scan.toml(),
        "TypeScript" => scan.script(true),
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

// These lists are in order, for a quick search.
const PYTHON: &[&str] = &[
    "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif",
    "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda",
    "nonlocal", "not", "or", "pass", "raise", "return", "try", "while", "with", "yield",
];

const SCRIPT: &[&str] = &[
    "async",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "export",
    "extends",
    "finally",
    "for",
    "function",
    "if",
    "import",
    "in",
    "instanceof",
    "let",
    "new",
    "return",
    "super",
    "switch",
    "this",
    "throw",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

/// Words that are keywords only before another one, or a value.
const SCRIPT_SOFT: &[&str] = &["get", "set", "static"];

const TYPE_SOFT: &[&str] = &[
    "abstract",
    "accessor",
    "asserts",
    "declare",
    "enum",
    "get",
    "global",
    "implements",
    "infer",
    "interface",
    "keyof",
    "module",
    "namespace",
    "override",
    "private",
    "protected",
    "public",
    "readonly",
    "set",
    "static",
    "type",
    "unique",
];

/// Those that also need something before them.
const BETWEEN: &[&str] = &["as", "from", "is", "of", "satisfies"];

const TYPES: &[&str] = &[
    "any",
    "bigint",
    "boolean",
    "never",
    "number",
    "object",
    "string",
    "symbol",
    "undefined",
    "unknown",
    "void",
];

const BATCH: &[&str] = &[
    "call",
    "defined",
    "do",
    "else",
    "endlocal",
    "equ",
    "errorlevel",
    "exist",
    "exit",
    "for",
    "geq",
    "goto",
    "gtr",
    "if",
    "in",
    "leq",
    "lss",
    "neq",
    "not",
    "pause",
    "setlocal",
    "shift",
];

const COMMANDS: &[&str] = &[
    "assoc", "cd", "chdir", "cls", "color", "copy", "date", "del", "dir", "echo", "erase", "ftype",
    "md", "mkdir", "mklink", "move", "path", "popd", "prompt", "pushd", "rd", "ren", "rename",
    "rmdir", "set", "start", "time", "title", "type", "ver", "verify", "vol",
];

const LUA: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "for", "function", "goto", "if", "in", "local",
    "not", "or", "repeat", "return", "then", "until", "while",
];

const SQL: &[&str] = &[
    "add",
    "all",
    "alter",
    "analyze",
    "and",
    "any",
    "as",
    "asc",
    "auto_increment",
    "autoincrement",
    "backup",
    "begin",
    "between",
    "by",
    "cascade",
    "case",
    "check",
    "close",
    "collate",
    "column",
    "commit",
    "constraint",
    "create",
    "cross",
    "cursor",
    "database",
    "deallocate",
    "declare",
    "default",
    "deferrable",
    "deferred",
    "delete",
    "desc",
    "describe",
    "distinct",
    "do",
    "drop",
    "each",
    "else",
    "elseif",
    "elsif",
    "end",
    "escape",
    "except",
    "exec",
    "execute",
    "exists",
    "explain",
    "fetch",
    "filter",
    "first",
    "following",
    "for",
    "foreign",
    "from",
    "full",
    "function",
    "go",
    "grant",
    "group",
    "having",
    "if",
    "ignore",
    "ilike",
    "in",
    "index",
    "inner",
    "inout",
    "insert",
    "instead",
    "intersect",
    "interval",
    "into",
    "is",
    "isolation",
    "join",
    "key",
    "language",
    "last",
    "lateral",
    "left",
    "like",
    "limit",
    "lock",
    "loop",
    "materialized",
    "merge",
    "minus",
    "natural",
    "next",
    "no",
    "not",
    "nothing",
    "nulls",
    "of",
    "off",
    "offset",
    "on",
    "only",
    "open",
    "or",
    "order",
    "out",
    "outer",
    "over",
    "partition",
    "perform",
    "plpgsql",
    "preceding",
    "primary",
    "print",
    "procedure",
    "raise",
    "range",
    "recursive",
    "references",
    "release",
    "rename",
    "replace",
    "restrict",
    "return",
    "returning",
    "returns",
    "revoke",
    "right",
    "rollback",
    "row",
    "rows",
    "savepoint",
    "schema",
    "select",
    "sequence",
    "set",
    "some",
    "start",
    "table",
    "temp",
    "temporary",
    "then",
    "to",
    "top",
    "transaction",
    "trigger",
    "truncate",
    "unbounded",
    "union",
    "unique",
    "unlock",
    "update",
    "use",
    "using",
    "vacuum",
    "values",
    "view",
    "when",
    "where",
    "while",
    "window",
    "with",
    "within",
    "without",
    "work",
];

const SQL_TYPES: &[&str] = &[
    "array",
    "bigint",
    "bigserial",
    "binary",
    "bit",
    "blob",
    "bool",
    "boolean",
    "bytea",
    "char",
    "character",
    "clob",
    "date",
    "datetime",
    "datetime2",
    "decimal",
    "double",
    "enum",
    "float",
    "int",
    "integer",
    "json",
    "jsonb",
    "long",
    "longblob",
    "longtext",
    "mediumint",
    "mediumtext",
    "money",
    "nchar",
    "ntext",
    "number",
    "numeric",
    "nvarchar",
    "nvarchar2",
    "precision",
    "real",
    "rowversion",
    "serial",
    "smallint",
    "smallserial",
    "text",
    "time",
    "timestamp",
    "timestamptz",
    "tinyint",
    "tinytext",
    "uniqueidentifier",
    "uuid",
    "varbinary",
    "varchar",
    "varchar2",
    "varying",
    "xml",
];

fn among(words: &[&str], word: &str) -> bool {
    words.binary_search(&word).is_ok()
}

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
            self.long(0, quote, (quote == '"').then_some('\\'));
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
                    self.long(from, c, (c == '"').then_some('\\'));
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
    fn long(&mut self, from: usize, quote: char, escape: Option<char>) {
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

    /// The next character that is no blank.
    fn next(&self) -> Option<char> {
        let mut rest = self.line[self.at..].iter();
        rest.find(|c| !c.is_whitespace()).copied()
    }

    /// The word from here, too long ones cut.
    fn text(&self, from: usize) -> String {
        self.slice(from).iter().take(20).collect()
    }

    fn number(&mut self) {
        let from = self.at;
        let hex = self.peek(0) == Some('0') && matches!(self.peek(1), Some('x' | 'X'));
        while let Some(c) = self.peek(0) {
            let digit = self.peek(1).is_some_and(|c| c.is_ascii_digit());
            let sign = "+-".contains(c) && "eE".contains(self.line[self.at.max(1) - 1]) && !hex;
            if !(word(c) || (c == '.' || sign) && digit) {
                break;
            }
            self.at += 1;
        }
        self.mark(from, Kind::Constant);
    }

    /// The rest of a text that ends with its line, unless that has `\` at its
    /// end. Tells whether it goes on.
    fn short(&mut self, quote: char) -> bool {
        while let Some(c) = self.peek(0) {
            self.at += 1;
            if c == '\\' {
                if self.done() {
                    return true;
                }
                self.at += 1;
            } else if c == quote {
                break;
            }
        }
        false
    }

    /// The same as a part of its own, where a line starts in [`State::Quoted`].
    fn quotes(&mut self, from: usize, quote: char) {
        self.state = if self.short(quote) {
            State::Quoted(quote)
        } else {
            State::Plain
        };
        self.mark(from, Kind::String);
    }

    /// The rest of a text of Python with values in braces.
    fn format(&mut self, mut from: usize, quote: char, long: bool) {
        self.state = if long {
            State::Format(quote)
        } else {
            State::Plain
        };
        while let Some(c) = self.peek(0) {
            if c == '\\' {
                self.at = (self.at + 2).min(self.line.len());
            } else if c == quote && !long {
                self.at += 1;
                break;
            } else if c == quote && [1, 2].iter().all(|&by| self.peek(by) == Some(quote)) {
                self.skip(|c| c == quote);
                self.state = State::Plain;
                break;
            } else if c == '{' && self.peek(1) == Some('{') {
                self.at += 2;
            } else if c == '{'
                && let Some(len) = self.braces()
            {
                self.mark(from, Kind::String);
                from = self.at;
                self.at += len;
                self.mark(from, Kind::Variable);
                from = self.at;
            } else {
                self.at += 1;
            }
        }
        self.mark(from, Kind::String);
    }

    /// How long a part in braces is that ends on this line.
    fn braces(&self) -> Option<usize> {
        let mut open = 0;
        for (i, c) in self.line[self.at..].iter().enumerate() {
            match c {
                '{' => open += 1,
                '}' if open == 1 => return Some(i + 1),
                '}' => open -= 1,
                _ => {}
            }
        }
        None
    }

    fn python(&mut self) {
        match self.state {
            State::Long(quote) => self.long(0, quote, Some('\\')),
            State::Format(quote) => self.format(0, quote, true),
            State::Quoted(quote) => self.quotes(0, quote),
            _ => {}
        }
        let mut first = self.at == 0;
        let mut naming = false;
        while let Some(c) = self.peek(0) {
            let from = self.at;
            if c.is_whitespace() {
                self.blanks();
                continue;
            }
            let start = std::mem::take(&mut first);
            match c {
                '#' => self.rest(Kind::Comment),
                '"' | '\'' => self.python_text(from, ""),
                '@' if start => {
                    self.at += 1;
                    self.skip(|c| word(c) || c == '.');
                    self.mark(from, Kind::Entity);
                }
                _ if c.is_ascii_digit() => self.number(),
                _ if word(c) => {
                    self.skip(word);
                    let text = self.text(from);
                    let small = text.to_ascii_lowercase();
                    let member = from > 0 && self.line[from - 1] == '.';
                    let prefix = ["r", "u", "b", "f", "t", "br", "rb", "fr", "rf", "tr", "rt"];
                    if matches!(self.peek(0), Some('"' | '\'')) && prefix.contains(&small.as_str())
                    {
                        self.python_text(from, &small);
                        continue;
                    }
                    // These can be names as well.
                    let soft = start
                        && self.peek(0) == Some(' ')
                        && match text.as_str() {
                            "match" | "case" => {
                                self.next() != Some('=') && self.line[self.at..].contains(&':')
                            }
                            "type" => self.next().is_some_and(word),
                            _ => false,
                        };
                    if std::mem::take(&mut naming) {
                        self.mark(from, Kind::Entity);
                    } else if !member && (soft || among(PYTHON, &text)) {
                        naming = ["def", "class"].contains(&text.as_str());
                        self.mark(from, Kind::Keyword);
                    } else if !member && ["True", "False", "None"].contains(&text.as_str()) {
                        self.mark(from, Kind::Constant);
                    } else if !member && ["self", "cls"].contains(&text.as_str()) {
                        self.mark(from, Kind::Variable);
                    } else if self.peek(0) == Some('(') {
                        self.mark(from, Kind::Entity);
                    }
                }
                _ => self.at += 1,
            }
        }
    }

    /// A text of Python from its quote; what is before that is at `from`.
    fn python_text(&mut self, from: usize, prefix: &str) {
        let quote = self.line[self.at];
        let long = [1, 2].iter().all(|&by| self.peek(by) == Some(quote));
        self.at += if long { 3 } else { 1 };
        if prefix.contains(['f', 't']) {
            self.format(from, quote, long);
        } else if long {
            self.long(from, quote, Some('\\'));
        } else {
            self.quotes(from, quote);
        }
    }

    /// JavaScript, and what TypeScript adds to it.
    fn script(&mut self, typed: bool) {
        let (mut inside, mut nest) = match self.state {
            State::Nested(inside, nest) => (inside, nest),
            _ => (' ', 0),
        };
        if inside == ' ' && self.starts("#!") {
            return self.rest(Kind::Comment);
        }
        // Whether a value was just before: then `/` divides.
        let (mut value, mut naming) = (false, false);
        let mut start = None;
        loop {
            let from = start.take().unwrap_or(self.at);
            match inside {
                '*' => {
                    if self.past("*/") {
                        inside = ' ';
                    }
                    self.mark(from, Kind::Comment);
                }
                '`' => {
                    while let Some(c) = self.peek(0) {
                        if c == '\\' {
                            self.at = (self.at + 2).min(self.line.len());
                        } else if c == '`' {
                            self.at += 1;
                            (inside, value) = (' ', true);
                            break;
                        } else if self.starts("${") {
                            break;
                        } else {
                            self.at += 1;
                        }
                    }
                    self.mark(from, Kind::String);
                    if inside == '`' && !self.done() {
                        let from = self.at;
                        self.at += 2;
                        self.mark(from, Kind::Keyword);
                        (inside, value, nest) = (' ', false, nest << 8 | 1);
                    }
                }
                ' ' => {}
                quote => {
                    if !self.short(quote) {
                        (inside, value) = (' ', true);
                    }
                    self.mark(from, Kind::String);
                }
            }
            let Some(c) = self.peek(0) else { break };
            let from = self.at;
            let before = from.checked_sub(1).map(|at| self.line[at]);
            let next = self.peek(1);
            let named = std::mem::take(&mut naming);
            match c {
                _ if c.is_whitespace() => {
                    self.blanks();
                    naming = named;
                }
                '/' if next == Some('/') => self.rest(Kind::Comment),
                '/' if next == Some('*') => {
                    (inside, start) = ('*', Some(from));
                    self.at += 2;
                }
                '/' if !value && before != Some('<') && self.pattern() => {
                    self.mark(from, Kind::String);
                    value = true;
                }
                // Not in `don't` between tags.
                '\'' if value && before.is_some_and(word) => self.at += 1,
                '"' | '\'' | '`' => {
                    (inside, start) = (c, Some(from));
                    self.at += 1;
                }
                '{' | '}' if nest > 0 => {
                    self.at += 1;
                    value = c == '}';
                    match (c, nest & 0xFF) {
                        ('{', 0xFF) => {}
                        ('{', _) => nest += 1,
                        (_, 1) => {
                            self.mark(from, Kind::Keyword);
                            nest >>= 8;
                            inside = '`';
                        }
                        _ => nest -= 1,
                    }
                }
                '<' if next.is_some_and(char::is_alphabetic) && !value
                    || next == Some('/')
                        && self.peek(2).is_some_and(|c| c.is_alphabetic() || c == '>') =>
                {
                    self.at += 1;
                    self.skip(|c| c == '/');
                    self.skip(|c| word(c) || ".:-".contains(c));
                    self.mark(from, Kind::Tag);
                    value = true;
                }
                '@' if next.is_some_and(word) => {
                    self.at += 1;
                    self.skip(|c| word(c) || c == '.');
                    self.mark(from, Kind::Entity);
                    value = true;
                }
                _ if c.is_ascii_digit() => {
                    self.number();
                    value = true;
                }
                _ if word(c) || c == '$' => {
                    (value, naming) = self.script_word(typed, value, named);
                }
                _ => {
                    self.at += 1;
                    value = matches!(c, ')' | ']' | '}');
                    naming = named && c == '*';
                }
            }
        }
        self.state = if (inside, nest) == (' ', 0) {
            State::Plain
        } else {
            State::Nested(inside, nest)
        };
    }

    /// A pattern from `/` to its end on this line, if there is one.
    fn pattern(&mut self) -> bool {
        let from = self.at;
        self.at += 1;
        let mut set = false;
        if self.peek(0).is_some_and(|c| !c.is_whitespace()) {
            while let Some(c) = self.peek(0) {
                self.at += 1;
                match c {
                    '\\' => self.at = (self.at + 1).min(self.line.len()),
                    '[' => set = true,
                    ']' => set = false,
                    '/' if !set => {
                        self.skip(|c| c.is_ascii_alphabetic());
                        return true;
                    }
                    _ => {}
                }
            }
        }
        self.at = from;
        false
    }

    /// A word of JavaScript. Tells whether it is a value, and whether a name
    /// comes next.
    fn script_word(&mut self, typed: bool, value: bool, named: bool) -> (bool, bool) {
        let from = self.at;
        self.skip(|c| word(c) || c == '$');
        let text = self.text(from);
        let text = text.as_str();
        let (after, next) = (self.peek(0), self.next());
        let mut left = self.line[..from].iter().rev();
        let last = left.find(|c| !c.is_whitespace()).copied();
        let member = last == Some('.') && !self.line[..from].ends_with(&['.', '.', '.']);
        // `{ in: 1 }`
        let key = after == Some(':') && !["default", "this"].contains(&text);
        if member || key || named && text != "extends" {
            if named || after == Some('(') {
                self.mark(from, Kind::Entity);
            } else if typed && among(TYPES, text) && last == Some(':') {
                self.mark(from, Kind::Constant);
            }
            return (true, false);
        }
        let more = after.is_some_and(char::is_whitespace)
            && next.is_some_and(|c| word(c) || "$[{#\"'`*".contains(c));
        let soft = more && among(if typed { TYPE_SOFT } else { SCRIPT_SOFT }, text);
        let between = among(BETWEEN, text)
            && (typed || matches!(text, "as" | "from" | "of"))
            && (value || last == Some('*'))
            && (more || next == Some('('))
            && (text != "from" || matches!(next, Some('"' | '\'')));
        // `void` is both.
        let kind = typed
            && among(TYPES, text)
            && (last.is_some_and(|c| ":|<&".contains(c))
                || next.is_some_and(|c| "|>&".contains(c))
                || self.starts("[]")
                || !value && last.is_some_and(word) && text != "void");
        if kind || ["true", "false", "null", "undefined", "NaN", "Infinity"].contains(&text) {
            self.mark(from, Kind::Constant);
        } else if soft || between || among(SCRIPT, text) {
            self.mark(from, Kind::Keyword);
            let names = [
                "class",
                "enum",
                "function",
                "interface",
                "module",
                "namespace",
                "type",
            ];
            return (["this", "super"].contains(&text), names.contains(&text));
        } else if after == Some('(') {
            self.mark(from, Kind::Entity);
        }
        (true, false)
    }

    fn batch(&mut self) {
        self.state = State::Plain;
        self.blanks();
        if self.peek(0) == Some(':') {
            let kind = if self.peek(1) == Some(':') {
                Kind::Comment
            } else {
                Kind::Entity
            };
            return self.rest(kind);
        }
        // What `echo` shows, up to the next command.
        let mut shown = false;
        while let Some(c) = self.peek(0) {
            let from = self.at;
            let before = from.checked_sub(1).map(|at| self.line[at]);
            match c {
                '^' => self.at = (self.at + 2).min(self.line.len()),
                '"' => {
                    self.at += 1;
                    self.batch_text(from);
                }
                '%' | '!' => {
                    self.at += self.percent().max(1);
                    if self.at > from + 1 && self.slice(from) != ['%', '%'] {
                        self.mark(from, Kind::Variable);
                    }
                }
                '&' | '|' | '<' | '>' | ')' => {
                    shown &= c == ')';
                    self.at += 1;
                }
                _ if word(c) => {
                    self.skip(|c| word(c) || c == '-');
                    let text = self.text(from).to_ascii_lowercase();
                    let text = text.as_str();
                    let after = self.peek(0);
                    let alone = before.is_none_or(|c| c.is_whitespace() || "&|(@=<>,;".contains(c))
                        && after.is_none_or(|c| c.is_whitespace() || "&|()<>=,;".contains(c));
                    // `cd..`, `echo.` and `goto:end`
                    let close = ["cd", "echo", "call", "goto"].contains(&text)
                        && after.is_some_and(|c| ".:\\/".contains(c));
                    if shown || !(alone || close) {
                    } else if text == "rem" {
                        self.at = self.line.len();
                        self.mark(from, Kind::Comment);
                    } else if text == "nul" || c.is_ascii_digit() && constant(self.slice(from)) {
                        self.mark(from, Kind::Constant);
                    } else if among(BATCH, text) || among(COMMANDS, text) {
                        self.mark(from, Kind::Keyword);
                        match text {
                            "echo" | "title" => shown = true,
                            "goto" | "call" => self.batch_label(text == "goto"),
                            "set" => self.batch_set(),
                            _ => {}
                        }
                    }
                }
                _ => self.at += 1,
            }
        }
    }

    /// Where `goto` or `call` leads to.
    fn batch_label(&mut self, bare: bool) {
        self.blanks();
        let from = self.at;
        if self.peek(0) == Some(':') || bare && self.peek(0).is_some_and(word) {
            self.at += 1;
            self.skip(|c| word(c) || "-.".contains(c));
            self.mark(from, Kind::Entity);
        }
    }

    /// The name in `set name=`, `set /a name=` and `set "name="`.
    fn batch_set(&mut self) {
        self.blanks();
        if self.peek(0) == Some('/') {
            self.at += 2.min(self.line.len() - self.at);
            self.blanks();
        }
        let from = self.at;
        let quote = self.peek(0) == Some('"');
        self.at += usize::from(quote);
        let name = self.at;
        self.skip(|c| word(c) || "-.".contains(c));
        let found = self.at > name && self.next().is_some_and(|c| "=+-*/".contains(c));
        if found {
            if quote {
                self.out.push((from..name, Kind::String));
            }
            self.mark(name, Kind::Variable);
        }
        if quote {
            self.batch_text(if found { self.at } else { from });
        } else if !found {
            self.at = from;
        }
    }

    /// The rest of a text in quotes, with the variables in it.
    fn batch_text(&mut self, mut from: usize) {
        while let Some(c) = self.peek(0) {
            let len = if c == '%' || c == '!' {
                self.percent()
            } else {
                0
            };
            if len > 0 && !(len == 2 && self.starts("%%")) {
                self.mark(from, Kind::String);
                from = self.at;
                self.at += len;
                self.mark(from, Kind::Variable);
                from = self.at;
                continue;
            }
            self.at += len.max(1);
            if c == '"' {
                break;
            }
        }
        self.mark(from, Kind::String);
    }

    /// How long the variable is that starts with `%` or `!` here; 0 for none.
    /// `%%` alone stands for the sign.
    fn percent(&self) -> usize {
        let rest = &self.line[self.at..];
        let letters = |from: usize| {
            let after = rest.get(from..).unwrap_or_default();
            after.iter().take_while(|c| c.is_ascii_alphabetic()).count()
        };
        match (rest[0], rest.get(1)) {
            ('%', Some('%')) => match rest.get(2) {
                Some('~') if letters(3) > 0 => 3 + letters(3),
                Some(c) if c.is_alphabetic() => 3,
                _ => 2,
            },
            ('%', Some('~')) => {
                let len = 2 + letters(2);
                match rest.get(len) {
                    Some(c) if c.is_ascii_digit() => len + 1,
                    _ => 0,
                }
            }
            ('%', Some(c)) if *c == '*' || c.is_ascii_digit() => 2,
            (sign, Some(c)) if word(*c) => {
                let end = rest[1..].iter().position(|&c| c == sign);
                let end = end.map_or(0, |end| end + 1);
                let name = &rest[1..end.max(1)];
                let name = name.split(|&c| c == ':').next().unwrap_or_default();
                // Not `50% of 100%`.
                let fits = name.iter().all(|&c| word(c) || "-.()#$".contains(c));
                if end > 0 && fits { end + 1 } else { 0 }
            }
            _ => 0,
        }
    }

    /// `[[`, `[=[` and so on: how many `=`.
    fn bracket(&self, by: usize) -> Option<u32> {
        let rest = self.line.get(self.at + by..)?.strip_prefix(&['['])?;
        let count = rest.iter().take_while(|&&c| c == '=').count();
        (rest.get(count) == Some(&'[')).then_some(count as u32)
    }

    /// The rest of a long text or comment of Lua.
    fn lua_long(&mut self, from: usize, sign: char, count: u32) {
        let end = format!("]{}]", "=".repeat(count as usize));
        self.state = if self.past(&end) {
            State::Plain
        } else {
            State::Fence(sign, count)
        };
        let kind = if sign == '-' {
            Kind::Comment
        } else {
            Kind::String
        };
        self.mark(from, kind);
    }

    fn lua(&mut self) {
        match self.state {
            State::Fence(sign, count) => self.lua_long(0, sign, count),
            State::Quoted(quote) => self.quotes(0, quote),
            _ if self.starts("#!") => return self.rest(Kind::Comment),
            _ => {}
        }
        while let Some(c) = self.peek(0) {
            let from = self.at;
            match c {
                '-' if self.peek(1) == Some('-') => match self.bracket(2) {
                    Some(count) => {
                        self.at += 4 + count as usize;
                        self.lua_long(from, '-', count);
                    }
                    None => self.rest(Kind::Comment),
                },
                '[' if let Some(count) = self.bracket(0) => {
                    self.at += 2 + count as usize;
                    self.lua_long(from, '[', count);
                }
                '"' | '\'' => {
                    self.at += 1;
                    self.quotes(from, c);
                }
                ':' if self.peek(1) == Some(':') => {
                    self.at += 2;
                    if self.past("::") {
                        self.mark(from, Kind::Entity);
                    }
                }
                _ if c.is_ascii_digit() => self.number(),
                _ if word(c) => {
                    self.skip(word);
                    let text = self.text(from);
                    let before = from.checked_sub(1).map(|at| self.line[at]);
                    // `a..b` joins two values.
                    let member = before == Some(':')
                        || before == Some('.') && !self.line[..from].ends_with(&['.', '.']);
                    if !member && among(LUA, &text) {
                        self.mark(from, Kind::Keyword);
                    } else if !member && ["true", "false", "nil"].contains(&text.as_str()) {
                        self.mark(from, Kind::Constant);
                    } else if !member && text == "self" {
                        self.mark(from, Kind::Variable);
                    } else if self.peek(0) == Some('(') {
                        self.mark(from, Kind::Entity);
                    }
                }
                _ => self.at += 1,
            }
        }
    }

    fn sql(&mut self) {
        match self.state {
            State::Comment => self.comment(0, "*/"),
            State::Quoted(_) => self.single(0),
            _ => {}
        }
        while let Some(c) = self.peek(0) {
            let from = self.at;
            let before = from.checked_sub(1).map(|at| self.line[at]);
            let next = self.peek(1);
            match c {
                '-' if next == Some('-') => self.rest(Kind::Comment),
                '/' if next == Some('*') => {
                    self.at += 2;
                    self.comment(from, "*/");
                }
                // Two of them within a text are two texts here, which looks the same.
                '\'' => {
                    self.at += 1;
                    self.single(from);
                }
                // A name; `a[1]` is an index.
                '"' | '`' | '['
                    if c != '['
                        || next.is_some_and(|c| c.is_alphabetic() || c == '_')
                            && !before.is_some_and(|c| word(c) || c == ']') =>
                {
                    self.at += 1;
                    if self.quoted(if c == '[' { ']' } else { c }, None) {
                        self.mark(from, Kind::Variable);
                    } else {
                        self.at = from + 1;
                    }
                }
                // A cast.
                ':' if next == Some(':') => self.at += 2,
                '@' | ':' | '$'
                    if next.is_some_and(|c| word(c) || c == '@')
                        && !before.is_some_and(|c| word(c) || c == '$') =>
                {
                    self.at += 1;
                    self.skip(|c| word(c) || c == '@');
                    self.mark(from, Kind::Variable);
                }
                _ if c.is_ascii_digit() => self.number(),
                _ if word(c) => {
                    self.skip(word);
                    let text = self.text(from).to_ascii_lowercase();
                    let text = text.as_str();
                    if before == Some('.') {
                    } else if among(SQL, text) {
                        self.mark(from, Kind::Keyword);
                    } else if among(SQL_TYPES, text) || ["null", "true", "false"].contains(&text) {
                        self.mark(from, Kind::Constant);
                    } else if self.peek(0) == Some('(') {
                        self.mark(from, Kind::Entity);
                    }
                }
                _ => self.at += 1,
            }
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
    fn lists_of_words_are_in_order() {
        for words in [
            PYTHON,
            SCRIPT,
            SCRIPT_SOFT,
            TYPE_SOFT,
            BETWEEN,
            TYPES,
            BATCH,
            COMMANDS,
            LUA,
            SQL,
            SQL_TYPES,
        ] {
            assert!(words.is_sorted(), "{words:?}");
        }
    }

    #[test]
    fn python_has_long_texts_and_values_in_them() {
        let text = "@a.b\ndef go(self, x=1.5e-3): # y\n  '''one\n  if'''\n  return f\"a {x:{n}} {{b}}\" if x.is else None\n\
                    match = 1\nmatch x:\nf'''{a}\n{b}'''\ns = 'a\\\nb'\nprint(rb'\\'')\nt = 'open";
        assert_eq!(
            colors("Python", text),
            [
                "En:@a.b",
                "Ke:def",
                "En:go",
                "Va:self",
                "Co:1.5e-3",
                "Co:# y",
                "St:'''one",
                "St:  if'''",
                "Ke:return",
                "St:f\"a ",
                "Va:{x:{n}}",
                "St: {{b}}\"",
                "Ke:if",
                "Ke:else",
                "Co:None",
                "Co:1",
                "Ke:match",
                "St:f'''",
                "Va:{a}",
                "Va:{b}",
                "St:'''",
                "St:'a\\",
                "St:b'",
                "En:print",
                "St:rb'\\''",
                "St:'open",
            ]
        );
    }

    #[test]
    fn javascript_has_templates_and_patterns() {
        let text = "#!/usr/bin/env node\nimport { a as b } from 'x'; // y\nconst r = /[/'\"]\\//g, d = a / 2 / b;\n\
                    let s = `one ${ f({ k: `in ${1}` }) } two\n${\nx} end`; /* a\nb */ class A extends B {}\n\
                    function* go() { return this.if.map(x => null) }\nconst from = { in: 1 }; for (const x of y) {}\n\
                    <b>don't</b>";
        assert_eq!(
            colors("JavaScript", text),
            [
                "Co:#!/usr/bin/env node",
                "Ke:import",
                "Ke:as",
                "Ke:from",
                "St:'x'",
                "Co:// y",
                "Ke:const",
                "St:/[/'\"]\\//g",
                "Co:2",
                "Ke:let",
                "St:`one ",
                "Ke:${",
                "En:f",
                "St:`in ",
                "Ke:${",
                "Co:1",
                "Ke:}",
                "St:`",
                "Ke:}",
                "St: two",
                "Ke:${",
                "Ke:}",
                "St: end`",
                "Co:/* a",
                "Co:b */",
                "Ke:class",
                "En:A",
                "Ke:extends",
                "Ke:function",
                "En:go",
                "Ke:return",
                "Ke:this",
                "En:map",
                "Co:null",
                "Ke:const",
                "Co:1",
                "Ke:for",
                "Ke:const",
                "Ke:of",
                "Ta:<b",
                "Ta:</b",
            ]
        );
    }

    #[test]
    fn typescript_has_types() {
        let text = "export interface A<T> { readonly x: string; type: number[] }\ntype B = Map<string, any> | null;\n\
                    @dec() abstract class C { private get y(): void { return z as unknown } }\nlet type = 1; type = 2";
        assert_eq!(
            colors("TypeScript", text),
            [
                "Ke:export",
                "Ke:interface",
                "En:A",
                "Ke:readonly",
                "Co:string",
                "Co:number",
                "Ke:type",
                "En:B",
                "Co:string",
                "Co:any",
                "Co:null",
                "En:@dec",
                "Ke:abstract",
                "Ke:class",
                "En:C",
                "Ke:private",
                "Ke:get",
                "En:y",
                "Co:void",
                "Ke:return",
                "Ke:as",
                "Co:unknown",
                "Ke:let",
                "Co:1",
                "Co:2",
            ]
        );
    }

    #[test]
    fn batch_has_labels_and_variables() {
        let text = "@echo off\nREM hi %x%\n:: no\n:top\nset \"A=b %C%\"\nset /a n=n+1\n\
                    if not exist \"%~dp0a\" goto :eof\nfor %%i in (*.txt) do echo do it %%~nxi 50% !A! & del %1 >nul\n\
                    call :top %A:~0,3%\ncopy.txt\ngoto end\necho.if";
        assert_eq!(
            colors("Batch", text),
            [
                "Ke:echo",
                "Co:REM hi %x%",
                "Co::: no",
                "En::top",
                "Ke:set",
                "St:\"",
                "Va:A",
                "St:=b ",
                "Va:%C%",
                "St:\"",
                "Ke:set",
                "Va:n",
                "Ke:if",
                "Ke:not",
                "Ke:exist",
                "St:\"",
                "Va:%~dp0",
                "St:a\"",
                "Ke:goto",
                "En::eof",
                "Ke:for",
                "Va:%%i",
                "Ke:in",
                "Ke:do",
                "Ke:echo",
                "Va:%%~nxi",
                "Va:!A!",
                "Ke:del",
                "Va:%1",
                "Co:nul",
                "Ke:call",
                "En::top",
                "Va:%A:~0,3%",
                "Ke:goto",
                "En:end",
                "Ke:echo",
            ]
        );
    }

    #[test]
    fn lua_has_long_brackets() {
        let text = "#!/usr/bin/lua\n--[==[ a\n]] b ]==] local x = [[one\ntwo]] .. y -- z\n\
                    function a.b:go(n) return self.x, a[1], 0x1F..'q' end\n::top:: goto top\nif not x.end then print(nil) end";
        assert_eq!(
            colors("Lua", text),
            [
                "Co:#!/usr/bin/lua",
                "Co:--[==[ a",
                "Co:]] b ]==]",
                "Ke:local",
                "St:[[one",
                "St:two]]",
                "Co:-- z",
                "Ke:function",
                "En:go",
                "Ke:return",
                "Va:self",
                "Co:1",
                "Co:0x1F",
                "St:'q'",
                "Ke:end",
                "En:::top::",
                "Ke:goto",
                "Ke:if",
                "Ke:not",
                "Ke:then",
                "En:print",
                "Co:nil",
                "Ke:end",
            ]
        );
    }

    #[test]
    fn sql_has_no_case() {
        let text = "SELECT count(*), t.order, \"a b\", [c d] from t -- x\nwhere a = 'it''s\nin' and b in (1.5, @p, :q, $1)\n\
                    /* 1\n2 */ Create Table x (id INT, n varchar(20) not null, a[1]::text)";
        assert_eq!(
            colors("SQL", text),
            [
                "Ke:SELECT",
                "En:count",
                "Va:\"a b\"",
                "Va:[c d]",
                "Ke:from",
                "Co:-- x",
                "Ke:where",
                "St:'it'",
                "St:'s",
                "St:in'",
                "Ke:and",
                "Ke:in",
                "Co:1.5",
                "Va:@p",
                "Va::q",
                "Va:$1",
                "Co:/* 1",
                "Co:2 */",
                "Ke:Create",
                "Ke:Table",
                "Co:INT",
                "Co:varchar",
                "Co:20",
                "Ke:not",
                "Co:null",
                "Co:1",
                "Co:text",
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
