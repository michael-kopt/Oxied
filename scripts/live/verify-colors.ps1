# M7: colors for languages, by the pixels of the view; what is edited or no
# text; and the choice of the theme.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = Join-Path $Root 'colors-fixture'
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue; [void][IO.Directory]::CreateDirectory($fx)
$Ctrl = 0x11; $Shift = 0x10; $HomeKey = 0x24; $End = 0x23
function State { "'$((Status) -join '|')'" }
Add-Type -ReferencedAssemblies ([Drawing.Bitmap].Assembly.Location), ([Drawing.Color].Assembly.Location) @'
using System; using System.Drawing; using System.Runtime.InteropServices;
public static class Px {
    static int[] All(Bitmap b) { var d = b.LockBits(new Rectangle(0, 0, b.Width, b.Height), System.Drawing.Imaging.ImageLockMode.ReadOnly, System.Drawing.Imaging.PixelFormat.Format32bppRgb); var a = new int[b.Width * b.Height]; Marshal.Copy(d.Scan0, a, 0, a.Length); b.UnlockBits(d); return a; }
    // Pixels of about this color.
    public static int Near(Bitmap b, int c, int most) { int n = 0; foreach (int p in All(b)) if (Math.Abs((p >> 16 & 255) - (c >> 16 & 255)) + Math.Abs((p >> 8 & 255) - (c >> 8 & 255)) + Math.Abs((p & 255) - (c & 255)) <= most) n++; return n; }
    // What the letters in a part take away from the ground, in red, green and
    // blue together: soft edges have other colors, but not in the sum.
    public static double[] Ink(Bitmap b, int x, int y, int w, int h) {
        var a = All(b); var sorted = (int[])a.Clone(); Array.Sort(sorted); int g = 0, most = 0, run = 0;
        for (int i = 0; i < sorted.Length; i++) { run = i > 0 && sorted[i] == sorted[i - 1] ? run + 1 : 1; if (run > most) { most = run; g = sorted[i]; } }
        var s = new double[4]; s[3] = g & 0xFFFFFF;
        for (int j = Math.Max(0, y); j < Math.Min(b.Height, y + h); j++) for (int i = Math.Max(0, x); i < Math.Min(b.Width, x + w); i++) { int p = a[j * b.Width + i]; for (int c = 0; c < 3; c++) s[c] += (g >> (16 - 8 * c) & 255) - (p >> (16 - 8 * c) & 255); }
        return s;
    }
    // How well that is this color: 1 is quite.
    public static double Fit(double[] ink, int color) { double d = 0, a = 0, b = 0; for (int c = 0; c < 3; c++) { double e = ((int)ink[3] >> (16 - 8 * c) & 255) - (color >> (16 - 8 * c) & 255); d += e * ink[c]; a += e * e; b += ink[c] * ink[c]; } return b == 0 ? 0 : d / Math.Sqrt(a * b); }
}
'@
$color = @{ light = @{ comment = 0x59636E; keyword = 0xCF222E; string = 0x0A3069; constant = 0x0550AE; entity = 0x6639BA; tag = 0x116329; variable = 0x953800; heading = 0x0550AE; edited = 0xC24E00; invalid = 0xB80000 }
    dark = @{ comment = 0x9198A1; keyword = 0xFF7B72; string = 0xA5D6FF; variable = 0xFFA657; edited = 0xFFA640 } }
# Whether the view has something in this color by now.
function Has-Color([string]$what, [string]$theme = 'light', $view = $textView) { WaitFor { $b = Picture 'colors-now' $view; $n = [Px]::Near($b, $color[$theme][$what], 6); $b.Dispose(); $n -ge 4 } 4000 }
function Plain($view = $textView) { Start-Sleep -Milliseconds 400; $b = Picture 'colors-now' $view; $n = [Px]::Fit([Px]::Ink($b, 0, 0, $b.Width - 30, $b.Height - 30), 0); $b.Dispose(); $script:plain = $n; $n -gt 0.9998 }
# The kind whose color a text in the view has.
function Kind-Of([string]$token) {
    $r = (Pattern $textView).DocumentRange.FindText($token, $false, $false).GetBoundingRectangles()[0]; $w = [W+RECT]::new(); [void][W]::SetThreadDpiAwarenessContext(-4); [void][W]::GetWindowRect($textView, [ref]$w)
    $b = Picture 'colors-now' $textView; $ink = [Px]::Ink($b, $r.X - $w.L, $r.Y - $w.T, $r.Width, $r.Height); $b.Dispose()
    $best = $color.light.GetEnumerator() | Where-Object Key -notin 'edited', 'invalid', 'heading' | Sort-Object { -[Px]::Fit($ink, $_.Value) } | Select-Object -First 1; if ([Px]::Fit($ink, 0) -gt [Px]::Fit($ink, $best.Value)) { 'plain' } else { $best.Key }
}
$files = [ordered]@{
    'a.ini' = '; remark\n[part]\nkey=12\n', @{ '; remark' = 'comment'; '[part]' = 'entity'; key = 'variable'; '12' = 'constant'; '=' = 'plain' }
    '.editorconfig' = '# remark\n[*.rs]\nindent_size = 4\n', @{ '# remark' = 'comment'; '[*.rs]' = 'entity'; indent_size = 'variable'; '4' = 'constant' }
    '.gitignore' = '# remark\n!keep\n***.log\n', @{ '# remark' = 'comment'; '!' = 'keyword'; '***' = 'constant'; keep = 'plain'; '.log' = 'plain' }
    'a.json' = '{"key": "text", "n": 12, "b": true}\n', @{ '"key"' = 'variable'; '"text"' = 'string'; '12' = 'constant'; true = 'constant' }
    'a.toml' = '# remark\n[table]\nkey = "text"\nn = 12\n', @{ '# remark' = 'comment'; '[table]' = 'entity'; key = 'variable'; '"text"' = 'string'; '12' = 'constant'; '=' = 'plain' }
    'a.yaml' = '# remark\nkey: "text"\nn: 12\nt: |\n  block\n', @{ '# remark' = 'comment'; key = 'variable'; '"text"' = 'string'; '12' = 'constant'; block = 'string' }
    'a.xml' = '<!-- remark --><part name="text">inner</part>\n', @{ '<!-- remark -->' = 'comment'; part = 'tag'; '"text"' = 'string'; name = 'constant'; inner = 'plain' }
    'a.md' = ('# Title\n- item with '+[char]96+'code'+[char]96+'\n> quote\n'), @{ Title = 'constant'; '-' = 'keyword'; item = 'plain'; code = 'string' }
    'a.ps1' = '# remark\nfunction Get-It { if ("text") { $x = 12 } }\n', @{ '# remark' = 'comment'; function = 'keyword'; 'Get-It' = 'entity'; '"text"' = 'string'; '$x' = 'variable'; '12' = 'constant' }
    'a.py' = '# remark\ndef go(self):\n    return f"text {x}" + 12\n', @{ '# remark' = 'comment'; def = 'keyword'; go = 'entity'; self = 'variable'; '"text ' = 'string'; '{x}' = 'variable'; '12' = 'constant' }
    'a.js' = ('// remark\nconst a = go(12, '+[char]96+'text ${b}'+[char]96+');\n'), @{ '// remark' = 'comment'; const = 'keyword'; go = 'entity'; '12' = 'constant'; text = 'string'; '${' = 'keyword'; b = 'plain' }
    'a.ts' = '// remark\ninterface One { two: string }\nlet x = "text";\n', @{ '// remark' = 'comment'; interface = 'keyword'; One = 'entity'; string = 'constant'; two = 'plain'; '"text"' = 'string' }
    'a.bat' = 'rem remark\n:label\nset A=12\necho not %B% "text"\n', @{ 'rem remark' = 'comment'; ':label' = 'entity'; set = 'keyword'; A = 'variable'; not = 'plain'; '%B%' = 'variable'; '"text"' = 'string' }
    'a.lua' = '-- remark\nlocal a = go([[text]], 12)\n', @{ '-- remark' = 'comment'; local = 'keyword'; go = 'entity'; '[[text]]' = 'string'; '12' = 'constant' }
    'a.sql' = "-- remark\nSELECT count(b) FROM c WHERE d = 'text' AND e = 12\n", @{ '-- remark' = 'comment'; SELECT = 'keyword'; count = 'entity'; "'text'" = 'string'; '12' = 'constant'; '=' = 'plain' }
    'a.sh' = '# remark\nif [ "text" ]; then B=$A; fi\n', @{ '# remark' = 'comment'; then = 'keyword'; '"text"' = 'string'; '$A' = 'variable' }
}
foreach ($name in @($files.Keys)) { [IO.File]::WriteAllText("$fx\$name", $files[$name][0].Replace('\n', "`n") + "`n`n") }
try {
    foreach ($name in $files.Keys) {
        Launch '--no-session', "$fx\$name"; [void](WaitOpened $name); Chord $Ctrl $End
        [void](WaitFor { @($files[$name][1].GetEnumerator() | Where-Object { (Kind-Of $_.Key) -ne $_.Value }).Count -eq 0 } 4000); $missing = @($files[$name][1].GetEnumerator() | ForEach-Object { $is = Kind-Of $_.Key; if ($is -ne $_.Value) { "$($_.Key) is $is" } })
        Check "$name has its colors" ($missing.Count -eq 0) "$($missing -join ', ')"; (Picture "colors-$($name.Trim('.'))").Dispose(); [void](Quit)
    }
    foreach ($name in 'a.txt', 'a.cs') { [IO.File]::WriteAllText("$fx\$name", "// remark`nif (x) { return ""text""; }`n"); Launch '--no-session', "$fx\$name"; [void](WaitOpened $name); Check "$name stays plain" (Plain) "$plain"; [void](Quit) }

    # What a line starts in can be far above.
    $far = "$fx\far.xml"; [IO.File]::WriteAllText($far, "<a>`n<!--`n" + "some <b>words</b> of a remark`n" * 200000 + "the end`n")
    Launch '--no-session', $far; [void](WaitOpened 'far.xml'); Chord $Ctrl $End
    Check 'a comment that began 6 MB above is one' ((Has-Color 'comment') -and -not (Has-Color 'tag')) (State)
    Chord $Ctrl $HomeKey; [void](Has-Color 'tag'); Chord @() 0x28; Chord @() 0x2E; Chord $Ctrl $End
    Check 'and without its start the tags are back' (Has-Color 'tag') (State); $p.Kill(); $p.WaitForExit()

    # A line of any length does not get in the way.
    $long = "$fx\long.json"; [IO.File]::WriteAllText($long, '[' + '"text",' * 1500000 + "1]`n{""key"": 1}`n"); Launch '--no-session', $long; [void](WaitOpened 'long.json'); Keys ' '
    Check 'a line of 10 MB can be edited' (WaitFor { (Title) -match '^\*' } 2000) (Title); Chord $Ctrl $End; Check 'and the next line has colors' (Has-Color 'variable') (State); $p.Kill(); $p.WaitForExit()

    # The language can be chosen, and stays with the tab.
    $note = "$fx\note.txt"; [IO.File]::WriteAllText($note, "key = ""text""`n`n"); Launch $note; [void](WaitOpened 'note.txt'); Chord $Ctrl $End
    Menu 'Language/TOML'; Check 'a language can be chosen' ((Has-Color 'variable') -and (Has-Color 'string')) (State)
    [void](Quit); Launch -Keep; [void](WaitFor { (Title) -match 'note.txt' }); Check 'which the next start knows' (Has-Color 'variable') (State)
    Keys '# x'; Check 'what is typed has its color' (Has-Color 'comment') (State); Check 'and a line below it, as it is not saved' (Has-Color 'edited') (State)
    Chord @() 0x77; Check 'in the hex view, too' (Has-Color 'edited' 'light' $hexView) (State); (Picture 'colors-edited').Dispose()
    Chord $Ctrl 0x53; [void](WaitFor { (Title) -notmatch '^\*' }); Check 'until it is saved' (Plain $hexView) "$plain"; [void](Quit)
    [IO.File]::WriteAllBytes("$fx\bad.txt", [byte[]](0x61, 0xFF, 0x62, 0xE2, 0x82, 0x0A) * 20 + [byte[]](0x0A, 0x0A)); Launch '--no-session', "$fx\bad.txt"; [void](WaitOpened 'bad.txt'); Choose 111; Start-Sleep -Milliseconds 200; Choose 110; Menu 'Encoding/UTF-8'
    Chord $Ctrl $End; Check 'bytes that are no text have a box' (Has-Color 'invalid') (State); (Picture 'colors-invalid').Dispose(); [void](Quit)

    # The theme can be another than that of Windows.
    Launch "$fx\a.toml"; [void](WaitOpened 'a.toml'); Options '%d'
    Check 'Dark can be chosen' ((Has-Color 'variable' 'dark') -and (Has-Color 'string' 'dark')) (State); (Picture 'colors-dark').Dispose()
    [void](Quit); Launch -Keep; [void](WaitFor { (Title) -match 'a.toml' }); Check 'and stays after a restart' (Has-Color 'variable' 'dark') (State)
    Check 'ox.ini has it' ((Get-ChildItem $TestData -Recurse -Filter ox.ini | Get-Content -Raw) -match '(?m)^theme=2') ''
    Options '%l'; Check 'Light, too' (Has-Color 'variable') (State); $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)"; try { (Picture 'colors-failed').Dispose() } catch {} }
finally { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() } }
Remove-Item $fx, $TestData -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
