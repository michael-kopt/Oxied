//! The numbers that the program works with. `ox.ini` can change each of them;
//! they count from the start of the program. What is part of a file format is
//! not here, because a change would make files of ours unreadable.

use std::sync::OnceLock;

use crate::settings::Settings;

const KB: u64 = 1024;
const MB: u64 = 1024 * KB;

macro_rules! tuning {
    ($($heading:literal: [$($name:ident $key:literal: $kind:ty = $usual:expr, $low:expr, $high:expr, $unit:expr, $what:literal;)*])*) => {
        /// Sizes are in bytes and times in milliseconds here, and in the unit
        /// of the key in `ox.ini`.
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub struct Tuning {
            $($(#[doc = $what] pub $name: $kind,)*)*
        }

        impl Tuning {
            pub fn read(settings: &Settings) -> Self {
                let read = |key: &str, usual: u64, low: u64, high: u64| {
                    let own = settings.find(key).and_then(|text| text.parse().ok());
                    own.unwrap_or(usual).clamp(low, high)
                };
                Self {
                    $($($name: (read($key, $usual, $low, $high) * $unit) as $kind,)*)*
                }
            }
        }

        /// Key, usual value and explanation of each, below its heading.
        const ALL: &[(&str, &[(&str, u64, u64, u64, &str)])] = &[
            $(($heading, &[$(($key, $usual, $low, $high, $what),)*]),)*
        ];
    };
}

tuning! {
    "Window": [
        window_width "window_width": i32 = 1200, 200, 20_000, 1, "Size of the window at the start, at 96 DPI";
        window_height "window_height": i32 = 760, 150, 20_000, 1, "Its height";
        margin "margin_px": u32 = 8, 0, 100, 1, "Space around the content of a view";
        hex_gap "hex_gap": usize = 2, 1, 16, 1, "Characters between the columns of the hex view";
        bytes_per_row "bytes_per_row": usize = 16, 8, 32, 1, "For new tabs: 8, 16, 24 or 32";
        bytes_per_group "bytes_per_group": usize = 1, 1, 8, 1, "For new tabs: 1, 2, 4 or 8";
        frame "frame_ms": u64 = 7, 1, 1000, 1, "Shortest time between two pictures while scrolling";
        patience "patience_ms": u32 = 60, 0, 5000, 1, "How long the old picture stays while bytes are read";
        tooltip "tooltip_ms": u32 = 30_000, 100, 32_000, 1, "How long the full path of a tab is shown";
        drag_scroll "drag_scroll_ms": u32 = 30, 5, 1000, 1, "Time between two rows while the mouse selects beyond the edge";
    ]
    "Files": [
        cache "cache_mb": usize = 128, 8, 65_536, MB, "Memory for the parts of files that were read";
        check "check_ms": u32 = 1000, 100, 3_600_000, 1, "How often is looked for changes by other programs";
        spare "spare_mb": u64 = 1, 0, 1 << 20, MB, "Free space that has to be left after saving";
        in_place "in_place_mb": u64 = 64, 1, 4096, MB, "Most that is changed by writing in place";
        undo_copy "undo_copy_mb": u64 = 64, 0, 1 << 20, MB, "Up to this size, old bytes are copied when a file is saved, so that undo can go back";
        copy_block "copy_block_kb": usize = 1024, 64, 65_536, KB, "Files are written and copied in parts of this size";
        start_wait "start_wait_ms": u64 = 3000, 0, 60_000, 1, "How long a start waits for another window that is just closing";
        encoding_sample "encoding_sample_kb": usize = 64, 4, 65_536, KB, "How much of a file is looked at to guess its encoding";
    ]
    "Kept changes": [
        typed_memory "typed_memory_mb": usize = 8, 1, 4096, MB, "Typed and pasted bytes in memory; the others are in a file";
        journal "journal_kb": u64 = 4096, 64, 4 << 20, KB, "Kept changes are written anew above this";
        journal_again "journal_again_ms": u64 = 5000, 100, 600_000, 1, "After a failure, writing them is tried again";
    ]
    "Text": [
        row_characters "row_characters": usize = 4096, 256, 16_384, 1, "A longer line continues on the next row";
        look_back "look_back_kb": u64 = 64, 64, 16_384, KB, "How far back the start of a line is looked for";
        line_block "line_block_kb": usize = 1024, 16, 65_536, KB, "Lines are counted in parts of this size";
        lines_tell "lines_tell_ms": u64 = 100, 10, 10_000, 1, "How often the progress of that is shown";
        word_steps "word_steps": usize = 4096, 16, 1 << 20, 1, "Characters that Ctrl+Left and Right go at most";
        completion "completion_kb": u64 = 256, 1, 65_536, KB, "Words are completed from this much text on both sides";
        completion_words "completion_words": usize = 24, 1, 100, 1, "Most words that are offered";
        most_selections "most_selections": usize = 20_000, 1, 1_000_000, 1, "Most rows of a rectangle, and selections";
        most_sorted "most_sorted_mb": u64 = 512, 1, 65_536, MB, "Most text that is sorted at once";
        edit_block "edit_block_kb": u64 = 4096, 64, 65_536, KB, "Commands for text read parts of this size";
        convert_block "convert_block_kb": usize = 1024, 64, 65_536, KB, "The same for converting";
        convert_told "convert_told": usize = 10, 1, 1000, 1, "Characters that cannot be converted, of which the place is told";
    ]
    "Colors for languages": [
        colors_exact "colors_exact_mb": u64 = 64, 0, 1 << 20, MB, "In larger files the colors are a guess from the lines near";
        colors_line "colors_line_kb": usize = 32, 1, 65_536, KB, "Longer lines have none";
        colors_guess "colors_guess_kb": u64 = 1024, 0, 1 << 30, KB, "A guess is shown first when this much has to be read";
        colors_near "colors_near_kb": u64 = 16, 1, 65_536, KB, "What is read around the visible lines";
        colors_point "colors_point_kb": u64 = 32, 1, 65_536, KB, "Distance between the places from which it goes on";
        colors_block "colors_block_kb": usize = 64, 4, 65_536, KB, "What is read at once for them";
    ]
    "Search and compare": [
        regex_memory "regex_memory_mb": usize = 256, 1, 4096, MB, "Most memory for one regular expression";
        longest_match "longest_match_kb": usize = 64, 4, 16_384, KB, "Longest match; a search needs 16 to 64 times as much memory";
        most_listed "most_listed": usize = 100_000, 1, 10_000_000, 1, "Matches and differences in a list; the others are counted";
        found_batch "found_batch": usize = 500, 1, 100_000, 1, "Matches that are put into the list at once";
        marks "marks_kb": u64 = 256, 1, 65_536, KB, "Around the visible part, matches are marked in this much";
        most_marks "most_marks": usize = 2000, 0, 1_000_000, 1, "Most matches that are marked at once";
        preview_bytes "preview_bytes": u64 = 256, 16, 65_536, 1, "What is shown before a match in the list; after it twice this";
        taken_over "taken_over": u64 = 64, 0, 4096, 1, "Up to this many selected bytes are put into the search dialog";
        compare_block "compare_block_kb": usize = 1024, 4, 65_536, KB, "Files are compared in parts of this size";
        sums_block "sums_block_kb": usize = 4096, 4, 65_536, KB, "Checksums read parts of this size";
        compare_tabs "compare_tabs": usize = 30, 1, 200, 1, "Open tabs that Compare offers";
    ]
    "Copying and filling": [
        most_copied "most_copied_mb": u64 = 64, 1, 1024, MB, "Most that is copied to the clipboard";
        copied_at_once "copied_at_once_mb": u64 = 4, 1, 1024, MB, "Up to this, without a thread for it";
        most_digits "most_digits_mb": usize = 16, 1, 512, MB, "Most bytes that are copied as digits";
        history_items "history_items": usize = 30, 1, 10_000, 1, "Copies that the clipboard history keeps";
        history "history_mb": usize = 16, 1, 1024, MB, "Most memory for them";
        most_filled "most_filled_gb": u64 = 64, 1, 8192, 1 << 30, "Most that is filled with bytes";
    ]
    "Input": [
        waiting_commands "waiting_commands": usize = 64, 1, 10_000, 1, "Commands that wait while a file is read";
        waiting_keys "waiting_keys": usize = 4096, 16, 1_000_000, 1, "The same for typing";
    ]
}

impl Default for Tuning {
    fn default() -> Self {
        Self::read(&Settings::parse(""))
    }
}

static NOW: OnceLock<Tuning> = OnceLock::new();

/// Before anything else, once.
pub fn set(tuning: Tuning) {
    let _ = NOW.set(tuning);
}

pub fn get() -> &'static Tuning {
    NOW.get_or_init(|| {
        let usual = Tuning::default();
        if !cfg!(test) {
            return usual;
        }
        // Small parts have many edges for the tests.
        Tuning {
            compare_block: 256,
            convert_block: 4096,
            longest_match: 256,
            edit_block: 64,
            ..usual
        }
    })
}

/// How much is searched at once: matches cross the edge between two parts.
pub fn search_block() -> usize {
    get().longest_match * 16
}

/// A line for each in `ox.ini`, which changes nothing. Those that `has`
/// knows are left out.
pub fn lines(has: impl Fn(&str) -> bool) -> String {
    let mut out = String::new();
    for (heading, all) in ALL {
        let mut part = String::new();
        for (key, usual, low, high, what) in *all {
            if has(key) {
                continue;
            }
            part += &format!("# {what} ({low} to {high})\n#{key}={usual}\n");
        }
        if !part.is_empty() {
            out += &format!("\n# {heading}\n{part}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_is_understood_without_its_sign() {
        let text = lines(|_| false);
        let mut count = 0;
        let mut plain = String::new();
        for line in text.lines().filter(|line| line.contains('=')) {
            let (_, value) = line.split_once('=').unwrap();
            assert!(value.parse::<u64>().is_ok(), "{line}");
            plain += line.trim_start_matches('#');
            plain.push('\n');
            count += 1;
        }
        assert!(count > 50);
        assert_eq!(Tuning::read(&Settings::parse(&plain)), Tuning::default());
        assert!(!lines(|key| key == "cache_mb").contains("cache_mb"));
    }

    #[test]
    fn values_are_kept_within_their_limits() {
        let text = "cache_mb=0\nmost_listed=7\ncheck_ms=x\n";
        let tuning = Tuning::read(&Settings::parse(text));
        assert_eq!(tuning.cache, 8 << 20);
        assert_eq!((tuning.most_listed, tuning.check), (7, 1000));
    }

    #[test]
    fn the_usual_values_are_within_their_limits() {
        for (_, all) in ALL {
            for (key, usual, low, high, _) in *all {
                assert!(low <= usual && usual <= high, "{key}");
            }
        }
    }
}
