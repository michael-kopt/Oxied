# Oxied

A native text and hex editor for files of any size, written in Rust. Windows 11 (x64) first, macOS later.

It shows files of any size as text, as hex or both side by side, and goes to any offset or line at once. Bytes and text can be edited with undo and saved, and tabs with unsaved changes are there again after a restart or a crash. It has the text commands of Notepad++'s Edit menu, column editing, and search and replace with regular expressions. For bytes there are a search with wildcards, values at the caret, named ranges, a comparison of two files and checksums. Sixteen languages have colors, in a light and a dark theme. JSON and XML can be formatted, and other languages with [dprint](https://dprint.dev), if that is installed. Everything can be set in one `ox.ini`, which can be beside the program to make it portable. [Oxied-Implementation-Plan.md](Oxied-Implementation-Plan.md) has the goals and the order of work.

## Build

You need Rust and the Visual Studio Build Tools (MSVC, Windows SDK).

```powershell
.\scripts\build.ps1 -Run     # builds the code as it is into dist\dev\ox.exe and starts it
.\scripts\build.ps1 -Test    # Clippy and the unit tests first, in the machine below
.\scripts\package.ps1        # makes dist\ox-<version>-windows-x64.zip
```

All tests run in a VMware machine, which starts without a window. The live suites in `scripts\live` drive the program there as a user would, with keyboard and screen. `vm.ps1` says what the machine needs. Results come back to `local\`, which Git ignores:

```powershell
.\scripts\live\run-vm.ps1                    # all live suites, or -Names open,save
.\scripts\live\run-vm.ps1 -Names unit,clean  # the unit tests, and the packed ZIP
.\scripts\live\run-vm.ps1 -Names measure,measure-save,measure-views,measure-load
.\scripts\live\run-vm.ps1 -Names measure-against -Against old.exe   # the start of two builds, in turns
.\scripts\live\run-power.ps1                 # cuts its power while Oxied writes
```

`make-fixtures.ps1` runs once in the machine: it makes a sparse file of 2 TiB, and a line of 200 MiB.

`OXIED_TIMINGS` names a file that gets one line per measured event. Nothing is sent anywhere.

## License

[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), at your option. The project setup, scripts and parts of the window code come from Ferrum Navigator 1.2.0.
