//! The open tabs, and what each of them shows, as text that a person can
//! read. The content is not in here, see [`crate::recovery`].

use std::path::PathBuf;

use std::sync::Arc;

use crate::editor::{Look, Mark, Show, View};
use crate::encoding::Encoding;
use crate::hex::Format;
use crate::languages::LANGUAGES;
use crate::recovery::{bytes_path, path_bytes};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Names the journal, if there is one.
    pub key: u64,
    /// That of `new 1`; 0 for a file.
    pub untitled: u32,
    /// Without a file, the name that the user gave the tab.
    pub path: PathBuf,
    pub pinned: bool,
    pub look: Option<Look>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Session {
    pub active: usize,
    pub tabs: Vec<Entry>,
}

const NAMES: [&str; 2] = ["hex", "text"];

impl Session {
    pub fn write(&self) -> String {
        let mut out = String::from("# The tabs of Oxied. It writes this file by itself.\n");
        out.push_str(&format!("version=1\nactive={}\n", self.active));
        for tab in &self.tabs {
            out.push_str(&format!("\n[tab]\nkey={:016x}\n", tab.key));
            if tab.untitled > 0 {
                out.push_str(&format!("untitled={}\n", tab.untitled));
            }
            match tab.path.to_str() {
                Some(path) if !path.contains(char::is_control) => {
                    out.push_str(&format!("path={path}\n"));
                }
                // Windows allows names that are no text.
                _ => {
                    let digits = path_bytes(&tab.path);
                    let digits = digits.iter().map(|b| format!("{b:02x}"));
                    out.push_str(&format!("path_bytes={}\n", digits.collect::<String>()));
                }
            }
            if tab.pinned {
                out.push_str("pinned=1\n");
            }
            let Some(look) = &tab.look else { continue };
            let show = match look.show {
                Show::Both => "both",
                Show::One(view) => NAMES[view as usize],
            };
            out.push_str(&format!(
                "show={show}\nfocus={}\ncaret={}\nanchor={}\ntop={} {}\nleft={} {}\n",
                NAMES[look.focus as usize],
                look.caret,
                look.anchor,
                look.top[0],
                look.top[1],
                look.left[0],
                look.left[1],
            ));
            out.push_str(&format!(
                "encoding={}\nunsure={}\nwrap={}\nlinked={}\nrow={}\ngroup={}\noverwrite={} {}\n",
                look.encoding.label(),
                u8::from(look.unsure),
                u8::from(look.wrap),
                u8::from(look.linked),
                look.format.row,
                look.format.group,
                u8::from(look.overwrite[0]),
                u8::from(look.overwrite[1]),
            ));
            let language = LANGUAGES.get(look.language).map_or("", |one| one.name);
            let locked = u8::from(look.locked);
            out.push_str(&format!("locked={locked}\nlanguage={language}\n"));
            if !look.marks.is_empty() {
                // Those that were only set are many, and take one line.
                let (named, plain): (Vec<_>, Vec<_>) = look
                    .marks
                    .iter()
                    .partition(|mark| mark.len > 0 || !mark.name.is_empty());
                let plain: Vec<String> = plain.iter().map(|mark| mark.at.to_string()).collect();
                if !plain.is_empty() {
                    out.push_str(&format!("marks={}\n", plain.join(" ")));
                }
                for Mark { at, len, name } in named {
                    out.push_str(&format!("named={at} {len} {name}\n"));
                }
            }
        }
        out
    }

    /// Takes what it understands.
    pub fn read(text: &str) -> Self {
        let mut session = Self::default();
        // Only a line of its own: names and paths can end like that, too.
        for block in text.split("\n[tab]\n").enumerate() {
            let (number, lines) = block;
            let find = |key: &str| {
                let mut lines = lines.lines().filter_map(|line| line.split_once('='));
                lines.find(|(k, _)| *k == key).map(|(_, value)| value)
            };
            if number == 0 {
                session.active = find("active").and_then(|n| n.parse().ok()).unwrap_or(0);
                continue;
            }
            let key = find("key").and_then(|key| u64::from_str_radix(key, 16).ok());
            let path = match (find("path"), find("path_bytes")) {
                (Some(path), _) => PathBuf::from(path),
                (_, Some(digits)) => bytes_path(&crate::hex::parse(digits).unwrap_or_default()),
                _ => PathBuf::new(),
            };
            let untitled = find("untitled").and_then(|n| n.parse().ok()).unwrap_or(0);
            let Some(key) = key.filter(|_| untitled > 0 || !path.as_os_str().is_empty()) else {
                continue;
            };
            session.tabs.push(Entry {
                key,
                untitled,
                path,
                pinned: find("pinned") == Some("1"),
                look: look(&find, lines),
            });
        }
        session
    }
}

fn look<'a>(find: &impl Fn(&str) -> Option<&'a str>, lines: &str) -> Option<Look> {
    fn pair<T: std::str::FromStr>(text: &str) -> Option<[T; 2]> {
        let (a, b) = text.split_once(' ')?;
        Some([a.parse().ok()?, b.parse().ok()?])
    }
    let view = |name: &str| match name {
        "hex" => View::Hex,
        _ => View::Text,
    };
    let on = |key| find(key) == Some("1");
    let format = Format::default();
    let choice = |key, all: [usize; 4], usual| {
        let number = find(key).and_then(|n| n.parse().ok());
        number.filter(|n| all.contains(n)).unwrap_or(usual)
    };
    let show = find("show")?;
    let encoding = find("encoding")?;
    Some(Look {
        show: match show {
            "both" => Show::Both,
            name => Show::One(view(name)),
        },
        focus: match show {
            "both" => view(find("focus")?),
            name => view(name),
        },
        caret: find("caret")?.parse().ok()?,
        anchor: find("anchor")?.parse().ok()?,
        top: pair(find("top")?)?,
        left: pair(find("left")?)?,
        encoding: Encoding::find(encoding)?,
        unsure: on("unsure"),
        wrap: on("wrap"),
        linked: on("linked"),
        format: Format {
            row: choice("row", Format::ROWS, format.row),
            group: choice("group", Format::GROUPS, format.group),
        },
        overwrite: pair::<u8>(find("overwrite")?)?.map(|n| n != 0),
        locked: on("locked"),
        language: LANGUAGES
            .iter()
            .position(|one| find("language") == Some(one.name))
            .unwrap_or(0),
        marks: {
            let marks = find("marks").unwrap_or_default().split(' ');
            let plain = marks.filter_map(|at| {
                Some(Mark {
                    at: at.parse().ok()?,
                    len: 0,
                    name: Arc::from(""),
                })
            });
            let named = lines.lines().filter_map(|line| {
                let mut parts = line.strip_prefix("named=")?.splitn(3, ' ');
                Some(Mark {
                    at: parts.next()?.parse().ok()?,
                    len: parts.next()?.parse().ok()?,
                    name: parts.next()?.into(),
                })
            });
            let mut marks: Vec<Mark> = plain.chain(named).take(10_000).collect();
            marks.sort_by_key(|mark| (mark.at, mark.len));
            marks.dedup_by_key(|mark| (mark.at, mark.len));
            marks
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_reads_as_it_was_written() {
        let look = Look {
            show: Show::Both,
            focus: View::Hex,
            caret: 1 << 41,
            anchor: 7,
            top: [3, 4],
            left: [0, 9],
            encoding: Encoding::Koi8U,
            unsure: true,
            wrap: true,
            linked: false,
            format: Format { row: 24, group: 4 },
            overwrite: [true, false],
            locked: true,
            language: 3,
            marks: [(4, 0, ""), (4, 9, "a = b [tab]"), (1 << 40, 0, "x")]
                .map(|(at, len, name)| Mark {
                    at,
                    len,
                    name: name.into(),
                })
                .to_vec(),
        };
        let tab = |key, untitled, path: &str, look| Entry {
            key,
            untitled,
            path: path.into(),
            pinned: untitled > 0,
            look,
        };
        let session = Session {
            active: 2,
            tabs: vec![
                tab(1, 0, "C:\\a = b [tab].txt", Some(look.clone())),
                tab(u64::MAX, 3, "", Some(look)),
                tab(8, 4, "ideas", None),
                tab(9, 0, "line\nbreak", None),
            ],
        };
        assert_eq!(Session::read(&session.write()), session);
        assert_eq!(
            Session::read("nonsense\n[tab]\nkey=x\n"),
            Session::default()
        );
    }
}
