OXIED

A text and hex editor for files of any size, for Windows 11 on x64
processors. This is an early build: it shows files as text and hex, edits
and saves them, but it cannot search yet.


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

EDITING

A file is not touched before you save it.

The hex view starts in overwrite mode (OVR in the status bar): two digits
replace a byte and the length stays. Press Insert for insert mode (INS), in
which bytes can be put in and taken out. The text view starts in insert mode.
Ctrl+Z takes back edits of both views, in the order they were made.

Before the first edit, a file of up to 64 MB is copied to a private file in
%LOCALAPPDATA%\Oxied, which is gone when the changes are. A larger file is
not copied; instead other programs cannot write to it while it is open
here. If one is writing to it already, the program offers to copy it.

When another program changes an open file, the program offers to read it
again. Until then it shows nothing of the new content.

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
are, also when they are mixed. End with a Line Break When Saving adds one to a
text that has none at the end.

ANSI is the code page that Windows uses for older programs. If you need
another one, choose it under Character Sets, and then Use the Current One as
ANSI. A large conversion needs free space for the new content in
%LOCALAPPDATA%\Oxied, twice with what is kept for a crash.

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

TABS AND CHANGES THAT ARE KEPT

You can close the program without saving. The next start opens the same tabs,
with their changes, new tabs too. After a crash or a loss of power about the
last second of typing can be missing.

What does not come back is the undo history: after a start, Ctrl+Z begins
anew. To give up all changes to a file, read it again with Ctrl+R.

Closing a tab without saving discards its changes for good. Otherwise nothing
is thrown away, also when the file was changed, replaced or deleted meanwhile.
If the program needs the old file and cannot find it, the tab says so, and
File > Locate Original looks for it somewhere else.

This is all in %LOCALAPPDATA%\Oxied\session, readable for your account and
not encrypted. File > Kept Data shows how much it is. For files that must
leave no traces there, start the program with

    ox.exe --no-session

or switch off File > Keep Tabs and Changes, which counts from the next start.
Then the program asks before changes are lost. While it runs, it can still
have temporary files in %LOCALAPPDATA%\Oxied\edits.

SETTINGS

They are in %APPDATA%\Oxied\ox.ini, or in a file ox.ini beside ox.exe if
there is one. keep_after_ms is how long a change may wait before it is kept,
ansi the number of the code page that ANSI means.

START

There is nothing to install. Unpack the ZIP file into a folder of your own,
for example D:\Tools\Oxied, and start ox.exe, or give it files to open:

    ox.exe notes.txt data.bin

If the program is running already, they open in its window. You can also drop
files on it, or choose ox.exe in Explorer under
"Open with". Administrator rights are not needed. To remove the program,
delete that folder, %APPDATA%\Oxied and %LOCALAPPDATA%\Oxied. The last one
has the changes that you did not save.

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

SHA256SUMS.txt has the checksums of the single files.

SHORTCUTS.txt lists all keys, RELEASE-NOTES.txt what the program can and
cannot do.


LICENSE

Oxied is free software under the MIT license or the Apache License 2.0, as
you prefer: LICENSE-MIT.txt, LICENSE-APACHE.txt. It comes without any
warranty. The THIRD-PARTY files have the licenses of what it is built from.
