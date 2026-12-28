OXIED

A text and hex editor for files of any size, for Windows 11 on x64
processors. It shows files as text and hex, edits and saves them, searches in
them and compares them.


VIEWS

Text opens as text, everything else as hex. F7, F8 and F9 choose text, hex or
both side by side, where one caret and selection serve both.

Ctrl+G goes to an offset or a line at once, even in a file of terabytes:

    1234  0x4D2  4D2h     an offset from the start
    +16  -0x10            from the caret
    end  end-16           from the end
    :120                  line 120

A line number needs the lines before it counted, about a gigabyte in a second.
The status bar shows how far that is, and offsets work meanwhile.

A click on the place, the encoding, INS or OVR, or the view in the status bar
changes it.

COLORS

Files in these languages have colors: Batch, EditorConfig, Git Ignore, INI,
JavaScript, JSON, Lua, Markdown, PowerShell, Python, shell scripts, SQL, TOML,
TypeScript, XML and YAML. The name of the file chooses the language, and the
Language menu another one. In a large file the colors can come a moment after
the text. Above 64 MB they are a guess from the lines near the ones you see,
and lines of more than 32 KB have none.

What is not saved yet has a line below it, bytes that are no characters have a
box, and matches of a search have a frame.

The settings choose a light or a dark theme, or what Windows has. With a
contrast theme all colors are those of Windows.

EDITING

A file is not touched before you save it.

The hex view starts in overwrite mode (OVR in the status bar): two digits
replace a byte and the length stays. Press Insert for insert mode (INS), in
which bytes can be put in and taken out. The text view starts in insert mode.
Ctrl+Z takes back edits of both views, in the order they were made.

Tab or a click goes to the characters on the right of the hex view. What you
type there is written in the encoding of the tab. Tab goes back.

Before the first edit, a file of up to 64 MB is copied to a private file in
the data folder (see SETTINGS), which is gone when the changes are. A larger file is
not copied; instead other programs cannot write to it while it is open
here. If one is writing to it already, the program offers to copy it.

When another program changes an open file, the program offers to read it
again. Until then it shows nothing of the new content.

TEXT COMMANDS

The Text menu has commands for whole lines, letters, blanks and comments. They
work on what is selected. With nothing selected, sorting, removing lines and
the blank operations take the whole file, the others the line of the caret;
joining then takes the next line, too, and changing case needs a selection.
Sorting takes up to 512 MB at once. Tab with several lines selected indents
them, Shift+Tab takes that back.

A comment has the signs of the language that is chosen in the Language menu;
the name of the file chooses it at first. JSON and plain text have none.
Ctrl+Enter completes a word from others near the caret.

Read-Only locks one tab. It does not change the file.

FORMATTING

Text > Format or Alt+Shift+F lays out the selection, or the whole text if
nothing is selected, by the rules of the language in the Language menu. Ctrl+Z
takes it back at once. If something is wrong with the text, nothing changes,
and the status bar tells where.

Oxied does this itself for JSON and XML and only changes blanks between their
parts. Indents are those of the settings. Comments stay, and so does XML with
text beside its tags. Lists of plain values stay on one line if they fit. HTML
is refused, because there blanks can be seen. Minify JSON puts JSON on one line,
without its comments.

For EditorConfig, INI, JavaScript, Lua, Markdown, Python, shell scripts, SQL,
TOML, TypeScript and YAML it needs dprint, a free program that Oxied does not
bring: https://dprint.dev. Install it, or put dprint.exe beside ox.exe. The
first time, dprint downloads its plugins, which can take a minute; after that it
needs no network. Which plugins and which rules it uses is in dprint.json beside
ox.exe. Settings in the folder of your file are never used. A selection has to
be whole lines without an indent. Esc stops it.

The line format_command in ox.ini can name another program. It gets the text
as its input and gives back the new one, both in UTF-8. In that line {name} is a
name like text.py, and {config} is dprint.json.

There is no formatter for Batch, Git Ignore and PowerShell. Format takes up to
64 MB.

What you copy in Oxied is kept until the program ends: up to 30 copies and
16 MB, never in a file. Ctrl+Shift+H or Edit > Clipboard History shows them;
Enter or a double click pastes one. The settings can switch that off, which
forgets them.

COLUMNS AND SEVERAL SELECTIONS

Hold Alt and drag, or hold Alt+Shift and press the arrow keys, to select a
rectangle, also over lines that are shorter. What you type goes into every
row. Alt+C puts in the same text everywhere, or numbers that count up. Paste
Special > As a Column puts copied lines below each other.

Multi-select Next adds the next place with the same text to the selection,
Multi-select All every one, up to 20,000. Ctrl+click adds a caret. Undo the
Latest Added Multi-Select takes only the selection back, Ctrl+Z only edits.
Esc leaves one caret.

SEARCH

Ctrl+F finds and Ctrl+H replaces, in the selection, the document or all open
tabs. Replace All counts first and asks, and Ctrl+Z takes all of it back at
once. A search that was stopped or failed says that it is not complete. The
list shows the first 100,000 matches and counts the rest.

Regular expressions are those of Rust's regex library, without look-around and
references back to a group. ^ and $ are the start and end of a line; $1 or
${name} in the replacement is a part of the match. A match can be up to 64 KB
long. If an expression could match more, the program says so, and a place with
a longer match stops the search with a message.

"Bytes in hex" finds bytes, such as 48 8B ?? 00, where each ? is any digit. In
quotes is text: "abc" stands for its bytes in UTF-8, LE"abc" and BE"abc" for
those in UTF-16. While bytes are overwritten, only as many can replace them.

Ctrl+F2 sets a bookmark, F2 goes to the next one. Ctrl+Shift+F2 gives it a
name, or names the bytes that are selected. Search > List of Bookmarks and
Ranges shows them all.

BYTES

F11 shows the bytes at the caret as numbers and characters, in both byte
orders. Offsets are always places in the file, not addresses in memory.

Edit > Copy Bytes in a Form copies them as hex, as an array for source text,
as a dump or as Base64. Pasting into the digits of the hex view takes such hex
and dumps back.

The Tools menu fills with a pattern, puts in a whole file, and compares two
contents offset by offset: a byte that was put in makes all after it differ.
Alt+Down and Alt+Up go through the differences, in both tabs. The first 100,000
are listed and the rest counted. Checksums are CRC-32, MD5, SHA-1 and SHA-256,
of the selection or of everything. What is not saved counts, too. One of these
runs at a time, and Esc stops it. File > Save Selection As writes a part of a
file to another one.

ENCODINGS AND LINE ENDINGS

The status bar names the encoding and the line endings. "(guess)" means that
the file does not say it: it has no byte-order mark and is not UTF-8. Bytes
that are no characters show as a sign of their own and stay what they are.

The upper part of the Encoding menu reads the same bytes in another way and
changes nothing. "Convert to" writes the content anew in another encoding. It
looks at everything first and asks; Ctrl+Z takes it back, and the file changes
only when you save. If there are characters that the other encoding does not
have, nothing is converted, and you are told what they are and where. Choosing
a conversion again while one is running stops it.

Convert Line Endings makes all of them the same. Otherwise they stay as they
are, also when they are mixed. The settings can have a line break added on
saving to a text that has none at the end.

ANSI is the code page that Windows uses for older programs. If you need
another one, give its number in the settings, such as 1251. A large conversion
needs free space for the new content in the data folder, twice with what is
kept for a crash.

SAVING

Ctrl+S writes the whole content to a new file beside the old one, reads it
again to check it, and only then puts it in the place of the old one, whose
permissions and date of creation it takes over. If anything fails, the old
file is as it was. This needs as much free space as the file is long. When
another program changed the file, or it has several names (hard links), the
program asks first.

File > Write Changes in Place writes only the changed bytes into the file.
That takes a moment even in a very large file, but works only while no bytes
were put in or taken out. The old bytes are kept until it is done. If the
program or the PC stops in the middle, the next start offers to finish it or
to put the old bytes back.

File > Save Selection As writes a part to another file, and File > Export
Changes writes a list of the changes, as text.

TABS

The mouse over a tab shows the full path of its file.

Pull a tab with the mouse to move it, or press Ctrl+Shift+Page Up or Down. A
click with the right button opens its menu. The same commands are in the File,
Edit and Window menus.

Pinned tabs come first. The commands that close several tabs never close
pinned ones, and ask about each tab with changes that are not saved.

Rename gives the file another name on the disk, in its folder. It never
replaces another file. Changes that are not saved stay in the tab. A tab
without a file only gets a name.

TABS AND CHANGES THAT ARE KEPT

You can close the program without saving. The next start opens the same tabs,
with their changes, new tabs too. After a crash or a loss of power about the
last second of typing can be missing.

What does not come back is the undo history: after a start, Ctrl+Z begins
anew. To give up all changes to a file, read it again with Ctrl+R.

IF SOMETHING WENT WRONG

- After a crash, start Oxied again. The tabs come back with their changes.
- If it asks about a file that was written in place only in part, Yes finishes
  that and No puts the old bytes back.
- If a tab says that the file is not the one that was edited, the changes are
  kept, but not put into the wrong file. File > Locate Original finds the
  right one, File > Export Changes writes them to a text file.
- If Oxied does not start any more, copy the folder
  %LOCALAPPDATA%\Oxied\session before you try anything else. The changes are
  in it. If the program is portable, it is data\session beside ox.exe.

Closing a tab without saving discards its changes for good. Otherwise nothing
is thrown away, also when the file was changed, replaced or deleted meanwhile.
If the program needs the old file and cannot find it, the tab says so, and
File > Locate Original looks for it somewhere else.

This is all in the folder session of the data folder, readable for your account and
not encrypted. File > Kept Data shows how much it is. For files that must
leave no traces there, start the program with

    ox.exe --no-session

or switch off "Keep tabs and unsaved changes" in the settings, which counts
from the next start. Then the program asks before changes are lost. While it
runs, it can still have temporary files in the folder edits beside session.

SETTINGS

Settings > Settings has the usual ones in a window. They are in the file
%APPDATA%\Oxied\ox.ini, and the data is in %LOCALAPPDATA%\Oxied.

The font is one of those that are installed and have characters of one width.
Tabs can have an icon by the type of the file, that of Windows, or none.
Icons of Windows may come from other programs, whose parts are then loaded
into Oxied. All of this changes at once.

Settings > All Settings and Shortcuts opens the file. It has a line for every
value that Oxied works with, in sections: Display, Editing, Files, Kept
changes, Clipboard and filling, Search and compare, Highlighting, Input, Light
theme, Dark theme, Languages, Icons and Shortcuts. The sections are only for
reading: a line counts wherever it is. A file without them is sorted when
Oxied writes it the next time; your values and comments stay. Remove the #
before a line and change what is after the =, for example

    cache_mb=512
    dark.ground=#101418
    files.toml=.toml, cargo.lock
    icon.archive=zip 7z pak
    key.duplicate_line=Ctrl+Alt+D

Save it and start Oxied again. The explanation before a number has its limits.
Nothing after the = of a key means no shortcut. To get a usual value back, put
the # before the line again.

PORTABLE

"Portable" in the settings puts ox.ini beside ox.exe. Tabs and changes that
are not saved follow at the next start, into the folder data beside it. Then
all of it goes where the program goes, such as on a USB drive, and nothing
stays on the PC but the entry for "Open with", if you use that. The folder has
to be one that you can write to. Switching it off brings everything back.

An ox.ini that you put beside ox.exe by hand does the same, but leaves changes
that are not saved where they were. A line data_folder= in it names another
folder for the data, counted from that of the program. The data of a portable
program is not encrypted either: whoever has the drive can read it.

START

There is nothing to install. Unpack the ZIP file into a folder of your own,
for example D:\Tools\Oxied, and start ox.exe, or give it files to open:

    ox.exe notes.txt data.bin

Its window opens maximized. window_maximized=0 in ox.ini switches that off.

If the program is running already, they open in its window. You can also drop
files on it. "Show Oxied in Open with" in the settings adds it to that menu of
Explorer for all files. It does not become the program that opens them by itself.

Administrator rights are not needed. To remove the program, switch off "Open
with" in the settings if you used it, and delete that folder, %APPDATA%\Oxied
and %LOCALAPPDATA%\Oxied. The last one has the changes that you did not save.

The program is not signed, so Windows does not know who made it. At the first
start it may say "Windows protected your PC". Check the download first: in
PowerShell, in the folder with the ZIP file,

    (Get-FileHash .\ox-<version>-windows-x64.zip).Hash

must give the same letters and digits as the .sha256 file published beside it;
capital or small letters make no difference. If they differ, do not start the
program and download it again. If they are the same, the file arrived as it
was published, and "More info" and then "Run anyway" start it.

Where Smart App Control is on (Windows Security > App & browser control),
Windows can block programs without a signature and offers no "Run anyway".
On a PC managed by a company its rules can do the same.

Releases also have an attestation: a signed statement of where and from which
source the ZIP file was built. GitHub's program gh checks it with

    gh attestation verify ox-<version>-windows-x64.zip --repo <owner>/<name>

SHA256SUMS.txt has the checksums of the single files.

SHORTCUTS.txt lists all keys, RELEASE-NOTES.txt what the program can and
cannot do.


LICENSE

Oxied is free software under the MIT license or the Apache License 2.0, as
you prefer: LICENSE-MIT.txt, LICENSE-APACHE.txt. It comes without any
warranty. The THIRD-PARTY files have the licenses of what it is built from.
