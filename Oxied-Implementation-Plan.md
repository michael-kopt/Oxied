# Oxied — implementation plan

**Native text and hex editor · Rust · Windows first, macOS second**  
**Executable** `ox.exe` on Windows and `ox` on macOS · **Distribution** Free and open source · **Proposed license** MIT OR Apache-2.0

Oxied should feel equally useful for changing one setting in a 2 KB configuration file and inspecting a byte near the end of a 2 TB memory dump. Build the first working version around one testable promise. A user can jump to an arbitrary byte, edit it, switch views, quit without saving, and recover the change without copying the entire file.

## 1. Release sequence

| Milestone | First usable result | Dependency |
|---|---|---|
| M0 | Native Windows shell and repeatable measurements | Windows toolchain |
| M1 | Read-only text and hex views over a terabyte-scale source | M0 |
| M2 | One editable document with undo shared between views | M1 |
| M3 | Recoverable tabs, safe saves and fixed-size patches | M2 |
| M4 | Encoding and line-ending controls | M3 |
| M5 | Text editing, column tools and search | M4 |
| M6 | Hex inspection, search, editing and comparison | M3, M4 and shared search from M5 |
| M7 | Focused highlighting, themes and Windows 1.0 | M5 and M6 |
| M8 | Native macOS release using the same Rust engine | Windows release and Mac test hardware |

**Scope boundary.** Include plain text, arbitrary bytes and the tools needed to inspect and change them. Leave out projects, language servers, debugging, rich text, plug-ins, terminals and cloud services. Open source files such as `.cs` and `.java` as plain text. Treat dumps as files. Virtual-address navigation requires a format-specific mapping and can follow 1.0.

## 2. Architecture and ownership

Keep the native applications small. Each owns its menus, tabs, dialogs, accessibility, input methods, clipboard, scrolling and visible text layout. The shared core owns the document and every operation that changes bytes.

| Cargo package | Responsibilities |
|---|---|
| `oxied-core` | Document side: byte sources, page cache, piece tree, revision history, indexing, search, codecs, save plans and recovery. Editor side, in its own modules: commands, keymap, selections, viewport requests, text-to-byte mapping, hex inspector, theme roles, settings and session state. No window handles or toolkit types, and `#![forbid(unsafe_code)]` |
| `oxied-windows` | Win32 via the Rust `windows` crate, native text layout with DirectWrite, drawing with Direct2D, Windows file and input adapters |
| `oxied-macos` | AppKit via `objc2`, Core Text, native input, menus, accessibility and file adapters. Add at M8 |

Keep platform handles and unsafe binding calls inside the adapters. Use OS drawing APIs for a custom editor viewport. Avoid transferring the entire file into a native text box. No Qt, GTK, webview or independent graphics engine.

### Build on Ferrum Navigator

Oxied follows the project structure of Ferrum Navigator (`D:\Projects\FerrumNavigator`): one platform-independent core crate, one native crate per OS, the same toolchain and the same release pipeline. It has the same license, MIT OR Apache-2.0. Copy the parts below into Oxied and adapt them. Do not make either project depend on the other. Copy from a commit, starting with 1.2.0 (`1529e6e`), not from the working folder, and note the commit in the first Oxied commit.

| Ferrum Navigator part | Use in Oxied |
|---|---|
| `Cargo.toml`, `rust-toolchain.toml`, `rustfmt.toml`, `.gitattributes`, `.gitignore`, `deny.toml` | Copy and rename. Edition 2024, `windows` crate, workspace lints, `panic = "abort"` in release builds |
| `.github` workflows, `scripts/build.ps1`, `package.ps1`, `smoke-test.ps1` | Copy and rename. They cover format, Clippy, tests, CodeQL, cargo-deny, packing with a static C runtime, build attestation and a draft release |
| `build.rs`, `fn.exe.manifest`, `make-icon.ps1` | Copy, with a new icon. The manifest sets `activeCodePage` to UTF-8, which affects the ANSI menu. See M4 |
| `dark.rs`, `skin.rs`, `menu_bar.rs`, `accessible.rs`, `clipboard.rs`, `file_dialog.rs` | Adapt. `skin.rs` takes its colors from `panel_view.rs` and `tuning.rs`, so separate the palette first |
| `keymap.rs`, `settings.rs`, `tuning.rs` | Adapt the design: named actions with remappable chords, plain-text settings with a backup and damage recovery, and colors as data. Replace the actions and keys |
| `ferrum-core/src/viewer.rs` | Starting point for M1: the `Source` trait, encoding detection, 16-byte hex rows and chunked search with overlap. It is read-only |
| `scripts/live`, the virtual machine runner and the `local` folder | Copy the framework, write new suites. See the workflow below |

These parts do not carry over and are new work:

- **Reads.** Ferrum's `FileSource` seeks on one handle, and its viewer reads visible rows on the UI thread. Oxied needs positioned reads on workers, because a slow disk or share must not block typing.
- **Drawing.** Ferrum draws with GDI. The Oxied viewport uses DirectWrite and Direct2D. Menus, dialogs and the status bar can keep Ferrum's approach.
- **Recovery.** Ferrum's `journal.rs` explains interrupted jobs and never replays them, and it flushes only its header to disk. The M3 journal needs its own format.
- **Text input and accessibility.** Ferrum relies on standard controls for both. A custom viewport must provide them itself.

### Development and test workflow

Use the workflow of Ferrum Navigator, with the same folders: `crates`, `docs`, `scripts`, `scripts/live`, `.github`, and `dist` and `local`, which Git ignores. `local` holds fixtures, work files, logs, pictures and the settings and passwords of the test machine.

| Step | Where | What runs |
|---|---|---|
| Every change | Virtual machine and CI | Format, Clippy and packing on the development PC. Unit tests with `run-vm.ps1 -Names unit`. CI also runs the smoke test |
| Every finished slice | Virtual machine | `build.ps1`, then `run-vm.ps1 -Names <suites>` for the suites concerned |
| Every milestone | Virtual machine | All live suites. Record the date, results and deviations below the item in this plan |
| Performance | Virtual machine, since M4 | `run-vm.ps1 -Names measure,measure-save,measure-views,measure-load`. Results up to M3 are from the development PC and cannot be compared with these |
| Release | Clean virtual machine snapshot | `verify-clean.ps1` with the packaged ZIP first, then all suites and section 6. A tag then makes a draft release, published by hand |
| By hand | Development PC | Narrator, contrast theme, a real IME, several displays, removable drive |

**Copy almost as is:** `guard.ps1`, which refuses to delete anything outside the test folder, `suites.ps1`, `run-vm.ps1`, `vm.ps1` and `verify-clean.ps1`. The same VMware machine can serve both projects, with `C:\Oxied` beside `C:\FerrumNavigator`. Never run both at once, because the suites share its keyboard and screen. *(Since M4 it runs without a window, and nothing opens Oxied or runs its tests on the development PC. `run-all.ps1`, which did that, is gone.)* Create Oxied's own `local\vm.psd1` and credential files, and never commit them.

**Change while copying:**

- Ferrum's helpers read standard list controls through window messages. Oxied's viewport is custom, so read its text, caret and selection through the UI Automation provider from M1, and send real key presses. This also tests accessibility in every run.
- Put all helpers into `common.ps1`. Some older Ferrum suites load parts of other suites as text.
- Wait until the program reports that it is ready instead of for a fixed time.
- Copy the whole result folder back from the machine instead of a list of picture names per suite.
- Compare saved files by hash or exact bytes in every suite that writes.

**Suites to write:** `open` and `jump` (M1), `edit` and `input` (M2), `session`, `save`, `patch`, `crash` and `external` (M3), `encoding` (M4), `text`, `column`, `search`, `tabs` and `look` (M5), `hex` and `compare` (M6), `access`, `dpi`, `clean` and `scenario` (M7).

**Power loss.** Ending the process does not test flushing, because Windows still writes what the program handed over. Add a runner on the development PC that switches the virtual machine off hard during a journal write, a save and a patch, starts it again and checks recovery. Do this on a snapshot, so a damaged machine can be set back. *(Done in M3: `run-power.ps1`. The snapshot `clean` is there for that and was not needed.)*

### How an edit reaches both views

1. A native event becomes an editor command. The controller resolves the selection against the current document revision.
2. The core records a replacement over a half-open byte range, updates the piece tree and creates one undo transaction. The original file stays unchanged until an explicit save.
3. Both views receive the changed ranges and updated anchors. Only affected visible rows require immediate layout. A worker records the transaction for recovery.
4. Searches, line indexing and highlighting read a specific revision. Workers return bounded batches. Drop stale results after an edit, reload or tab close.

### Storage rules

- Use checked 64-bit byte offsets, lengths and line counts. Limit conversions to machine-sized integers to validated buffers. Map scrollbar positions to logical offsets without losing precise keyboard navigation.
- Start with positioned reads and a shared, bounded page cache. Prioritize visible bytes over prefetch and background scans. Consider windowed mapping only after measuring it and testing external truncation.
- Represent the document as a balanced tree of references to original ranges and append-only edit storage. Cache subtree byte lengths. Coalesce adjacent pieces. Spill large inserts, undo data and index blocks to disk.
- Build sparse line checkpoints in the background. Handle CRLF across pages, split multibyte sequences and very long lines. Preserve enough decoder state to resume safely. Seek by byte immediately. Report progress for line numbers that require scanning.
- Keep byte, character, grapheme and visual-column positions distinct. If a hex selection bisects a character, preserve its exact byte range and indicate the partial character in text mode. Never silently widen a write.
- Render split views from the same revision. Keep a shared byte anchor with optional synchronized scrolling. A text caret can snap to a valid boundary without changing the saved hex selection.

### When another program changes an open file

Unedited content is read from the original file on demand. A change by another program could therefore mix old and new bytes in the view, in undo and in a save. Apply these rules from the first editable build:

- Open files for viewing with full sharing, so logs and files in use can be opened and other programs keep working.
- On the first edit of a file up to 64 MiB (configurable), copy the original into private storage and read from that copy. No lock is needed, and recovery no longer depends on the original.
- On the first edit of a larger file, reopen it without write sharing and keep that handle while the document has unsaved changes. If another program already has it open for writing, explain this and offer to stay read-only or work on a copy. Tell the user that others cannot write to the file in the meantime.
- Watch open files, and compare the file evidence below when the window is activated and before a save. If an unedited file changed, offer to reload, or reload automatically if the user chose that. If an edited file changed, keep the edits and ask. Never merge silently.
- Drop cached pages and the line index on reload. A read that fails or comes back short is an error in the view, never zeros or old bytes.

**File evidence.** Record the volume and file ID, length, last write time and hashes of sampled blocks: the first and last 64 KiB, 64 blocks at fixed positions, and every original block that an edit touches. Hash files up to 64 MiB completely. For larger files a match means "no change found", not proof, because a change between samples can be missed. Say so when recovering edits. Some file systems have no stable file ID, so treat it as optional evidence.

## 3. Windows implementation backlog

### M0 — Establish the baseline

- [x] Use Windows 11 x64, stable Rust MSVC, Visual Studio Build Tools and a Windows SDK as the initial development environment. Create the Git repository and a Cargo workspace with `crates/oxied-core` and `crates/oxied-windows`, copy the project files listed in section 2, commit the lockfile and configure Windows CI.
- [x] Set up the live test framework and the virtual machine runner with one suite that starts `ox.exe`, opens a file and closes it. Every later milestone adds its suites.
  *(Done: `common.ps1`, `verify-open.ps1` with 18 checks, `verify-clean.ps1`, `measure.ps1`, `make-fixtures.ps1`. Tabs and status bar are read through `IAccessible`, because the UI Automation client of PowerShell 7 shows nothing inside these controls. `run-vm.ps1` passed in the virtual machine on 27 December 2026, all 18 checks, twice, once after a restart of the machine. `Start-TestVm` in `vm.ps1` turns it on.)*
- [x] Build a native window with a tab strip, menu, editor viewport and status bar. Support opening paths from Explorer, drag and drop and `ox.exe <path>`. Stage the executable as `ox.exe`.
  *(Done, with the first bytes of the file as hex, read on a worker. A file that cannot be opened says why in its tab. Colors follow Windows. Every start opens a window of its own; passing files to a running window belongs to the session in M3.)*
- [x] Add timestamps for launch, first visible content, input, paint, cache activity, indexing and save completion. Keep benchmark data local. Generate disposable fixtures with known byte markers. Mark large ones as sparse files explicitly and keep them out of Git.
  *(Done for what exists: launch, first paint, first content, input, paint and read, written to the file that `OXIED_TIMINGS` names. Cache, indexing and save get theirs with these features. `huge.bin` has 2 TiB and eight markers and takes less than 1 MB on disk.)*
- [x] Run these checks on every change once the workspace exists. *(The tests run in the virtual machine since M4. The pipelines are in `.github` and run once the repository is on GitHub.)*

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --release --locked -p oxied-windows
```

**Exit check.** A clean build opens a file from Explorer as a standard user. The first live suite passes in the virtual machine. Record empty-window launch and memory baselines before adding the document engine.

**Baselines, 27 December 2026** (`measure.ps1`, medians of 20 warm launches, i9-13980HX, Windows build 26300, release build; paint time in a maximized window of 3440 × 1160 pixels):

| Direct2D draws with | Start to empty window | Private memory, empty | With a small file | One full paint, median / 95 % |
|---|---|---|---|---|
| The processor (chosen) | 157 ms | 23 MB | 41 MB | 8.4 / 15.1 ms |
| The graphics card | 230 ms | 91 MB | 91 MB | 2.8 / 3.3 ms |

Only drawing with the processor meets the targets for launch and memory. A full paint is then too slow for 120 Hz (8.3 ms) in a large window. Decide in M1 with real scrolling: move the unchanged rows and paint only the new ones, or change to the graphics card when scrolling starts.

**State of the exit check.** Met on the development PC: a clean build, files opened as a standard user by command line and by simulated drops, and the live suite, which also passes in the virtual machine. Open: "Open with" in Explorer by hand.

### M1 — Read a huge file before indexing it

- [x] Implement a read-only source, cancelable page requests, cache eviction and revision-tagged responses. Run all potentially blocking I/O off the UI thread.
  *(Done: `pages.rs`. Each file has a reading thread of its own, so a silent server holds up nothing else. All files share a cache of 128 MiB. The views name the pages they need now, and pages scrolled past are never read.)*
- [x] Decide how Direct2D draws, see the baselines in M0. Measure scrolling in a maximized window.
  *(Done: the processor draws, into one lasting bitmap. Rows that stay are moved on screen and only the others are painted. See the measurements below.)*
- [x] Draw offsets, hexadecimal bytes and a character gutter. Add configurable row width and grouping. Support absolute decimal and hexadecimal offsets, signed relative jumps and end-relative jumps.
  *(Done: `jump.rs`, and Ctrl+G. Rows of 8, 16, 24 or 32 bytes, in groups of 1, 2, 4 or 8.)*
- [x] Add a plain-text viewport with horizontal scrolling, optional wrapping and incremental line indexing. Lay out a bounded segment of an exceptionally long line. Show byte offset when the line number is still unknown.
  *(Done: `rows.rs` and `lines.rs`. Rows end after 4,096 columns when lines do not wrap. The start of a line is looked for in 64 KiB at most; in a longer line, rows start anywhere. Lines are counted at about 1 GB a second, at low priority, and one number is kept per MiB.)*
- [x] Add a text/hex toggle and split view. Suggest hex for likely binary data, with manual override. Show file length, offset, selection size and indexing progress.
  *(Done: F7, F8 and F9. Both views share the caret and the selection, and scroll together unless that is turned off. The line between them cannot be moved yet; the hex view gets the width it needs.)*
- [x] Support UTF-8, UTF-16 LE, UTF-16 BE and Windows-1252 in M1 to M3, the set that Ferrum's viewer already detects. All other encodings arrive in M4.
  *(Done: `encoding.rs`. The encoding is recognized, or chosen from the menu.)*
- [x] Give the viewport a UI Automation provider: the text pattern for text view, and offset, byte value and character for hex view. Expose only the visible range and the selection, so a screen reader cannot trigger a full scan. Design this with the viewport, because it is hard to add later.
  *(Done: `uia.rs`. A byte takes the place of a character and reads as `41 A`; the first of a row has the offset before it.)*

**Exit check.** In a sparse 2 TiB fixture, jump directly to markers around 4 GiB, 1 TiB and the last byte. Verify the values in both views before the scan completes. Repeat with a single-line text fixture larger than the cache. Narrator reads the current line and the current byte. Record the measurements in section 5.

**Measured, 27 December 2026** (`measure.ps1` and `measure-views.ps1`, same PC as in M0, release build, a view of 3440 × 1160 pixels, files in the cache of Windows):

| Measurement | Median | 95 % | Target |
|---|---|---|---|
| Start to empty window | 92 ms | 100 ms | 200 ms |
| Start to the text of a small file | 110 ms | 123 ms | |
| Private memory with a small file | 17 MB | 17 MB | 50 MiB |
| One paint while scrolling text / hex | 2.9 / 2.9 ms | 3.8 / 4.0 ms | 8.3 ms |
| Paints a second while the wheel never rests, text / hex | 117 / 118 | | 120 |
| Random jump in 200 MiB, until painted | 6.3 ms | 10.3 ms | 20 ms |

The program itself waits 7 ms between two pictures; what the display shows was not recorded. The graphics card held 120 a second, too, but took about 95 MB more. Characters outside ASCII make DirectWrite load its text layout, which costs about 100 ms once.

**State of the exit check.** The suite `jump` finds all eight markers of the 2 TiB file in both views while lines are still counted, and the right words in a single line of 200 MiB. Suites `open`, `jump` and `views` pass in the virtual machine, 91 checks. They read the current line and byte as a screen reader does. Open: listening to Narrator by hand, a populated file of 100 GB or more, a cold cache, and display scaling other than 100 %.

### M2 — Edit bytes with one undo history

- [x] Implement insert, delete, replace, overwrite and selection anchors. Treat multi-cursor operations as one transaction and apply edits in an order that preserves original offsets.
  *(Done: `pieces.rs` and `document.rs`. The tree never changes; an edit makes a new one that shares nearly all nodes, so undo and other threads keep a revision at almost no cost. Several edits at once are one step in the core; the window has no multiple cursors yet.)*
- [x] Make overwrite the initial hex mode. Show INS or OVR prominently. Require an explicit switch for length-changing edits in binary mode. Keep a pending half-byte distinct from a committed byte.
  *(Done: overwrite mode refuses whatever would change the length. A half byte is shown as `A_` and changes nothing until its second digit.)*
- [x] Make text edits encode only the changed range. Preserve untouched bytes, including malformed sequences. Report encoding failures before committing.
  *(Done: `encode` in `encoding.rs`. Typed text and pasted line breaks take the form that the file uses.)*
- [x] Support undo and redo across view changes, plus a saved revision marker. Keep typed runs together and large pasted content disk-backed.
  *(Done: `added.rs`. More than 8 MiB of added content goes to a private file. That is written on the thread of the window, so a very large paste stops it for a moment.)*
- [x] Handle text input in the viewport: dead keys, IME composition shown at the caret, and the candidate window beside it. A composition becomes one undo transaction when it is committed and changes no bytes before that. Report caret and selection changes to UI Automation.
  *(Done: `ime.rs`, tried with the Korean input method of Windows and with dead keys.)*
- [x] Apply the rules in section 2 for files that other programs change.
  *(Done: `source.rs`. A copy up to 64 MiB, a lock above, and a question when another program is writing. Every read from the shared file checks its length and time. The active file is looked at once a second while the window is in front. The limit of 64 MiB cannot be changed yet. Evidence is volume and file ID, length and time; the hashes of sampled blocks come with M3, so a program that changes bytes and puts the old time back is not noticed.)*

**Exit check.** Compare random edit sequences with a simple byte-vector reference on small files. On a large fixture, insert at the start, overwrite near the end, switch views and undo to byte-identical content. Check each boundary around a cache page. Enter Japanese text through an IME and undo it in one step. Change, truncate and replace an open file from another program, before and after the first edit, and confirm that no view, undo or save mixes old and new bytes.

**Measured, 27 December 2026** (same PC and view as in M1): a character typed into the single line of 200 MiB, with both views shown, is painted after 9.3 ms (median) and 11.7 ms (95 %). Scrolling, jumps, start time and memory are as in M1 or better.

**State of the exit check.** Unit tests compare 12,000 random edits, undos and redos with plain bytes, and line numbers after edits with a new count. They edit at both sides of page edges. The suite `edit` inserts at the start of the 2 TiB file, overwrites near its end, changes views and undoes it. The suite `change` has files changed, shortened, replaced and deleted by another program, before and after the first edit. The suite `input` composes Korean text and undoes it in one step. Open: the same with the Japanese input method, which needs a language feature that the virtual machine does not have; and saving, which does not exist before M3.

### M3 — Make unsaved work durable

- [x] Restore tab order, active tab, source identity, view mode, cursor, selection, scroll position, encoding and modified content. Support untitled tabs, unsaved edits to existing files and reopened tabs after normal exit. Name untitled tabs `new 1`, `new 2` and so on.
  *(Done: `session.rs`, `recovery.rs`, `keep.rs`. A second start hands its files to the first window.)*
- [x] Restore content and the unsaved state, but not undo history. After a restart, undo starts empty and "revert to saved" remains available while the original is unchanged. State this in the documentation. Restoring undo can follow 1.0.
  *(Done. Ctrl+R gives the saved file. The README says that undo starts anew.)*
- [x] Record all untitled content and only the changes for file-backed documents. Journal numbered transactions with checksums and commit markers. Persist referenced edit data before its commit marker. Periodically checkpoint and compact without removing the last valid recovery point.
  *(Done. A file up to 64 MiB is kept as a copy beside its journal; of a larger one only the changes are kept. Every record has an XXH64 checksum that depends on its place. A new journal gets its name only when it is complete, and the old one goes after that.)*
- [x] Flush pending recovery data before normal exit. If persistence fails, keep the document open and offer Save As. On crash recovery, replay only complete durable records and disclose an incomplete tail. Make the flush interval measurable and configurable.
  *(Done. `keep_after_ms` in `ox.ini`, 1000 at first; `OXIED_TIMINGS` logs every write to the journal.)*
- [x] Use private per-user storage: settings in `%APPDATA%\Oxied\ox.ini`, or beside `ox.exe` for portable use, and recovery data in `%LOCALAPPDATA%\Oxied`. Provide a recovery location, size report, explicit discard and a no-session option for sensitive files. Never silently purge dirty tabs to reclaim space.
  *(Done. File > Kept Data shows place and size, closing a tab discards its changes after a question, and `--no-session` or File > Keep Tabs and Changes switch it off. Journals that cannot be read are put aside, never deleted. The data is not encrypted.)*
- [x] Record the file evidence defined in section 2. M2 has the ID, length and time; add the hashes of sampled blocks. If the source has changed, been replaced or disappeared, preserve the journal separately. Offer to locate the matching original or export a patch. An edit journal alone cannot reconstruct missing original bytes.
  *(Done: File > Locate Original and Export Changes. The export is a text for people; nothing reads it back yet.)*

| Save action | Implementation | Safety condition |
|---|---|---|
| Save / Save As | Stream the current revision to a sibling temporary file, flush, verify and replace using native facilities | Check free space, source changes and metadata policy. Keep the original until replacement succeeds |
| Apply fixed-size patch | Explicit advanced command for same-length edits. Persist original and replacement bytes and target identity before writing | Require exclusive access, revalidate old bytes, flush writes, verify affected ranges and then mark committed |
| Export range or patch | Stream a selection or a change set to a separate file | Preserve the source and document revision |

Direct patching can leave a partly updated file after interruption. At restart, inspect each range against its recorded old and new bytes before offering rollback or completion. Stop on any unknown content. Disable patching when safe access cannot be established. Never silently switch to it after a failed normal save.

After a save, rebase piece references and recovery records on the new source. Preserve bytes needed by undo before releasing old storage. If newer edits arrived during saving, keep the newer revision marked dirty.

**Exit check.** Terminate the process during journal append, checkpoint, replacement and every patch stage. Repeat the journal, save and patch cases with the virtual machine switched off hard. Simulate disk full, access denied and external modification. Recover complete committed work, report unresolved conflicts and verify that normal exit restores an untitled tab exactly.

**Measured, 27 December 2026** (`measure-save.ps1`, same PC as before): a file of 2 KB is saved in 10 ms, one of 1 GB in 1.1 s (median of 5, worst 3.1 s), both with reading it back. Writing changes to the journal takes 4 ms (median) while somebody types. Taking turns, M2 and M3 both need 80 ms to the first window. Typing, scrolling and memory are as before.

**State of the exit check.** Ten live suites pass in the virtual machine, 270 checks.

- **Ended process.** The suite `crash` ends the program at 14 points of journal, checkpoint, save and patch. All complete work was there afterwards. A half-written patch was finished or taken back, as the user chose.
- **Loss of power.** `run-power.ps1` brings nine programs to such points, lets a tenth one type, and switches the machine off hard. In four of four runs everything was there. Of the typing the last 0.1 to 0.6 s were missing, and 0.9 s after an ended process.
- **Refusals.** The suite `save` has read-only, locked and forbidden files, hard links, a file changed by another program and a disk that is too small. The suites `session` and `external` change, replace, move and delete files while Oxied is not running, and damage its journal and its copy of a file.
- **Normal exit.** The suite `session` compares an untitled tab before and after it.

Open: a disk that fills up while it is written to (only too little space before a save, and a journal that cannot be written, were tried), network drives and other file systems than NTFS, and a disk that lies about having written something. A virtual machine cannot show the last one.

### M4 — Preserve encodings and line endings

Expose two separate actions. **Reopen with encoding** changes the interpretation of existing bytes. **Convert to encoding** rewrites content as an undoable transaction after a preview. Neither action silently saves the file. The [Notepad++ Encoding menu](docs/reference/notepad-plus-plus-encoding-menu.png) is the reference: its upper part reinterprets, its "Convert to" part converts.

| Menu group | Required behavior |
|---|---|
| Unicode | UTF-8, UTF-8-BOM, UTF-16 BE BOM and UTF-16 LE BOM, with a mark at the current one. Also handle BOM-less UTF-16, which the reference menu lacks |
| ANSI | Show the actual code page alongside the label, such as `ANSI (Windows-1252)`. Remember the concrete encoding per document across platforms |
| Character sets | Arabic, Baltic, Celtic, Cyrillic, Central European, Chinese, Eastern European, Greek, Hebrew, Japanese, Korean, North European, Thai, Turkish, Western European and Vietnamese. These are the 16 groups of the reference menu, in its order |
| Convert to | ANSI, UTF-8, UTF-8-BOM, UTF-16 BE BOM and UTF-16 LE BOM as in the reference, plus "Other…" for any encoding that Oxied can write |
| Line endings | Detect CRLF, LF, CR and mixed files. Preserve existing endings by default. Allow explicit conversion and a final-newline policy |

The screenshot does not show what is inside the 16 groups. This is the content. *(Checked against the installed Notepad++. It has the same sets and calls some of them differently, such as `OEM-US` for OEM 437. GB18030 and EUC-JP are additions, as are the numbers of the code pages in the names.)*

| Group | Encodings |
|---|---|
| Arabic | ISO 8859-6, OEM 720, Windows-1256 |
| Baltic | ISO 8859-4, ISO 8859-13, OEM 775, Windows-1257 |
| Celtic | ISO 8859-14 |
| Cyrillic | ISO 8859-5, KOI8-R, KOI8-U, Macintosh Cyrillic, OEM 855, OEM 866, Windows-1251 |
| Central European | OEM 852, Windows-1250 |
| Chinese | Big5, GB2312/GBK, GB18030 |
| Eastern European | ISO 8859-2 |
| Greek | ISO 8859-7, OEM 737, OEM 869, Windows-1253 |
| Hebrew | ISO 8859-8, OEM 862, Windows-1255 |
| Japanese | Shift_JIS, EUC-JP |
| Korean | EUC-KR, Windows-949 |
| North European | OEM 861, OEM 865 |
| Thai | TIS-620/Windows-874 |
| Turkish | ISO 8859-3, ISO 8859-9, OEM 857, Windows-1254 |
| Western European | ISO 8859-1, ISO 8859-15, OEM 437, OEM 850, OEM 858, OEM 860, OEM 863, Windows-1252 |
| Vietnamese | Windows-1258 |

- [x] Do not use `GetACP` for the ANSI entry. The manifest taken from Ferrum Navigator sets the process code page to UTF-8, so `GetACP` returns 65001 and "ANSI" would mean UTF-8. Ask for the system locale's ANSI code page instead, and let the user choose one if that is UTF-8 as well.
  *(Done: `GetLocaleInfoEx`. The settings window, or `ansi=` in `ox.ini`, choose another. If the system names none that fits, it is Windows-1252.)*
- [x] Evaluate `encoding_rs` first. It follows the web standard: it lacks most OEM code pages, treats ISO 8859-1 as Windows-1252 and ISO 8859-9 as Windows-1254, and does not encode UTF-16. Fill the gaps with small own tables for single-byte encodings. Its license includes BSD-3-Clause, which Ferrum's `deny.toml` does not allow yet.
  *(Done. It has the seven encodings with pairs of bytes; the 41 single-byte ones are own tables in `codepages.rs`. A test compares 27 of them with Windows.)*
- [x] Build a codec registry with canonical names, aliases, code-page IDs and read/write capabilities. Inventory gaps before choosing Rust libraries. Include fixtures for Windows-1251/1252, ISO-8859-14, Shift_JIS, GB18030, Big5 and EUC-KR. Verify the actual supported variants.
  *(Done: `encoding.rs`. All 51 can be read and written, so there is no separate mark for that. The test for each goes through all bytes and pairs. Big5 has the additions of Hong Kong, but four of its pairs, which stand for two characters each, show as unknown.)*
- [x] Prefer BOM evidence, then validated UTF-8 and user choice. Label uncertain guesses. Preserve invalid bytes visibly. Block silent character substitution and preview unrepresentable characters with offsets.
  *(Done. The status bar adds "(guess)". The preview lists the first ten characters, and nothing is converted as long as there is one.)*
- [x] Test conversions across page boundaries, BOM-only files, combining marks, emoji, right-to-left text and mixed line endings. Count scratch-space needs before a whole-document conversion.
  *(Done: `convert.rs`. The space is counted twice when changes are kept for a crash.)*

**Exit check.** For every supported encoding, an unedited round trip preserves every byte. Editing one valid word leaves unrelated malformed bytes and line endings untouched. Conversion and undo restore the original byte stream.

**Measured in the virtual machine, 27 December 2026.** For 112 MB of text, the look before a conversion takes 0.6 s and the conversion to UTF-16 0.7 s. Lines and their endings are counted at 647 MB a second; M3, which did not tell the endings, made 539 there. The first window comes 6 ms later than in M3 (81 and 75 ms), but the same program measured against itself differs by 7 ms. Separate runs differ by half, so `measure-against` starts two builds in turns.

**State of the exit check.** Eleven live suites pass in the virtual machine, 309 checks, with 113 unit tests.

- **Unedited and edited.** For each of the 51 encodings a unit test reads a file with every byte, mixed line endings and malformed parts, types one letter at the edge of two pages, and compares all bytes, also after undo.
- **Conversion.** For each encoding another test converts to UTF-16, to UTF-8 and back, then the line endings, and undoes it all. The suite `encoding` does this in the window, with the saved bytes, a refused and a stopped conversion, and a restart.

Open: how the East Asian fonts look in columns, UTF-16 without a byte-order mark in scripts other than Latin (it is not recognized, but can be chosen), and a disk that fills up during a conversion.

### M5 — Complete the text editing workflow

Use the [Notepad++ Edit menu](docs/reference/notepad-plus-plus-edit-menu.png) as the coverage checklist. Every entry visible in it is covered below, with the same shortcuts. The screenshot does not show the submenus, so their operations are proposed defaults. It also ends at a separator, so check an installed Notepad++ for entries below Clipboard History, such as read-only commands. *(Checked: its submenus are taken over, with these additions of Oxied: decimals and length as orders for sorting, a column and encoded bytes under Paste Special.)* Keep commands available from native menus and configurable shortcuts. *(Done: `app/menu.rs` has both. Shortcuts are `key.<name>=` lines in `ox.ini`.)*

| Command group | Windows behavior to implement |
|---|---|
| Undo / Redo | Ctrl+Z or Alt+Backspace, Ctrl+Y or Ctrl+Shift+Z |
| Clipboard and deletion | Cut, copy, paste, delete and Select All. Support Ctrl+X/C/V/A and Delete |
| Begin/End Select | Ctrl+Shift+B sets or completes the selection. Alt+Shift+B does the same for a rectangle |
| Insert / Copy to Clipboard | Insert date, time or character. Copy filename, full path, containing directory or selection |
| Indent / Convert Case | Indent, outdent, upper, lower, title, sentence and invert case |
| Line Operations | Duplicate, move, delete, join, split, sort, reverse and deduplicate selected lines |
| Comment / Uncomment | Toggle line or block comments only for supported file formats |
| Auto-Completion | Optional local word completion from a bounded set of document words |
| EOL Conversion / Blank Operations | Convert endings, trim spaces, remove empty lines and convert tabs or spaces with a configurable tab width |
| Paste Special / On Selection | Paste plain text, column data or encoded bytes. Open selected paths or links on explicit request and search within the selection |
| Multi-select | Add next or all matches. Both are submenus: ignore case and whole word, match case, whole word, or both. Also undo the last added selection, skip current and advance. Keep an undo action for selection changes separate from text undo |
| Column Mode / Column Editor | Rectangular selection by keyboard or mouse. Alt+C inserts fixed text or numbered sequences with start, step, base and padding. The Column Mode entry explains the keyboard and mouse gestures |
| Read-only | Lock a tab against edits without changing the file, and show it in the status bar |
| Character Panel / Clipboard History | Show characters and code values. Keep a bounded, session-only history of copies made in Oxied, with clear and disable controls |

**Menu bar.** File, Edit, Text, Selection, Search, View, Encoding, Language, Settings, Window and Help. The Edit menu of Notepad++ is three menus here: Edit has undo, the clipboard, inserting and Read-Only; Text has the changes to lines, letters, comments and blanks; Selection has rectangles, several selections and On Selection. Language only selects highlighting. Since M6 there is also Tools, for bytes: values, filling, inserting files, comparing and checksums. Leave out the entries of the reference's Tools, Macro, Run and Plugins from the reference, in line with the scope boundary.

- [x] Add find next/previous, find all, wrap, match case, whole word, escaped sequences, regular expressions, replace, replace all, go to line and bookmarks. Support selection, current document and open tabs.
  *(Done: `find.rs` and `app/search.rs`, one dialog for all of it. F3 in the dialog works, too.)*
- [x] Use streaming literal searches across page boundaries. For regex patterns requiring unbounded context, provide a documented bounded mode or reject unsupported patterns before execution. Never report incomplete results as complete.
  *(Done with the crate `regex`, which has no look-around and no references back. A match is at most 64 KB long. The program says so for expressions that could match more, and a longer match at some place stops the search with its offset.)*
- [x] Stream large result sets and cap live highlights. Keep Select All as a range. Preview match counts for bulk changes, allow cancellation and commit one undoable revision. Offer export when a selection exceeds the clipboard limit.
  *(Done. The list has the first 100,000 matches and counts the rest, up to 20,000 are selected at once, and only those on screen are highlighted. Replacing works out the new revision on a thread and asks with the number; the answer makes it one step. The clipboard takes 64 MB. Sorting and other work on all lines at once stops at 512 MB and says so.)*
- [ ] Test IME composition, dead keys, proportional fallback glyphs, tab stops, Unicode case expansion and rectangular edits across short lines. Ensure focused dialog fields receive their own shortcuts.
  *(Done, except for how proportional fallback glyphs look in a rectangle, which is open: columns are counted by the width class of a character. Composition and dead keys are in `input` since M2. A letter whose other case the encoding lacks stays, and the status bar says how many.)*

**Exit check.** Reproduce each row of the table with keyboard-only tests. Apply a rectangular numbered insert, edit repeated matches, undo and compare the resulting bytes. Find a match that starts in one page and ends in the next.

**Measured in the virtual machine, 28 December 2026.** In 252 MB of text with 4.2 million matches, counting them takes 0.4 s, and replacing them all 1.6 s until the question, with 26 MB of memory in use afterwards. The first window comes 4 ms later than in M4 (118 and 114 ms, 90 starts each in turns), which is less than the spread of the runs.

**State of the exit check.** Fourteen live suites pass in the virtual machine, 427 checks, with 144 unit tests.

- **Rows of the table.** The suite `text` does each with the keyboard only, through shortcuts or by walking the menu, compares all of the text and undoes it. It also changes a shortcut in `ox.ini`.
- **Rectangle and repeated matches.** `column` fills five lines, one empty and one short, with numbers from 8, edits three repeated words at once, and compares the saved bytes after each and after undo.
- **Pages.** `search` finds matches over the edges of pages and of the parts that are read, and stops a search in a file of 2 TiB. Unit tests move a match over every edge in three encodings.

Open: opening a real web link was not tested, as that starts a browser; only that other links are refused. The sound of the new dialogs in Narrator, fallback glyphs in rectangles and a real Japanese input method are for the check by hand.

**After M5: tabs and themes.** Asked for on 28 December 2026.

- [x] Give a tab the menu of Notepad++ without its entries for opening elsewhere, the recycle bin, printing, read-only, moving the document and tab colors. It closes, closes several, pins, saves, renames, reloads and copies names.
  *(Done: `app/strip.rs`. Every entry is in the menu bar, too. Pinned tabs come first, and closing several always spares them. Renaming changes the file on the disk, never replaces another one, and works with unsaved changes. A tab without a file gets a name that lasts.)*
- [x] Move tabs with the mouse, and with Ctrl+Shift+Page Up and Page Down. The session keeps the order.
- [x] Show dialogs, messages and panels in the light or dark theme, also when it changes while they are open.
  *(Done: `skin.rs` from Ferrum, and `message.rs` in place of the message boxes of Windows. Only the message that the program cannot start is still one of Windows. A contrast theme leaves everything to Windows; that was not looked at again.)*

The suites `tabs` and `look` test this; `look` also takes a picture of each window in both themes. With them all 16 suites pass in the virtual machine, 481 checks, and 149 unit tests.

### M6 — Complete the hex workflow

- [x] Support typed hex pairs, character-gutter editing, formatted hex copy/paste, raw byte import/export, fill patterns, bookmark labels and named ranges. Show offset and selection length in decimal and hex.
  *(Done. Tab or a click goes to the characters. Bytes are copied as hex, array, dump or Base64, and hex and dumps are read back, also those of `hexdump -C`. Import and export are Tools > Insert File and File > Save Selection As. A fill makes at most 64 GiB. Names are kept in the session, not in the file, and move with edits.)*
- [x] Search byte sequences with wildcards, such as `48 8B ?? 00`, and encoded text. Support forward, backward, selection-only and cancellable find-all searches.
  *(Done: a fourth mode of the search dialog. `?` is any digit, and `"text"`, `LE"text"` and `BE"text"` are bytes in UTF-8 and UTF-16. In overwrite mode, only as many bytes can replace a match.)*
- [x] Interpret the cursor bytes as signed and unsigned 8/16/32/64-bit integers, 32/64-bit floats and encoded characters. Allow little- and big-endian interpretation without modifying bytes. Show incomplete values at EOF.
  *(Done: `inspect.rs`, and a panel with F11.)*
- [x] Compare two files by byte offset, navigate differing ranges and stream a selected range to disk. Add progress and cancellation for checksums and hashes. Label file offsets separately from memory addresses.
  *(Done: `compare.rs`, `sums.rs` and `app/tools.rs`. Tabs are compared with their unsaved changes. It goes by offset only, so everything after an inserted byte differs. The first 100,000 ranges are listed and the rest counted. Oxied shows no memory addresses; places are called file offsets.)*

**Exit check.** With a 2 TiB fixture, search across a page boundary, inspect a known value in both byte orders, export a range and patch four bytes near EOF. Trace actual file writes to verify the patch path avoids a full rewrite. Verify neighboring bytes and the recovery journal.

**State of the exit check.** Done in the virtual machine on 28 December 2026 by the suite `hex`, with a sparse file of 2 TiB.

- **Search and values.** A pattern with open places is found over the edge of a page at 1 TiB, forward and backward. The value at the end of the file is right in both byte orders.
- **Export.** Two million bytes around that edge are written out and compared.
- **Patch.** Changing four bytes near the end made the process write 1,034 bytes in all, by the counters of Windows, with the journal and the session. The neighbors and the length stayed.
- **Journal.** The program was ended between two places of a patch. It asks at the next start, puts the old bytes back and keeps the edit in the tab.

All 18 suites pass in the virtual machine, 537 checks, with 163 unit tests and the package.

### M7 — Polish and release on Windows

- [x] Detect INI, TOML, `.editorconfig`, `.gitignore`, JSON, YAML, XML, Markdown, PowerShell and shell scripts from filenames or user choice. Highlight incrementally with restart checkpoints. If a pathological line exceeds the work budget, keep plain text usable.
  *(Done: `syntax.rs` goes through a line, `highlight.rs` through the file, on a thread of its own with a checkpoint every 32 KB. After an edit it goes on from the checkpoint before it. Text is shown first and gets its colors when they are there. Above 64 MB the colors are a guess from the lines nearby. Lines of more than 32 KB stay plain: one of 10 MB can be edited as before, and the line after it has colors.)*
- [x] Ship Light, Dark and Follow System. Use the two themes of Ferrum Navigator 1.2.0 with the values below. With a Windows contrast theme, use only system colors, as Ferrum does. Give the caret, selection, search matches, edited bytes and invalid bytes distinct cues beyond color.
  *(Done: Settings > Theme. Edited bytes have a line below them, invalid ones a box, matches a frame. A contrast theme was switched on and off while the program ran: the views use only colors of Windows, and so do the dialogs.)*

  | Role in Oxied | Light | Dark | Name in Ferrum's `tuning.rs` |
  |---|---|---|---|
  | Editor background | `#ECECEC` | `#141718` | `ground` |
  | Text and caret | `#000000` | `#FFFFFF` | `text` |
  | Offsets, line numbers, control characters | `#5C5C5C` | `#909090` | `hidden` |
  | Selection background, with black text | `#00AAAA` | `#008383` | `cursor`, `cursor_text` |
  | Menu, tabs and status bar | `#DADADA` | `#2A2F31` | `bar` |
  | Text on those bars | `#000000` | `#D8DCDE` | `bar_text` |
  | Frames and separators | `#B0B0B0` | `#505258` | `line` |
  | Search match background, with black text | `#EDD400` | `#EDD400` | dark `marked`, new use |
  | Edited bytes: underline, not text color | `#C24E00` | `#FFA640` | `warning`, new use |
  | Invalid bytes: box around the byte | `#B80000` | `#FF7070` | `danger`, new use |

  **Colors for languages.** Those that GitHub publishes for its two themes. They are in `theme.rs`, where a unit test holds each to a contrast of 4.5 or more on the grounds above. Atom's One Light was the other candidate, but five of its six main colors are below that on `#ECECEC`, comments at 2.2.

  | Role | Light | Dark |
  |---|---|---|
  | Comment | `#59636E` | `#9198A1` |
  | Keyword | `#CF222E` | `#FF7B72` |
  | String | `#0A3069` | `#A5D6FF` |
  | Number, constant, attribute | `#0550AE` | `#79C0FF` |
  | Function, section | `#6639BA` | `#D2A8FF` |
  | Tag | `#116329` | `#7EE787` |
  | Variable, key | `#953800` | `#FFA657` |
  | Heading | `#0550AE` | `#79C0FF`, as GitHub's `#1F6FEB` has only 3.9 |
  | Error | `#82071E` | `#F85149` |

- [x] Keep the layout compact. Show tabs and dirty indicators above the editor. Put offset, line/column, selection length, encoding, EOL and insert/overwrite state in the status bar. Allow changing encoding and view mode from there.
  *(Done: A click on the encoding or the view opens its menu, one on the place asks where to go, and one on INS or OVR changes that.)*
- [ ] Repeat the accessibility and input checks from M1 and M2 as a full regression pass. Test per-monitor DPI, Narrator, high contrast, Explorer integration, multiple files on launch and portable startup. Make file associations opt-in. Keep local recovery paths visible to users of portable builds.
  *(Done but for Narrator, a real input method and several displays. The suite `access` reads the views and the names of all fields through UI Automation, as Narrator does. The suite `dpi` changes the scaling to 125 % and 150 % while the program runs. "Open with" is an entry in Settings that is off at first and can be taken back without a trace; no file type is taken over. Ctrl+Left and Ctrl+Right were missing and go from word to word now. The README says where recovery data is and what to do with it.)*
- [ ] Package a release ZIP with `ox.exe`, licenses, third-party notices, shortcut reference, recovery instructions, limitations and checksums. Follow Ferrum's signing decision unless a certificate becomes available: ship 1.0 unsigned, with a build attestation, and explain in the README the SmartScreen warning, how to compare the checksum, and that Smart App Control may block the program. Repeat the release scenario on a second Windows machine.
  *(The ZIP is made, and starts in a Windows without developer tools. Open: the attestation needs a first run on GitHub, and the scenario a second machine.)*

**Exit check.** Pass sections 5 and 6. Document measured results and deviations. Resolve known data-loss defects before publishing.

**State of the exit check.** Section 6 passes in the virtual machine, as the suite `scenario`. Section 5 was measured there on 28 December 2026, on an i9-13980HX, at 60 Hz and without a graphics card, with a window of 3038 x 979 pixels. Real data was a file of 24 GB without holes, as the disk has no room for more, dropped from the cache of Windows before; the PC below can still have parts of it.

| Measurement | Target | Result | |
|---|---|---|---|
| Warm launch, 20 times | median 200 ms | 98 ms empty, 197 ms to the bytes of a file | met, just so with a file |
| First bytes in an open window, 24 GB | median 100 ms | 28 ms, 96 ms at worst | met; 100 GB and 1 TB not tried |
| Random jump, 200 offsets in 24 GB | 95 % under 20 ms | 83 ms median, 150 ms at 95 % | **missed** in the machine |
| Typing while another tab searches 24 GB | 95 % under 33 ms | 5 ms median, 29 ms at 95 % | met |
| Scrolling for 30 s | 120 Hz | 39 paints a second, a third of them longer than 8.3 ms | **cannot be judged** there |
| Private memory | 50 MB idle, cache 128 MB | 12 MB with a small file, 37 MB with ten tabs, 99 to 132 MB after going through large files | met |
| Recovery | 2 s | the suites `session` and `crash` | met |

- **Jumps and scrolling.** The time is in painting, not in reading: a page is read in 0.6 ms. The machine paints without a graphics card. On the development PC the same jump took 6 ms, 10 ms at 95 % (M3), and scrolling reached 117 paints a second. The machine gave the same numbers in M4, so M7 made nothing slower. The targets have to be measured again on a PC with a display of 120 Hz.
- **Known loss of data:** none.
- **Before 1.0:** the scenario on a second Windows machine, Narrator, a real input method, two displays with different scaling, the speed on a real display, and a first run of the workflows on GitHub.

All 22 suites pass in the virtual machine, 641 checks, with 177 unit tests and the package.

### Settings and portable use — 1.0.0

- [x] Show the full path over a tab, or the name when it has no file yet.
- [x] Make the clipboard history easy to find: beside Paste, and with Ctrl+Shift+H.
- [x] Move the settings from the menus into a window. The Settings menu has only this window and the way to `ox.ini`.
- [x] Move the fixed values of the code into `ox.ini`. `tuning.rs` has all numbers in one table with usual value, limits and explanation, and the file gets a line for each that is commented out. Colors, font, and names of files per language are there, too. They count from the next start.
  *(Not in there, because a change would make files unreadable or break the program: the format of the journals and its checksums, the size of a page in the cache, the tables of the character sets, and the measures of dialogs.)*
- [x] Portable use: `ox.ini` beside `ox.exe` takes the data along, into `data` beside it. A box in the settings switches it. Changes that are not saved move at the next start, before anything reads them; if that fails, the old folder is used and the user is told. Two programs with different folders do not take each other's files.

- [x] Arrange `ox.ini` in sections. `ini.rs` has the order; a key counts wherever it is. A file without sections is sorted at the next write, and values, comments and unknown lines of the user stay.
- [x] Choose the font from a list of installed fonts with characters of one width, as DirectWrite says. It changes at once.
- [x] Icons on tabs as in Ferrum Navigator: none, by type (its part of the font Phosphor Fill, and its kinds of files), or those of Windows. The last ones are looked up by a thread of their own.

1.0.1 opens maximized (`window_maximized` in `ox.ini`), and the O of its icon is orange like rust.

With 1.2.0:

- [x] Colors for Batch, JavaScript, Lua, Python, SQL and TypeScript, and their comments in the comment commands. Values in f-strings and templates are told from the text around them.

With 1.3.0:

- [x] Format: JSON and XML by Oxied itself, without a new library, where only blanks may change; eleven other languages by dprint, which is not part of the package. It gets the text as its input and a made-up name, and never the settings in the folder of a file. Its plugins run in its sandbox, with fixed versions and checksums in `dprint.json`.

All 24 suites pass in the virtual machine with these, 723 checks, with 214 unit tests and the package. The speed was not measured again.

## 4. Native macOS release — M8

Develop on a Mac with the Apple toolchain once the Windows behavior is stable. Build the AppKit frontend in Rust. Reuse the engine, command identifiers, tests, theme roles and fixture generator.

- [ ] Implement native windows, tabs, menus, Finder Open With, drag and drop, pasteboard access, text input and VoiceOver. Use Command-key conventions and preserve remappable actions.
- [ ] Implement the viewport with Core Text and native drawing. Test Retina scaling, trackpad scrolling, dead keys, marked text and input methods.
- [ ] Implement macOS file identity, lock, replacement, recovery storage and permission handling. Disable direct patching on sources that fail safety checks.
- [ ] Repeat tests on APFS, removable media and both case-sensitive and case-insensitive volumes. Compare saved bytes across platforms. Sign and notarize the release build.

**Exit check.** Both frontends pass the same edit traces, recovery fixtures and encoding round trips. Each builds independently of the other OS's UI code.

## 5. Performance and correctness gates

These are proposed targets for a modern local NVMe system. Record the machine, OS, display refresh rate, release revision, power mode and cache state. Compare with UltraEdit on identical fixtures where available. Use a sparse file only for address correctness. Use populated files for every timing below, including first visible bytes and random jumps, because unwritten areas of a sparse file return zeros without real disk reads. If 1 TB does not fit on the test machine, use the largest populated file that does and report its size. Record whether the Windows file cache was cold.

| Measurement | Initial target | How to test |
|---|---|---|
| Warm launch | Median under 200 ms | 20 launches to first usable window. Record cold launch separately |
| First visible bytes | Under 100 ms for 100 GB and 200 ms for 1 TB, median | Open from an existing window to first correct painted content, with indexing unfinished |
| Random byte jump | 95th percentile under 20 ms | 200 offsets outside the current cache. Measure request to visible content |
| Input under load | 95th percentile within two display refresh intervals | Type and scroll while another tab searches. Measure visible feedback separately from handler time |
| Scrolling | Sustain 120 Hz on a capable display | Collect presented frame intervals for 30 seconds. Report missed frames and worst stalls |
| Memory | Under 50 MiB idle with a small file. Default shared page-cache cap of 128 MiB | Track private memory, cache, index, temporary storage and undo separately across ten tabs |
| Recovery | No lost edits after successful clean exit. Proposed crash exposure of at most two seconds under normal storage conditions | Force termination before and after each persistence boundary. Record the last durable transaction |

A complete first search or encoding conversion can require reading the whole source. Measure throughput, cancellation delay and UI latency separately. Disk use can grow with changed data, undo history and full rewrites. Estimate required space and offer a choice before starting expensive operations.

## 6. Release acceptance scenario

1. Open a UTF-8 TOML file, a legacy Cyrillic text file, an untitled tab and a 2 TiB test dump. Record the source identities and known marker bytes.
2. Insert a numbered column in the untitled tab. Change one Cyrillic word without changing the encoding. Edit an emoji in TOML and confirm the corresponding UTF-8 bytes in split view.
3. Jump to a known dump marker above 1 TiB, overwrite four bytes, undo from text view, redo from hex view and leave all four tabs unsaved.
4. Exit normally and restart. Confirm tab order, dirty flags, selections, offsets, encodings and content. Undo history is empty, as documented. Check that the source files remain unchanged.
5. Repeat after forced termination following a durable checkpoint. Replace the dump externally in a separate run. Confirm Oxied refuses automatic replay against the wrong source.
6. Save the text changes to copies. Apply the fixed-size edit to a disposable dump with explicit confirmation. Check exact modified ranges against the fixture manifest and verify untouched data. Interrupt a second patch and validate recovery.
7. Run a background search, switch tabs and keep editing. Cancel it, reopen saved files and verify that no stale result can alter a newer revision.

## 7. First development session

Start with M0 and the smallest useful part of M1. Take the project files and window basics from Ferrum Navigator as described in section 2. Build a native Windows window that opens a generated file, paints 16 bytes per row and jumps to an exact 64-bit offset. Record first paint, cache size and read ranges. The first demonstration should show the correct last row of a 2 TiB fixture before any full scan. This tests the design's most important assumption before investing in menus or theme work.
