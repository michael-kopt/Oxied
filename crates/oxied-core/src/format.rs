//! Lays out JSON and XML anew. Only blanks between the parts change: what is
//! in quotes, comments, tags and texts stays as it is, and what is not
//! understood is refused with its place.

use std::ops::Range;

/// How new lines look.
#[derive(Debug, Clone, Copy)]
pub struct Look<'a> {
    /// One step to the right.
    pub step: &'a str,
    pub line_break: &'a str,
    /// What every new line starts with.
    pub base: &'a str,
}

/// Lists of plain values stay on a line up to this many characters.
const WIDE: usize = 80;

/// What counts as blank, in both formats.
pub fn blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

/// The place in words, and why it is not understood.
fn wrong(text: &str, at: usize, why: &str) -> String {
    let before = &text[..at];
    let line = before.matches('\n').count() + 1;
    let start = before.rfind('\n').map_or(0, |at| at + 1);
    let column = before[start..].chars().count() + 1;
    format!("line {line}, column {column}: {why}")
}

struct Out<'a> {
    text: String,
    look: Look<'a>,
    /// Where the last line starts.
    line: usize,
}

impl<'a> Out<'a> {
    fn new(look: Look<'a>, len: usize) -> Self {
        Self {
            text: String::with_capacity(len + len / 4),
            look,
            line: 0,
        }
    }

    /// Goes to a new line, with an empty one before it if there was one.
    fn feed(&mut self, depth: usize, empty: bool) {
        if self.text.is_empty() {
            return;
        }
        if empty {
            self.text.push_str(self.look.line_break);
        }
        self.text.push_str(self.look.line_break);
        self.line = self.text.len();
        self.text.push_str(self.look.base);
        for _ in 0..depth {
            self.text.push_str(self.look.step);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token {
    Open,
    Close,
    Comma,
    Colon,
    Text,
    /// A number, `true`, `false` or `null`.
    Word,
    /// To the end of the line.
    Remark,
    Block,
}

struct Part {
    token: Token,
    range: Range<usize>,
    /// Line breaks before it.
    breaks: usize,
}

fn number(word: &str) -> bool {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let word = word.strip_prefix('-').unwrap_or(word);
    let (main, power) = match word.split_once(['e', 'E']) {
        Some((main, power)) => (main, Some(power)),
        None => (word, None),
    };
    let (whole, part) = match main.split_once('.') {
        Some((whole, part)) => (whole, Some(part)),
        None => (main, None),
    };
    digits(whole)
        && (whole == "0" || !whole.starts_with('0'))
        && part.is_none_or(digits)
        && power.is_none_or(|power| digits(power.strip_prefix(['+', '-']).unwrap_or(power)))
}

fn json_parts(text: &str) -> Result<Vec<Part>, String> {
    let bytes = text.as_bytes();
    let (mut parts, mut at, mut breaks) = (Vec::new(), 0, 0);
    while at < bytes.len() {
        let start = at;
        let token = match bytes[at] {
            b'\n' => {
                breaks += 1;
                at += 1;
                continue;
            }
            b' ' | b'\t' | b'\r' => {
                at += 1;
                continue;
            }
            b'{' | b'[' => Token::Open,
            b'}' | b']' => Token::Close,
            b',' => Token::Comma,
            b':' => Token::Colon,
            b'"' => {
                at += 1;
                loop {
                    match bytes.get(at) {
                        Some(b'"') => break,
                        Some(b'\\') => at += 2,
                        None | Some(b'\n' | b'\r') => {
                            return Err(wrong(text, start, "this text has no end"));
                        }
                        Some(_) => at += 1,
                    }
                }
                Token::Text
            }
            b'/' if bytes.get(at + 1) == Some(&b'/') => {
                let end = text[at..].find(['\r', '\n']).unwrap_or(text.len() - at);
                at += text[at..at + end].trim_end_matches(blank).len() - 1;
                Token::Remark
            }
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                let end = text[at + 2..].find("*/");
                let end = end.ok_or_else(|| wrong(text, start, "this comment has no end"))?;
                at += end + 3;
                Token::Block
            }
            _ => {
                let rest = &text[at..];
                let end = rest.find(|c: char| blank(c) || "{}[],:\"/".contains(c));
                let word = &rest[..end.unwrap_or(rest.len())];
                if !(["true", "false", "null"].contains(&word) || number(word)) {
                    return Err(wrong(text, start, "this is no value"));
                }
                at += word.len() - 1;
                Token::Word
            }
        };
        at += 1;
        parts.push(Part {
            token,
            range: start..at,
            breaks: std::mem::take(&mut breaks),
        });
    }
    Ok(parts)
}

/// Whether the parts are JSON, which may have comments and a comma after the
/// last value.
fn check(text: &str, parts: &[Part]) -> Result<(), String> {
    #[derive(PartialEq)]
    enum Next {
        Value,
        /// A key, or the end of the object.
        Key,
        Colon,
        Comma,
    }
    let mut open: Vec<u8> = Vec::new();
    let (mut next, mut any) = (Next::Value, false);
    let mut last = 0;
    for part in parts {
        let fail = |why: &str| Err(wrong(text, part.range.start, why));
        let sign = text.as_bytes()[part.range.start];
        let inside = open.last().copied();
        last = part.range.end;
        match part.token {
            Token::Remark | Token::Block => continue,
            Token::Close => {
                let fits = match inside {
                    Some(b'{') => sign == b'}' && matches!(next, Next::Key | Next::Comma),
                    Some(_) => sign == b']' && matches!(next, Next::Value | Next::Comma),
                    None => false,
                };
                if !fits {
                    return fail("this bracket does not fit");
                }
                open.pop();
                next = Next::Comma;
            }
            Token::Comma if next == Next::Comma && inside.is_some() => {
                next = if inside == Some(b'{') {
                    Next::Key
                } else {
                    Next::Value
                };
            }
            Token::Colon if next == Next::Colon => next = Next::Value,
            Token::Text if next == Next::Key => next = Next::Colon,
            Token::Open | Token::Text | Token::Word if next == Next::Value => {
                any = true;
                next = Next::Comma;
                if part.token == Token::Open {
                    open.push(sign);
                    if sign == b'{' {
                        next = Next::Key;
                    } else {
                        next = Next::Value;
                    }
                }
            }
            _ => {
                return fail(match next {
                    Next::Value => "a value is missing here",
                    Next::Key => "a name in quotes is missing here",
                    Next::Colon => "a colon is missing here",
                    Next::Comma if inside.is_none() => "something comes after the end",
                    Next::Comma => "a comma is missing here",
                });
            }
        }
    }
    if !any {
        return Err("there is no JSON".into());
    }
    if !open.is_empty() {
        return Err(wrong(text, last, "a closing bracket is missing"));
    }
    Ok(())
}

/// Whether a list has only plain values and fits on the rest of a line.
fn short(parts: &[Part], column: usize) -> bool {
    let mut wide = column + 1;
    for part in parts {
        match part.token {
            Token::Close => return wide < WIDE,
            Token::Text | Token::Word | Token::Comma => wide += part.range.len() + 1,
            _ => return false,
        }
        if wide >= WIDE {
            return false;
        }
    }
    false
}

pub fn json(text: &str, look: Look) -> Result<String, String> {
    let parts = json_parts(text)?;
    check(text, &parts)?;
    let mut out = Out::new(look, text.len());
    let (mut depth, mut flat) = (0, false);
    let mut before: Option<Token> = None;
    for (i, part) in parts.iter().enumerate() {
        let empty = part.breaks > 1 && before != Some(Token::Open);
        let comment = matches!(part.token, Token::Remark | Token::Block);
        if part.token == Token::Close {
            depth -= 1;
        }
        match (before, part.token) {
            (None, _) => {}
            // Nothing can follow on that line.
            (Some(Token::Remark), _) => out.feed(depth, empty && part.token != Token::Close),
            (Some(Token::Open), Token::Close) | (_, Token::Comma | Token::Colon) => {}
            (_, Token::Close) if flat => {}
            (_, Token::Close) => out.feed(depth, false),
            (_, _) if comment && part.breaks == 0 => out.text.push(' '),
            (_, _) if comment => out.feed(depth, empty),
            (Some(Token::Open), _) if flat => {}
            (Some(Token::Colon), _) => out.text.push(' '),
            (Some(Token::Comma), _) if flat => out.text.push(' '),
            (Some(Token::Block), _) if part.breaks == 0 => out.text.push(' '),
            _ => out.feed(depth, empty),
        }
        out.text.push_str(&text[part.range.clone()]);
        match part.token {
            Token::Open => {
                depth += 1;
                let column = out.text.len() - out.line;
                flat = text.as_bytes()[part.range.start] == b'[' && short(&parts[i + 1..], column);
            }
            Token::Close => flat = false,
            _ => {}
        }
        before = Some(part.token);
    }
    Ok(out.text)
}

/// Everything on one line. Tells whether there were comments, which go.
pub fn minify(text: &str) -> Result<(String, bool), String> {
    let parts = json_parts(text)?;
    check(text, &parts)?;
    let (mut out, mut lost) = (String::with_capacity(text.len()), false);
    for part in &parts {
        if matches!(part.token, Token::Remark | Token::Block) {
            lost = true;
        } else {
            out.push_str(&text[part.range.clone()]);
        }
    }
    Ok((out, lost))
}

enum Node {
    /// Between the tags.
    Text,
    /// A tag, with the place of its end and whether all inside stays.
    Open(usize, bool),
    Close,
    /// An empty tag, a comment or an instruction.
    Alone,
}

/// What a tag is called, without what is before a colon.
fn name(tag: &str) -> &str {
    let tag = tag.trim_start_matches(['<', '/']);
    let end = tag.find(|c: char| blank(c) || c == '>' || c == '/');
    &tag[..end.unwrap_or(tag.len())]
}

/// Where a tag or a DOCTYPE ends: at a `>` that is in no quotes and brackets.
fn tag_end(text: &str, start: usize) -> Option<usize> {
    let (mut quote, mut deep) = (None, 0);
    for (i, b) in text.as_bytes()[start..].iter().enumerate() {
        match (quote, b) {
            (Some(sign), _) if sign == *b => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(*b),
            (None, b'[') => deep += 1,
            (None, b']') => deep -= 1,
            (None, b'>') if deep <= 0 => return Some(start + i + 1),
            _ => {}
        }
    }
    None
}

fn xml_nodes(text: &str) -> Result<Vec<(Node, Range<usize>)>, String> {
    let mut nodes: Vec<(Node, Range<usize>)> = Vec::new();
    // The tags that are open, and whether they have text of their own.
    let mut open: Vec<(usize, bool, bool)> = Vec::new();
    let (mut at, mut tags) = (0, 0);
    while at < text.len() {
        let rest = &text[at..];
        let find = |end: &str| rest.find(end).map(|i| at + i + end.len());
        let ended = |end: Option<usize>, what: &str| {
            end.ok_or_else(|| wrong(text, at, &format!("this {what} has no end")))
        };
        let (node, end) = if !rest.starts_with('<') {
            let end = rest.find('<').map_or(text.len(), |i| at + i);
            let full = !text[at..end].chars().all(blank);
            match open.last_mut() {
                Some(tag) => tag.1 |= full,
                None if full => return Err(wrong(text, at, "this text is outside of the tags")),
                None => {}
            }
            (Node::Text, end)
        } else if let Some(inner) = rest.strip_prefix("<!--") {
            let end = inner.find("-->").map(|i| at + i + 7);
            (Node::Alone, ended(end, "comment")?)
        } else if rest.starts_with("<![CDATA[") {
            match open.last_mut() {
                Some(tag) => tag.1 = true,
                None => return Err(wrong(text, at, "this text is outside of the tags")),
            }
            (Node::Text, ended(find("]]>"), "text")?)
        } else if rest.starts_with("<?") {
            (Node::Alone, ended(find("?>"), "instruction")?)
        } else if rest.starts_with("<!") {
            let end = ended(tag_end(text, at), "declaration")?;
            let kind = text[at + 2..end].to_ascii_lowercase();
            let mut words = kind.split(|c: char| blank(c) || c == '>');
            if words.next() == Some("doctype") && words.next() == Some("html") {
                return Err(HTML.into());
            }
            (Node::Alone, end)
        } else if rest.starts_with("</") {
            let end = ended(find(">"), "tag")?;
            let own = name(&text[at..end]);
            let Some((place, full, children)) = open.pop() else {
                return Err(wrong(text, at, &format!("<{own}> was never opened")));
            };
            let start = nodes[place].1.clone();
            let tag = &text[start.clone()];
            if name(tag) != own {
                let why = format!("</{}> is missing before this", name(tag));
                return Err(wrong(text, at, &why));
            }
            // Blanks count in the text of a picture, and where the tag says so.
            let spaced = tag.contains("xml:space") && tag.contains("preserve");
            let drawn = own.rsplit(':').next() == Some("text");
            let stays = full || !children || spaced || drawn;
            nodes[place].0 = Node::Open(nodes.len(), stays);
            (Node::Close, end)
        } else {
            let first = rest[1..].chars().next();
            if !first.is_some_and(|c| c.is_alphabetic() || c == '_' || c == ':') {
                return Err(wrong(text, at, "this < starts no tag"));
            }
            let end = ended(tag_end(text, at), "tag")?;
            let tag = &text[at..end];
            tags += 1;
            if tags == 1 && name(tag).eq_ignore_ascii_case("html") {
                return Err(HTML.into());
            }
            if let Some(tag) = open.last_mut() {
                tag.2 = true;
            }
            if tag.ends_with("/>") {
                (Node::Alone, end)
            } else {
                open.push((nodes.len(), false, false));
                (Node::Open(0, true), end)
            }
        };
        if matches!(node, Node::Alone)
            && let Some(tag) = open.last_mut()
        {
            tag.2 = true;
        }
        nodes.push((node, at..end));
        at = end;
    }
    if let Some(&(place, ..)) = open.last() {
        let start = nodes[place].1.clone();
        let own = name(&text[start.clone()]);
        return Err(wrong(text, start.start, &format!("<{own}> has no end")));
    }
    match tags {
        0 => Err("there is no XML".into()),
        _ => Ok(nodes),
    }
}

const HTML: &str = "this is HTML, where blanks between tags can be seen";

/// Every tag on a line of its own, except where text is beside it.
pub fn xml(text: &str, look: Look) -> Result<String, String> {
    let nodes = xml_nodes(text)?;
    let mut out = Out::new(look, text.len());
    let (mut depth, mut i, mut breaks, mut opened) = (0, 0, 0, false);
    while let Some((node, range)) = nodes.get(i) {
        i += 1;
        let empty = breaks > 1 && !opened;
        match node {
            Node::Text => {
                breaks = text[range.clone()].matches('\n').count();
                continue;
            }
            Node::Open(end, true) => {
                out.feed(depth, empty);
                out.text.push_str(&text[range.start..nodes[*end].1.end]);
                i = end + 1;
            }
            Node::Open(..) => {
                out.feed(depth, empty);
                out.text.push_str(&text[range.clone()]);
                depth += 1;
            }
            Node::Close => {
                depth -= 1;
                out.feed(depth, false);
                out.text.push_str(&text[range.clone()]);
            }
            Node::Alone => {
                out.feed(depth, empty);
                out.text.push_str(&text[range.clone()]);
            }
        }
        opened = matches!(node, Node::Open(_, false));
        breaks = 0;
    }
    Ok(out.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOOK: Look = Look {
        step: "  ",
        line_break: "\n",
        base: "",
    };

    fn plain(text: &str) -> String {
        text.chars().filter(|&c| !blank(c)).collect()
    }

    /// Does it, and again: that changes nothing more.
    fn same(by: fn(&str, Look) -> Result<String, String>, text: &str, want: &str) {
        let new = by(text, LOOK).unwrap();
        assert_eq!(new, want);
        assert_eq!(plain(&new), plain(text));
        assert_eq!(by(&new, LOOK).unwrap(), want);
    }

    #[test]
    fn json_has_a_line_for_every_value() {
        same(
            json,
            "{\"a\":1,\"b\":{},\"c\":[ ],\"d\":[1,-2.5e+3, \"x  y\"],\"e\":[{\"f\":null}],\"g\\\"\":true}",
            "{\n  \"a\": 1,\n  \"b\": {},\n  \"c\": [],\n  \"d\": [1, -2.5e+3, \"x  y\"],\n  \
             \"e\": [\n    {\n      \"f\": null\n    }\n  ],\n  \"g\\\"\": true\n}",
        );
        same(json, " 12 ", "12");
        let long = format!("[{}1]", "123456789,".repeat(9));
        assert_eq!(json(&long, LOOK).unwrap().lines().count(), 12);
        same(json, "[[1,2],[3]]", "[\n  [1, 2],\n  [3]\n]");
    }

    #[test]
    fn json_keeps_comments_and_empty_lines() {
        same(
            json,
            "// top\n{ // one\n\"a\":1, // two\n\n\n/* three\n x */\n\"b\": [ // four\n1,],\n// five\n}\n// end",
            "// top\n{ // one\n  \"a\": 1, // two\n\n  /* three\n x */\n  \"b\": [ // four\n    1,\n  ],\n  \
             // five\n}\n// end",
        );
        same(json, "{\"a\": // x\n1}", "{\n  \"a\": // x\n  1\n}");
        same(json, "[1 // x\n, 2]", "[\n  1 // x\n  ,\n  2\n]");
    }

    #[test]
    fn json_tells_what_is_wrong() {
        let why = |text: &str| json(text, LOOK).unwrap_err();
        assert_eq!(
            why("{\"a\": 1\n \"b\": 2}"),
            "line 2, column 2: a comma is missing here"
        );
        assert_eq!(why("[1, x]"), "line 1, column 5: this is no value");
        assert_eq!(why("[01]"), "line 1, column 2: this is no value");
        assert_eq!(why("[1}"), "line 1, column 3: this bracket does not fit");
        assert_eq!(why("[1"), "line 1, column 3: a closing bracket is missing");
        assert_eq!(
            why("{\"a\"}"),
            "line 1, column 5: this bracket does not fit"
        );
        assert_eq!(
            why("{\"é\" 1}"),
            "line 1, column 6: a colon is missing here"
        );
        assert_eq!(
            why("{1: 2}"),
            "line 1, column 2: a name in quotes is missing here"
        );
        assert_eq!(why("[,]"), "line 1, column 2: a value is missing here");
        assert_eq!(
            why("1 2"),
            "line 1, column 3: something comes after the end"
        );
        assert_eq!(why("[\"a\n\"]"), "line 1, column 2: this text has no end");
        assert_eq!(why("[1 /* ]"), "line 1, column 4: this comment has no end");
        assert_eq!(why(" // x"), "there is no JSON");
        assert_eq!(why("\"\\"), "line 1, column 1: this text has no end");
    }

    #[test]
    fn json_gets_small() {
        let small = |text: &str| minify(text).unwrap();
        assert_eq!(
            small("{ \"a b\" : [ 1, 2 ] }\n"),
            ("{\"a b\":[1,2]}".into(), false)
        );
        assert_eq!(small("[1, // x\n2 /* y */]"), ("[1,2]".into(), true));
        assert!(minify("[1").is_err());
    }

    #[test]
    fn xml_has_a_line_for_every_tag() {
        same(
            xml,
            "<?xml version=\"1.0\"?><!DOCTYPE a [<!ENTITY b \">\">]><a b='>'><c/><d>text  x</d><!-- e\n f -->\n\n\n\
             <g><h></h><i> </i></g></a>",
            "<?xml version=\"1.0\"?>\n<!DOCTYPE a [<!ENTITY b \">\">]>\n<a b='>'>\n  <c/>\n  <d>text  x</d>\n  \
             <!-- e\n f -->\n\n  <g>\n    <h></h>\n    <i> </i>\n  </g>\n</a>",
        );
        same(xml, "<a/> <b/>", "<a/>\n<b/>");
    }

    #[test]
    fn xml_leaves_text_alone() {
        for text in [
            "<p>one <b>two</b><i>three</i> four</p>",
            "<p><b>one</b><![CDATA[ <two> ]]></p>",
            "<a xml:space=\"preserve\"><b/><c/></a>",
            "<svg:text><tspan>a</tspan><tspan>b</tspan></svg:text>",
            "<a>\n  x\n</a>",
        ] {
            same(xml, text, text);
        }
        same(
            xml,
            "<a><p>one <b><c/><d/></b></p><e/></a>",
            "<a>\n  <p>one <b><c/><d/></b></p>\n  <e/>\n</a>",
        );
    }

    #[test]
    fn xml_tells_what_is_wrong() {
        let why = |text: &str| xml(text, LOOK).unwrap_err();
        assert_eq!(
            why("<a>\n<b></a>"),
            "line 2, column 4: </b> is missing before this"
        );
        assert_eq!(why("<a>"), "line 1, column 1: <a> has no end");
        assert_eq!(why("</a>"), "line 1, column 1: <a> was never opened");
        assert_eq!(
            why("<a>1 < 2</a>"),
            "line 1, column 6: this < starts no tag"
        );
        assert_eq!(why("<a b=\"></a>"), "line 1, column 1: this tag has no end");
        assert_eq!(
            why("<a/>x"),
            "line 1, column 5: this text is outside of the tags"
        );
        assert_eq!(why("<!-->"), "line 1, column 1: this comment has no end");
        assert_eq!(why("<!DOCTYPE HTML><p/>"), HTML);
        assert_eq!(why("<HTML></HTML>"), HTML);
        assert_eq!(why(" "), "there is no XML");
    }

    #[test]
    fn new_lines_start_as_told() {
        let look = Look {
            step: "\t",
            line_break: "\r\n",
            base: "  ",
        };
        assert_eq!(json("{\"a\":1}", look).unwrap(), "{\r\n  \t\"a\": 1\r\n  }");
        assert_eq!(
            xml("<a><b/></a>", look).unwrap(),
            "<a>\r\n  \t<b/>\r\n  </a>"
        );
    }

    #[test]
    fn nonsense_changes_no_character_and_is_stable() {
        let json_signs = [
            "{",
            "}",
            "[",
            "]",
            ",",
            ":",
            "\"a \\\" b\"",
            "1",
            "null",
            " ",
            "\n",
            "//x\n",
            "/*\n*/",
            "é",
        ];
        let xml_signs = [
            "<a>",
            "</a>",
            "<b c='>'>",
            "</b>",
            "<d/>",
            " ",
            "\n",
            "x",
            "<!--e-->",
            "<",
            ">",
            "é",
            "<![CDATA[ ]]>",
        ];
        let mut random = 9u64;
        let mut done = 0;
        for round in 0..60_000 {
            let signs: &[&str] = if round % 2 == 0 {
                &json_signs
            } else {
                &xml_signs
            };
            let mut text = String::new();
            for _ in 0..round % 11 {
                random ^= random << 13;
                random ^= random >> 7;
                random ^= random << 17;
                text += signs[(random % signs.len() as u64) as usize];
            }
            let by = if round % 2 == 0 { json } else { xml };
            if let Ok(new) = by(&text, LOOK) {
                assert_eq!(plain(&new), plain(&text), "{text:?}");
                assert_eq!(by(&new, LOOK).as_deref(), Ok(new.as_str()), "{text:?}");
                done += 1;
            }
        }
        assert!(done > 500, "{done}");
    }
}
