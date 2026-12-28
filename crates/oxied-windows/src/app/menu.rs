//! What is in the menu bar, and the keys that choose it. The keys can be
//! changed in `ox.ini`.

use oxied_core::languages::LANGUAGES;
use oxied_core::rows::TABS as STOPS;

use super::*;

pub const BEGIN_SELECT: u16 = 400;
pub const BEGIN_RECT: u16 = 401;
pub const DATE_SHORT: u16 = 402;
pub const DATE_LONG: u16 = 403;
pub const DATE_ISO: u16 = 404;
pub const CHARACTERS: u16 = 405;
pub const COPY_PATH: u16 = 410;
pub const COPY_NAME: u16 = 411;
pub const COPY_FOLDER: u16 = 412;
pub const COPY_NAMES: u16 = 413;
pub const COPY_PATHS: u16 = 414;
pub const INDENT: u16 = 420;
pub const OUTDENT: u16 = 421;
/// Followed by one for each case.
pub const CASES: u16 = 422;
pub const DUPLICATE: u16 = 430;
pub const DELETE_LINES: u16 = 431;
pub const MOVE_UP: u16 = 432;
pub const MOVE_DOWN: u16 = 433;
pub const JOIN: u16 = 434;
pub const SPLIT: u16 = 435;
pub const REVERSE: u16 = 436;
pub const UNIQUE: u16 = 437;
pub const UNIQUE_NEAR: u16 = 438;
pub const REMOVE_EMPTY: u16 = 439;
pub const REMOVE_BLANK: u16 = 440;
pub const LINE_ABOVE: u16 = 441;
pub const LINE_BELOW: u16 = 442;
/// Two for each way: up, then down.
pub const SORTS: u16 = 445;
pub const COMMENT: u16 = 460;
pub const COMMENT_ADD: u16 = 461;
pub const COMMENT_REMOVE: u16 = 462;
pub const BLOCK_ADD: u16 = 463;
pub const BLOCK_REMOVE: u16 = 464;
pub const COMPLETE: u16 = 465;
pub const TRIM_END: u16 = 470;
pub const TRIM_START: u16 = 471;
pub const TRIM_BOTH: u16 = 472;
pub const BREAKS: u16 = 473;
pub const TO_SPACES: u16 = 475;
pub const TO_TABS: u16 = 476;
pub const TO_TABS_LEADING: u16 = 477;
pub const PASTE_TEXT: u16 = 480;
pub const PASTE_COLUMN: u16 = 481;
pub const PASTE_HEX: u16 = 482;
pub const PASTE_BASE64: u16 = 483;
pub const OPEN_SELECTED: u16 = 485;
pub const OPEN_LINK: u16 = 486;
pub const OPEN_FOLDER: u16 = 487;
pub const FIND_INSIDE: u16 = 488;
/// Four each: ignore case and whole word, match case, whole word, both.
pub const SELECT_EVERY: u16 = 490;
pub const SELECT_NEXT: u16 = 494;
pub const UNDO_SELECT: u16 = 498;
pub const SKIP_SELECT: u16 = 499;
pub const COLUMN_MODE: u16 = 500;
pub const COLUMN_EDITOR: u16 = 501;
pub const HISTORY: u16 = 502;
pub const LOCK: u16 = 503;
pub const CLEAR_HISTORY: u16 = 504;
pub const FIND: u16 = 510;
pub const FIND_NEXT: u16 = 511;
pub const FIND_PREVIOUS: u16 = 512;
pub const REPLACE: u16 = 513;
pub const FIND_SELECTED: u16 = 514;
pub const FIND_SELECTED_BACK: u16 = 515;
pub const RESULTS: u16 = 516;
pub const MARK: u16 = 520;
pub const MARK_NEXT: u16 = 521;
pub const MARK_PREVIOUS: u16 = 522;
pub const MARKS_CLEAR: u16 = 523;
pub const LANGUAGE: u16 = 530;
pub const TAB_WIDTH: u16 = 550;
pub const TAB_SPACES: u16 = 553;
pub const KEEP_HISTORY: u16 = 554;
pub const EDIT_SETTINGS: u16 = 555;

/// Followed by one for each form.
pub const COPY_AS: u16 = 560;
pub const INSERT_FILE: u16 = 566;
pub const FILL: u16 = 567;
pub const TYPE_CHARS: u16 = 568;
pub const VALUES: u16 = 570;
pub const SUMS: u16 = 571;
pub const COMPARE: u16 = 572;
pub const NEXT_DIFFERENCE: u16 = 573;
pub const PREVIOUS_DIFFERENCE: u16 = 574;
pub const DIFFERENCES: u16 = 575;
pub const NAME_MARK: u16 = 576;
pub const MARK_LIST: u16 = 577;

/// Followed by the others: as Windows, light, dark.
pub const THEME: u16 = 580;
pub const OPEN_WITH: u16 = 583;

/// The name of a command in `ox.ini`, and its usual keys.
const KEYS: &[(u16, &str, &str)] = &[
    (NEW, "new", "Ctrl+N"),
    (OPEN, "open", "Ctrl+O"),
    (SAVE, "save", "Ctrl+S"),
    (SAVE_AS, "save_as", "Ctrl+Shift+S"),
    (RENAME, "rename", ""),
    (CLOSE, "close_tab", "Ctrl+W"),
    (CLOSE_OTHERS, "close_other_tabs", ""),
    (CLOSE_UNPINNED, "close_unpinned_tabs", ""),
    (CLOSE_LEFT, "close_tabs_left", ""),
    (CLOSE_RIGHT, "close_tabs_right", ""),
    (CLOSE_UNCHANGED, "close_unchanged_tabs", ""),
    (PIN, "pin_tab", ""),
    (MOVE_LEFT, "move_tab_left", "Ctrl+Shift+PgUp"),
    (MOVE_RIGHT, "move_tab_right", "Ctrl+Shift+PgDn"),
    (RELOAD, "reload", "Ctrl+R"),
    (NEXT, "next_tab", "Ctrl+Tab"),
    (PREVIOUS, "previous_tab", "Ctrl+Shift+Tab"),
    (UNDO, "undo", "Ctrl+Z, Alt+Backspace"),
    (REDO, "redo", "Ctrl+Y, Ctrl+Shift+Z"),
    (CUT, "cut", "Ctrl+X, Shift+Del"),
    (COPY, "copy", "Ctrl+C, Ctrl+Ins"),
    (PASTE, "paste", "Ctrl+V, Shift+Ins"),
    (SELECT_ALL, "select_all", "Ctrl+A"),
    (OVERWRITE, "overwrite", "Ins"),
    (BEGIN_SELECT, "begin_end_select", "Ctrl+Shift+B"),
    (BEGIN_RECT, "begin_end_select_column", "Alt+Shift+B"),
    (DATE_SHORT, "insert_date_short", ""),
    (DATE_LONG, "insert_date_long", ""),
    (DATE_ISO, "insert_date_iso", ""),
    (CHARACTERS, "characters", ""),
    (COPY_PATH, "copy_path", ""),
    (COPY_NAME, "copy_name", ""),
    (COPY_FOLDER, "copy_folder", ""),
    (INDENT, "indent", ""),
    (OUTDENT, "outdent", ""),
    (CASES, "uppercase", "Ctrl+Shift+U"),
    (CASES + 1, "lowercase", "Ctrl+U"),
    (CASES + 2, "title_case", "Alt+U"),
    (CASES + 3, "sentence_case", "Ctrl+Alt+U"),
    (CASES + 4, "invert_case", ""),
    (DUPLICATE, "duplicate_line", "Ctrl+D"),
    (DELETE_LINES, "delete_line", "Ctrl+Shift+L"),
    (MOVE_UP, "move_line_up", "Ctrl+Shift+Up"),
    (MOVE_DOWN, "move_line_down", "Ctrl+Shift+Down"),
    (JOIN, "join_lines", "Ctrl+J"),
    (SPLIT, "split_lines", "Ctrl+I"),
    (LINE_ABOVE, "line_above", "Ctrl+Alt+Enter"),
    (LINE_BELOW, "line_below", "Ctrl+Alt+Shift+Enter"),
    (SORTS, "sort_lines", ""),
    (REVERSE, "reverse_lines", ""),
    (UNIQUE, "remove_duplicate_lines", ""),
    (REMOVE_EMPTY, "remove_empty_lines", ""),
    (COMMENT, "toggle_comment", "Ctrl+Q"),
    (COMMENT_ADD, "comment", "Ctrl+K"),
    (COMMENT_REMOVE, "uncomment", "Ctrl+Shift+K"),
    (BLOCK_ADD, "block_comment", "Ctrl+Shift+Q"),
    (BLOCK_REMOVE, "block_uncomment", ""),
    (COMPLETE, "complete_word", "Ctrl+Enter"),
    (TRIM_END, "trim_trailing", ""),
    (TRIM_BOTH, "trim_both", ""),
    (TO_SPACES, "tabs_to_spaces", ""),
    (TO_TABS, "spaces_to_tabs", ""),
    (PASTE_TEXT, "paste_text", "Ctrl+Shift+V"),
    (PASTE_COLUMN, "paste_column", ""),
    (PASTE_HEX, "paste_hex", ""),
    (PASTE_BASE64, "paste_base64", ""),
    (OPEN_SELECTED, "open_selected", ""),
    (OPEN_LINK, "open_link", ""),
    (FIND_INSIDE, "find_in_selection", ""),
    (SELECT_EVERY, "select_all_matches", ""),
    (SELECT_NEXT, "select_next_match", ""),
    (UNDO_SELECT, "undo_last_selection", ""),
    (SKIP_SELECT, "skip_match", ""),
    (COLUMN_EDITOR, "column_editor", "Alt+C"),
    (HISTORY, "clipboard_history", ""),
    (LOCK, "read_only", ""),
    (FIND, "find", "Ctrl+F"),
    (REPLACE, "replace", "Ctrl+H"),
    (FIND_NEXT, "find_next", "F3"),
    (FIND_PREVIOUS, "find_previous", "Shift+F3"),
    (FIND_SELECTED, "find_selected_next", "Ctrl+F3"),
    (
        FIND_SELECTED_BACK,
        "find_selected_previous",
        "Ctrl+Shift+F3",
    ),
    (RESULTS, "search_results", "F4"),
    (GO_TO, "go_to", "Ctrl+G"),
    (MARK, "bookmark", "Ctrl+F2"),
    (NAME_MARK, "name_bookmark", "Ctrl+Shift+F2"),
    (MARK_LIST, "bookmark_list", ""),
    (MARK_NEXT, "next_bookmark", "F2"),
    (MARK_PREVIOUS, "previous_bookmark", "Shift+F2"),
    (TEXT_VIEW, "text_view", "F7"),
    (HEX_VIEW, "hex_view", "F8"),
    (SPLIT_VIEW, "split_view", "F9"),
    (OTHER_VIEW, "other_side", "F6"),
    (WRAP, "wrap_lines", "Alt+Z"),
    (COPY_AS, "copy_hex", ""),
    (COPY_AS + 2, "copy_array", ""),
    (COPY_AS + 3, "copy_dump", ""),
    (VALUES, "values", "F11"),
    (FILL, "fill_bytes", ""),
    (INSERT_FILE, "insert_file", ""),
    (COMPARE, "compare", ""),
    (NEXT_DIFFERENCE, "next_difference", "Alt+Down"),
    (PREVIOUS_DIFFERENCE, "previous_difference", "Alt+Up"),
    (SUMS, "checksums", ""),
];

const PREFIX: &str = "key.";

/// The keys that a command has now.
fn keys_of(settings: &Settings, id: u16) -> String {
    let Some((_, name, usual)) = KEYS.iter().find(|entry| entry.0 == id) else {
        return String::new();
    };
    let own = settings.find(&format!("{PREFIX}{name}"));
    own.map_or_else(|| (*usual).to_string(), str::to_string)
}

/// `Ctrl+Shift+D` as Windows has it. `None` when it is none that may be a
/// shortcut: without Ctrl or Alt only the function keys and Ins.
fn parse(keys: &str) -> Option<ACCEL> {
    let mut flags = FVIRTKEY;
    let mut parts: Vec<&str> = keys.split('+').map(str::trim).collect();
    let last = parts.pop()?.to_ascii_uppercase();
    for part in parts {
        flags |= match part.to_ascii_lowercase().as_str() {
            "ctrl" => FCONTROL,
            "shift" => FSHIFT,
            "alt" => FALT,
            _ => return None,
        };
    }
    let plain = !flags.contains(FCONTROL) && !flags.contains(FALT);
    let mut chars = last.chars();
    let one = chars.next().filter(|_| chars.as_str().is_empty());
    let number = last.strip_prefix('F').and_then(|n| n.parse::<u16>().ok());
    let key = match (last.as_str(), one, number) {
        (_, Some(c), _) if c.is_ascii_alphanumeric() && !plain => c as u16,
        (_, _, Some(n @ 1..=24)) => 0x6F + n,
        ("INS", ..) => VK_INSERT.0,
        ("DEL", ..) if flags != FVIRTKEY => VK_DELETE.0,
        ("BACKSPACE", ..) if !plain => VK_BACK.0,
        ("ENTER", ..) if !plain => VK_RETURN.0,
        ("SPACE", ..) if !plain => VK_SPACE.0,
        ("TAB", ..) if flags.contains(FCONTROL) => VK_TAB.0,
        ("PGUP", ..) if !plain => VK_PRIOR.0,
        ("PGDN", ..) if !plain => VK_NEXT.0,
        ("UP", ..) if !plain => VK_UP.0,
        ("DOWN", ..) if !plain => VK_DOWN.0,
        ("LEFT", ..) if !plain => VK_LEFT.0,
        ("RIGHT", ..) if !plain => VK_RIGHT.0,
        _ => return None,
    };
    Some(ACCEL {
        fVirt: flags,
        key,
        cmd: 0,
    })
}

/// The shortcuts, and those of the settings that cannot be used.
pub fn shortcuts(settings: &Settings) -> (Vec<ACCEL>, Vec<String>) {
    let (mut table, mut wrong) = (Vec::<ACCEL>::new(), Vec::new());
    for &(id, name, _) in KEYS {
        let all = keys_of(settings, id);
        for keys in all
            .split(',')
            .map(str::trim)
            .filter(|keys| !keys.is_empty())
        {
            let parsed = parse(keys);
            let taken = |key: &ACCEL| {
                let same = |other: &&ACCEL| other.fVirt == key.fVirt && other.key == key.key;
                table.iter().any(|other| same(&other))
            };
            match parsed {
                Some(key) if !taken(&key) => table.push(ACCEL { cmd: id, ..key }),
                Some(_) => wrong.push(format!("{name}: {keys} is taken")),
                None => wrong.push(format!("{name}: {keys} is no shortcut")),
            }
        }
    }
    (table, wrong)
}

/// All commands with their keys, as lines for `ox.ini` that change nothing.
pub fn key_lines() -> String {
    let mut out = String::from(
        "# Shortcuts. Remove the # before a line to change one; separate several with commas.\n",
    );
    for (_, name, keys) in KEYS {
        out += &format!("#{PREFIX}{name}={keys}\n");
    }
    out
}

enum Entry {
    /// A command.
    Do(u16, &'static str),
    Sub(&'static str, &'static [Entry]),
    Line,
    /// One for each language.
    Languages,
    /// One for each of these, after the first.
    Numbers(u16, &'static str, &'static [usize]),
    Encodings,
}

use Entry::{Do, Line, Sub};

const EDIT: &[Entry] = &[
    Do(UNDO, "&Undo"),
    Do(REDO, "&Redo"),
    Line,
    Do(CUT, "Cu&t"),
    Do(COPY, "&Copy"),
    Sub(
        "Copy Bytes in a &Form",
        &[
            Do(COPY_AS, "&Hex with Spaces"),
            Do(COPY_AS + 1, "Hex &without Spaces"),
            Do(COPY_AS + 2, "&Array for Source Text"),
            Do(COPY_AS + 3, "Hex &Dump"),
            Do(COPY_AS + 4, "&Base64"),
        ],
    ),
    Do(PASTE, "&Paste"),
    Sub(
        "Paste &Special",
        &[
            Do(PASTE_TEXT, "Plain &Text"),
            Do(PASTE_COLUMN, "As a &Column"),
            Do(PASTE_HEX, "Bytes Written as &Hex"),
            Do(PASTE_BASE64, "Bytes Written as &Base64"),
        ],
    ),
    Do(DELETE, "&Delete"),
    Do(SELECT_ALL, "Select &All"),
    Line,
    Sub(
        "&Insert",
        &[
            Do(DATE_SHORT, "Date and Time (&Short)"),
            Do(DATE_LONG, "Date and Time (&Long)"),
            Do(DATE_ISO, "Date and Time (&ISO 8601)"),
            Do(CHARACTERS, "&Character…"),
        ],
    ),
    Sub(
        "Cop&y to Clipboard",
        &[
            Do(COPY_PATH, "Full File &Path"),
            Do(COPY_NAME, "&Filename"),
            Do(COPY_FOLDER, "&Directory Path"),
            Line,
            Do(COPY_NAMES, "&All Filenames"),
            Do(COPY_PATHS, "All File Pa&ths"),
        ],
    ),
    Do(HISTORY, "Clipboard &History"),
    Do(CLEAR_HISTORY, "Cl&ear Clipboard History"),
    Line,
    Do(LOCK, "Read-On&ly"),
    Do(OVERWRITE, "&Overwrite"),
];

/// The changes to whole lines, letters and blanks.
const TEXT: &[Entry] = &[
    Sub(
        "I&ndent",
        &[
            Do(INDENT, "&Increase Line Indent\tTab"),
            Do(OUTDENT, "&Decrease Line Indent\tShift+Tab"),
        ],
    ),
    Sub(
        "Con&vert Case to",
        &[
            Do(CASES, "&UPPERCASE"),
            Do(CASES + 1, "&lowercase"),
            Do(CASES + 2, "&Title Case"),
            Do(CASES + 3, "&Sentence case"),
            Do(CASES + 4, "&iNVERT cASE"),
        ],
    ),
    Sub(
        "&Line Operations",
        &[
            Do(DUPLICATE, "&Duplicate Current Line"),
            Do(DELETE_LINES, "D&elete Current Line"),
            Do(MOVE_UP, "Move &Up Current Line"),
            Do(MOVE_DOWN, "Move Do&wn Current Line"),
            Do(LINE_ABOVE, "Insert Blank Line &Above"),
            Do(LINE_BELOW, "Insert Blank Line &Below"),
            Line,
            Do(JOIN, "&Join Lines"),
            Do(SPLIT, "&Split Lines…"),
            Line,
            Do(UNIQUE, "Remove Dupli&cate Lines"),
            Do(UNIQUE_NEAR, "Remove Co&nsecutive Duplicate Lines"),
            Do(REMOVE_EMPTY, "Remove Emp&ty Lines"),
            Do(REMOVE_BLANK, "Remove Empty Lines with Blan&ks"),
            Line,
            Do(REVERSE, "&Reverse Line Order"),
            Do(SORTS, "Sort Lines &Lexicographically Ascending"),
            Do(SORTS + 1, "Sort Lines Lexicographically Descending"),
            Do(SORTS + 2, "Sort Lines &Ignoring Case Ascending"),
            Do(SORTS + 3, "Sort Lines Ignoring Case Descending"),
            Do(SORTS + 4, "Sort Lines as Inte&gers Ascending"),
            Do(SORTS + 5, "Sort Lines as Integers Descending"),
            Do(SORTS + 6, "Sort Lines as Deci&mals Ascending"),
            Do(SORTS + 7, "Sort Lines as Decimals Descending"),
            Do(SORTS + 8, "Sort Lines by Lengt&h Ascending"),
            Do(SORTS + 9, "Sort Lines by Length Descending"),
        ],
    ),
    Sub(
        "C&omment/Uncomment",
        &[
            Do(COMMENT, "&Toggle Line Comment"),
            Do(COMMENT_ADD, "&Line Comment"),
            Do(COMMENT_REMOVE, "Line &Uncomment"),
            Do(BLOCK_ADD, "&Block Comment"),
            Do(BLOCK_REMOVE, "Block U&ncomment"),
        ],
    ),
    Sub(
        "&Blank Operations",
        &[
            Do(TRIM_END, "Trim &Trailing Space"),
            Do(TRIM_START, "Trim &Leading Space"),
            Do(TRIM_BOTH, "Trim Leading &and Trailing Space"),
            Do(BREAKS, "&EOL to Space"),
            Line,
            Do(TO_SPACES, "TAB to &Space"),
            Do(TO_TABS, "Space to TA&B (All)"),
            Do(TO_TABS_LEADING, "Space to TAB (Lea&ding)"),
        ],
    ),
    Line,
    Do(COMPLETE, "&Word Completion"),
    Do(CHARACTERS, "Character &Panel"),
];

const SELECTION: &[Entry] = &[
    Do(BEGIN_SELECT, "Begin/End &Select"),
    Do(BEGIN_RECT, "Begin/End Select in Column &Mode"),
    Line,
    Sub(
        "Multi-s&elect All",
        &[
            Do(SELECT_EVERY, "&Ignore Case && Whole Word"),
            Do(SELECT_EVERY + 1, "Match &Case Only"),
            Do(SELECT_EVERY + 2, "Match &Whole Word Only"),
            Do(SELECT_EVERY + 3, "Match Case && Whole Wor&d"),
        ],
    ),
    Sub(
        "Multi-select Ne&xt",
        &[
            Do(SELECT_NEXT, "&Ignore Case && Whole Word"),
            Do(SELECT_NEXT + 1, "Match &Case Only"),
            Do(SELECT_NEXT + 2, "Match &Whole Word Only"),
            Do(SELECT_NEXT + 3, "Match Case && Whole Wor&d"),
        ],
    ),
    Do(UNDO_SELECT, "&Undo the Latest Added Multi-Select"),
    Do(SKIP_SELECT, "S&kip Current && Go to Next Multi-select"),
    Line,
    Do(COLUMN_MODE, "&Column Mode…"),
    Do(COLUMN_EDITOR, "Column E&ditor…"),
    Line,
    Sub(
        "On Selectio&n",
        &[
            Do(OPEN_SELECTED, "&Open File"),
            Do(OPEN_FOLDER, "Open Containing &Folder in Explorer"),
            Do(OPEN_LINK, "Open &Link"),
            Line,
            Do(FIND_INSIDE, "&Search in Selection…"),
        ],
    ),
];

const SEARCH: &[Entry] = &[
    Do(FIND, "&Find…"),
    Do(REPLACE, "&Replace…"),
    Do(FIND_NEXT, "Find &Next"),
    Do(FIND_PREVIOUS, "Find &Previous"),
    Do(FIND_SELECTED, "&Select and Find Next"),
    Do(FIND_SELECTED_BACK, "Select and Find Pre&vious"),
    Do(RESULTS, "Search Resu&lts Window"),
    Line,
    Do(GO_TO, "&Go to…"),
    Line,
    Do(MARK, "Toggle &Bookmark"),
    Do(MARK_NEXT, "Ne&xt Bookmark"),
    Do(MARK_PREVIOUS, "Previous Boo&kmark"),
    Do(MARKS_CLEAR, "&Clear All Bookmarks"),
    Do(NAME_MARK, "N&ame Bookmark or Selection…"),
    Do(MARK_LIST, "List of Bookmarks an&d Ranges"),
];

/// What is for bytes rather than for text.
const TOOLS: &[Entry] = &[
    Do(VALUES, "&Values at the Caret"),
    Do(TYPE_CHARS, "Type &Characters in the Hex View\tTab"),
    Line,
    Do(FILL, "&Fill with Bytes…"),
    Do(INSERT_FILE, "&Insert File…"),
    Line,
    Do(COMPARE, "Compare &with…"),
    Do(NEXT_DIFFERENCE, "&Next Difference"),
    Do(PREVIOUS_DIFFERENCE, "&Previous Difference"),
    Do(DIFFERENCES, "&List of Differences"),
    Line,
    Do(SUMS, "Check&sums"),
];

const CLOSE_MANY: Entry = Sub(
    "Close M&ultiple Tabs",
    &[
        Do(CLOSE_OTHERS, "Close All But &This"),
        Do(CLOSE_UNPINNED, "Close All But &Pinned"),
        Do(CLOSE_LEFT, "Close All to the &Left"),
        Do(CLOSE_RIGHT, "Close All to the &Right"),
        Do(CLOSE_UNCHANGED, "Close All &Unchanged"),
    ],
);

/// For the tab under the mouse. All of these are in the menu bar, too.
const TAB: &[Entry] = &[
    Do(CLOSE, "&Close"),
    CLOSE_MANY,
    Do(PIN, "&Pin Tab"),
    Line,
    Do(SAVE, "&Save"),
    Do(SAVE_AS, "Save &As…"),
    Do(RENAME, "Re&name…"),
    Do(RELOAD, "&Reload"),
    Line,
    Sub(
        "Cop&y to Clipboard",
        &[
            Do(COPY_PATH, "Copy Full File &Path"),
            Do(COPY_NAME, "Copy &Filename"),
            Do(COPY_FOLDER, "Copy Current &Directory Path"),
        ],
    ),
];

const BAR: &[(&str, &[Entry])] = &[
    (
        "&File",
        &[
            Do(NEW, "&New"),
            Do(OPEN, "&Open…"),
            Do(RELOAD, "&Reload"),
            Do(AUTO_RELOAD, "Reload Changed Files by &Themselves"),
            Line,
            Do(SAVE, "&Save"),
            Do(SAVE_AS, "Save &As…"),
            Do(RENAME, "Rena&me…"),
            Do(SAVE_SELECTION, "Save Se&lection As…"),
            Do(PATCH, "&Write Changes in Place…"),
            Do(EXPORT_CHANGES, "&Export Changes…"),
            Do(LOCATE, "Locate Or&iginal…"),
            Line,
            Do(SESSION, "&Keep Tabs and Changes"),
            Do(RECOVERY, "Kept &Data…"),
            Line,
            Do(CLOSE, "&Close Tab"),
            CLOSE_MANY,
            Do(EXIT, "E&xit\tAlt+F4"),
        ],
    ),
    ("&Edit", EDIT),
    ("Te&xt", TEXT),
    ("Select&ion", SELECTION),
    ("&Search", SEARCH),
    (
        "&View",
        &[
            Do(TEXT_VIEW, "&Text"),
            Do(HEX_VIEW, "&Hex"),
            Do(SPLIT_VIEW, "&Split"),
            Line,
            Do(OTHER_VIEW, "&Other Side"),
            Do(LINKED, "Scroll Both Sides Togeth&er"),
            Line,
            Do(WRAP, "&Wrap Lines"),
            Entry::Numbers(ROW, "&Bytes per Row", &Format::ROWS),
            Entry::Numbers(GROUP, "Bytes per &Group", &Format::GROUPS),
        ],
    ),
    ("T&ools", TOOLS),
    ("E&ncoding", &[Entry::Encodings]),
    ("&Language", &[Entry::Languages]),
    (
        "Se&ttings",
        &[
            Sub(
                "The&me",
                &[
                    Do(THEME, "As &Windows"),
                    Do(THEME + 1, "&Light"),
                    Do(THEME + 2, "&Dark"),
                ],
            ),
            Line,
            Entry::Numbers(TAB_WIDTH, "&Tab Width", &STOPS),
            Do(TAB_SPACES, "Indent with &Spaces"),
            Line,
            Do(KEEP_HISTORY, "Keep Clipboard &History"),
            Line,
            Do(OPEN_WITH, "Show in \"&Open with\" of Explorer"),
            Line,
            Do(EDIT_SETTINGS, "&Edit Settings and Shortcuts"),
        ],
    ),
    (
        "&Window",
        &[
            Do(NEXT, "&Next Tab"),
            Do(PREVIOUS, "&Previous Tab"),
            Line,
            Do(MOVE_LEFT, "Move Tab to the &Left"),
            Do(MOVE_RIGHT, "Move Tab to the &Right"),
            Do(PIN, "P&in Tab"),
        ],
    ),
    ("&Help", &[Do(ABOUT, "&About Oxied")]),
];

/// Where the bar has the menu with this label.
pub fn place(label: &str) -> i32 {
    let place = BAR.iter().position(|(name, _)| *name == label);
    place.map_or(-1, |place| place as i32)
}

/// The ids of a menu, for what is common to all of them.
fn ids(entries: &[Entry], out: &mut Vec<u16>) {
    for entry in entries {
        match entry {
            Do(id, _) => out.push(*id),
            Sub(_, entries) => ids(entries, out),
            _ => {}
        }
    }
}

/// What these menus do needs a file.
pub fn for_files() -> Vec<u16> {
    let mut all = Vec::new();
    for menu in [EDIT, TEXT, SELECTION, SEARCH, TOOLS] {
        ids(menu, &mut all);
    }
    let always = [
        HISTORY,
        CLEAR_HISTORY,
        CHARACTERS,
        COLUMN_MODE,
        RESULTS,
        DIFFERENCES,
    ];
    all.retain(|id| !always.contains(id));
    all
}

/// Fills a menu. The text of a command gets its first key.
fn fill(menu: HMENU, entries: &[Entry], settings: &Settings) -> Result<()> {
    // SAFETY: the texts are copied, and a submenu belongs to its parent.
    let add = |menu, id: u16, label: &str| unsafe {
        AppendMenuW(menu, MF_STRING, usize::from(id), &HSTRING::from(label))
    };
    // SAFETY: as above.
    let sub = |child: HMENU, label: &str| unsafe {
        AppendMenuW(menu, MF_POPUP, child.0 as usize, &HSTRING::from(label))
    };
    for entry in entries {
        match entry {
            Do(id, label) => {
                let keys = keys_of(settings, *id);
                let first = keys.split(',').next().unwrap_or_default().trim();
                if first.is_empty() {
                    add(menu, *id, label)?;
                } else {
                    let label = label.split('\t').next().unwrap_or_default();
                    add(menu, *id, &format!("{label}\t{first}"))?;
                }
            }
            Sub(label, entries) => {
                // SAFETY: plain creation.
                let child = unsafe { CreatePopupMenu()? };
                fill(child, entries, settings)?;
                sub(child, label)?;
            }
            // SAFETY: a live menu.
            Line => unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, None)? },
            Entry::Languages => {
                for (id, language) in (LANGUAGE..).zip(&LANGUAGES) {
                    add(menu, id, language.name)?;
                }
            }
            Entry::Numbers(first, label, all) => {
                // SAFETY: plain creation.
                let child = unsafe { CreatePopupMenu()? };
                for (id, number) in (*first..).zip(*all) {
                    add(child, id, &format!("&{number}"))?;
                }
                sub(child, label)?;
            }
            Entry::Encodings => {}
        }
    }
    Ok(())
}

/// The menu of a tab. The entries are as those of the bar are now.
pub fn for_tab(bar: HMENU, settings: &Settings) -> Result<HMENU> {
    let mut all = Vec::new();
    ids(TAB, &mut all);
    // SAFETY: live menus of this thread.
    unsafe {
        let menu = CreatePopupMenu()?;
        fill(menu, TAB, settings)?;
        for id in all.into_iter().map(u32::from) {
            let state = GetMenuState(bar, id, MF_BYCOMMAND);
            if state != u32::MAX {
                let _ = EnableMenuItem(menu, id, MF_BYCOMMAND | MENU_ITEM_FLAGS(state) & MF_GRAYED);
                CheckMenuItem(menu, id, state & MF_CHECKED.0);
            }
        }
        Ok(menu)
    }
}

pub fn bar(settings: &Settings) -> Result<HMENU> {
    // SAFETY: plain creation; the bar owns the menus appended to it, and the
    // texts are copied.
    unsafe {
        let bar = CreateMenu()?;
        for (label, entries) in BAR {
            let menu = if matches!(entries, [Entry::Encodings]) {
                convert::menu()?
            } else {
                let menu = CreatePopupMenu()?;
                fill(menu, entries, settings)?;
                menu
            };
            AppendMenuW(bar, MF_POPUP, menu.0 as usize, &HSTRING::from(*label))?;
        }
        Ok(bar)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_usual_keys_are_all_valid_and_none_is_there_twice() {
        let (table, wrong) = shortcuts(&Settings::default());
        assert!(wrong.is_empty(), "{wrong:?}");
        assert!(table.len() > 50);
        // Every line for the settings is understood when the # is gone.
        let text = key_lines().replace('#', "");
        assert_eq!(shortcuts(&Settings::parse(&text)).1, wrong);
    }

    #[test]
    fn keys_can_be_changed_and_taken_away() {
        let text = "key.duplicate_line=Ctrl+Alt+F5\nkey.find=\nkey.undo=Q, Ctrl+Y\n";
        let settings = Settings::parse(text);
        let (table, wrong) = shortcuts(&settings);
        let duplicate = table.iter().find(|key| key.cmd == DUPLICATE).unwrap();
        assert_eq!(
            (duplicate.key, duplicate.fVirt),
            (0x74, FVIRTKEY | FCONTROL | FALT)
        );
        assert!(table.iter().all(|key| key.cmd != FIND));
        // A letter alone could not be typed any more; and Ctrl+Y is now undo.
        assert_eq!(wrong.len(), 2);
    }

    #[test]
    fn no_command_is_in_the_menu_twice_but_the_characters() {
        let mut all = Vec::new();
        for (_, entries) in BAR {
            ids(entries, &mut all);
        }
        all.sort_unstable();
        let twice: Vec<_> = all
            .windows(2)
            .filter(|w| w[0] == w[1])
            .map(|w| w[0])
            .collect();
        assert_eq!(twice, [CHARACTERS]);
        // What a tab offers can be reached without a mouse.
        let mut tab = Vec::new();
        ids(TAB, &mut tab);
        assert!(tab.iter().all(|id| all.contains(id)));
    }

    /// Letters under which the entries of a menu are found.
    fn letters(entries: &[Entry], name: &str) {
        let mut seen = Vec::new();
        for entry in entries {
            let (Do(_, label) | Sub(label, _)) = entry else {
                continue;
            };
            if let Sub(name, entries) = entry {
                letters(entries, name);
            }
            let label = label.replace("&&", "");
            let Some((_, rest)) = label.split_once('&') else {
                continue;
            };
            let letter = rest.chars().next().unwrap().to_ascii_lowercase();
            assert!(!seen.contains(&letter), "{letter} is twice in {name}");
            seen.push(letter);
        }
    }

    #[test]
    fn no_letter_is_twice_in_a_menu() {
        for (name, entries) in BAR {
            letters(entries, name);
        }
        letters(TAB, "the menu of a tab");
        let names: Vec<Entry> = BAR.iter().map(|(name, _)| Do(0, name)).collect();
        letters(&names, "the bar");
    }
}
