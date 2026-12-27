OXIED

A text and hex editor for files of any size, for Windows 11 on x64
processors. This is an early build: it shows files as text and hex and
can edit them, but it cannot save or search yet.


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

Edits are kept in memory and in private temporary files; the file itself is
not touched, and this version cannot save. It asks before changes are lost.

The hex view starts in overwrite mode (OVR in the status bar): two digits
replace a byte and the length stays. Press Insert for insert mode (INS), in
which bytes can be put in and taken out. The text view starts in insert mode.
Ctrl+Z takes back edits of both views, in the order they were made.

Before the first edit, a file of up to 64 MB is copied to a private file in
%LOCALAPPDATA%\Oxied\edits, which is gone when the tab closes. A larger file
is not copied; instead other programs cannot write to it while it is open
here. If one is writing to it already, the program offers to copy it.

When another program changes an open file, the program offers to read it
again. Until then it shows nothing of the new content.

START

There is nothing to install. Unpack the ZIP file into a folder of your own,
for example D:\Tools\Oxied, and start ox.exe, or give it files to open:

    ox.exe notes.txt data.bin

You can also drop files on the window, or choose ox.exe in Explorer under
"Open with". Administrator rights are not needed. To remove the program,
delete that folder, and %LOCALAPPDATA%\Oxied. It writes no settings yet.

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
