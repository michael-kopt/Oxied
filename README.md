# Oxied

A native text and hex editor for files of any size, written in Rust. Windows 11 (x64) first, macOS later.

**Early development.** It shows files of any size as text, as hex or both side by side, and goes to any offset or line at once. Bytes and text can be edited with undo and saved, and tabs with unsaved changes are there again after a restart or a crash. There is no search yet. [Oxied-Implementation-Plan.md](Oxied-Implementation-Plan.md) has the goals and the order of work.

## Build

You need Rust and the Visual Studio Build Tools (MSVC, Windows SDK).

```powershell
.\scripts\build.ps1 -Run     # builds the code as it is into dist\dev\ox.exe and starts it
.\scripts\build.ps1 -Test    # Clippy and the unit tests first
.\scripts\package.ps1        # makes dist\ox-<version>-windows-x64.zip
.\scripts\smoke-test.ps1     # starts the packaged ox.exe and closes it
```

The live suites in `scripts\live` start the program and drive it as a user would. They take the keyboard and the screen, so a virtual machine is the better place for them. Everything they write stays in `local\`, which Git ignores:

```powershell
.\scripts\live\make-fixtures.ps1             # once: a sparse file of 2 TiB, and a line of 200 MiB
pwsh -STA -File scripts\live\run-all.ps1     # all on this computer, or -Names open
.\scripts\live\run-vm.ps1                    # all in a VMware machine, see vm.ps1
.\scripts\live\run-power.ps1                 # cuts the power of that machine while Oxied writes
pwsh -STA -File scripts\live\measure.ps1     # start time and memory
pwsh -STA -File scripts\live\measure-save.ps1 # saving, and keeping changes
pwsh -File scripts\live\measure-views.ps1    # scrolling, jumping and typing
```

`OXIED_TIMINGS` names a file that gets one line per measured event. Nothing is sent anywhere.

## License

[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), at your option. The project setup, scripts and parts of the window code come from Ferrum Navigator 1.2.0.
