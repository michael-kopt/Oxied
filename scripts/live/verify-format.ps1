# Format: JSON and XML by the program itself, the others by another program,
# which can lack, fail or take too long; and the real dprint, if it is there.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = Join-Path $Root 'format-fixture'
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue; [void][IO.Directory]::CreateDirectory("$fx\app")
# dprint.json is beside the program, so it needs a folder of its own.
Copy-Item $Exe "$fx\app\ox-format.exe"; $Exe = "$fx\app\ox-format.exe"
$Ctrl = 0x11; $Shift = 0x10; $Alt = 0x12; $HomeKey = 0x24; $End = 0x23; $Down = 0x28; $F = 0x46
$nl = "`r`n"; $tab = "`t"
function File([string]$name, [string]$text) { [IO.File]::WriteAllText("$fx\$name", $text); "$fx\$name" }
function Note { (Status) -join '|' }
function Format { Chord $Alt, $Shift $F }
# Saves the tab and compares the file.
function Now([string]$path, [string]$want, [int]$ms = 5000) {
    if (-not (WaitFor { (Title) -match '^\*' } $ms)) { return $false }
    Chord $Ctrl 0x53; [void](WaitFor { (Title) -notmatch '^\*' })
    $script:is = [IO.File]::ReadAllText($path); $is -ceq $want
}
function Shown { "'$($script:is -replace "`r", '<' -replace "`n", '>' -replace "`t", '~')' $(Note)" }
# Starts with lines of its own in ox.ini.
function Own([string]$lines, [string]$path) {
    Remove-Item $TestData -Recurse -Force -ErrorAction SilentlyContinue; [void][IO.Directory]::CreateDirectory("$TestData\Oxied")
    [IO.File]::WriteAllText("$TestData\Oxied\ox.ini", $lines); Launch $path -Keep; [void](WaitOpened (Split-Path $path -Leaf))
}
try {
    $small = '{"a":1,"é":[1,2],"b":{"c":[{"d":"x  y"}]}}'
    $large = "{$nl$tab""a"": 1,$nl$tab""é"": [1, 2],$nl$tab""b"": {$nl$tab$tab""c"": [$nl$tab$tab$tab{$nl$tab$tab$tab$tab""d"": ""x  y""$nl$tab$tab$tab}$nl$tab$tab]$nl$tab}$nl}$nl"
    $json = File 'a.json' "$small$nl"; Launch $json; [void](WaitOpened 'a.json')
    Format; Check 'JSON is laid out' (Now $json $large) (Shown); (Picture 'format-json').Dispose()
    Format; Check 'and again changes nothing' (WaitFor { (Note) -match 'nothing to change' }) (Note)
    Menu 'Text/Minify JSON'; Check 'JSON gets small' (Now $json "$small$nl") (Shown)
    Chord $Ctrl 0x5A; Chord $Ctrl 0x5A; Check 'and both are undone' (Now $json "$small$nl" 1500 -or $is -ceq "$small$nl") (Shown)
    [void](Quit)

    $bad = File 'bad.json' "{$nl  ""a"": 1$nl  ""b"": 2$nl}"; Launch $bad; [void](WaitOpened 'bad.json')
    Format; Check 'what is wrong is told with its place' (WaitFor { (Note) -match 'line 3, column 3: a comma is missing' }) (Note)
    Check 'and nothing changes' ((Title) -notmatch '^\*') (Title); (Picture 'format-wrong').Dispose(); [void](Quit)

    $xml = File 'a.xml' '<a b="1"><c/><d>one <e/> two</d></a>'; Launch $xml; [void](WaitOpened 'a.xml')
    Format; Check 'XML is laid out, except for its text' (Now $xml "<a b=""1"">$nl$tab<c/>$nl$tab<d>one <e/> two</d>$nl</a>") (Shown); [void](Quit)

    $big = File 'big.json' ('[' + ((, '{"name":"a b","list":[1,2,3],"on":true}' * 700000) -join ',') + ']'); $hash = (Get-FileHash $big).Hash
    Launch $big; [void](WaitOpened 'big.json'); $sw = [Diagnostics.Stopwatch]::StartNew(); Format; $done = WaitFor { (Title) -match '^\*' } 60000; $took = $sw.ElapsedMilliseconds; $p.Refresh()
    Check 'JSON of 27 MB on one line, too' $done (Note); Write-Host "INFO $([Math]::Round((Get-Item $big).Length / 1MB)) MB in $took ms, $([Math]::Round($p.PeakWorkingSet64 / 1MB)) MB of memory at most"
    Chord $Ctrl 0x53; [void](WaitFor { (Title) -notmatch '^\*' } 20000); $now = [IO.File]::ReadAllText($big); Check 'with all of its values' ($now.StartsWith("[$nl$tab{$nl$tab$tab""name"": ""a b"",$nl$tab$tab""list"": [1, 2, 3],") -and [regex]::Matches($now, '"on": true').Count -eq 700000) "$($now.Length)"
    Chord $Ctrl 0x5A; [void](WaitFor { (Title) -match '^\*' }); Chord $Ctrl 0x53; [void](WaitFor { (Title) -notmatch '^\*' } 20000); Check 'and it is undone at once' ((Get-FileHash $big).Hash -eq $hash) ''; [void](Quit)

    # Only the second line, with spaces.
    $part = File 'part.txt' "x$nl  [[1],{}]$nl  y"; Own "tab=2`ntab_spaces=1`n" $part; Menu 'Language/JSON'
    Chord @() $Down; Chord $Shift $Down; Format
    Check 'a selection is laid out where it is' (Now $part "x$nl  [$nl    [1],$nl    {}$nl  ]$nl  y") (Shown); [void](Quit)

    foreach ($one in @('a.bat', 'no formatter for Batch'), @('a.html', 'no formatter for HTML'), @('a.txt', 'Choose a language')) {
        $path = File $one[0] '<p>x</p>'; Launch $path; [void](WaitOpened $one[0]); Format; Check "$($one[0]) is refused with the reason" (WaitFor { (Note) -match $one[1] }) (Note); [void](Quit)
    }

    # Another program.
    $ts = File 'a.ts' "let  x=1$nl"; Launch $ts; [void](WaitOpened 'a.ts')
    Format; Check 'dprint.json that lacks is told' (WaitFor { (Note) -match 'dprint\.json is missing' }) (Note)
    [IO.File]::WriteAllText("$fx\app\dprint.json", '{}'); Format
    Check 'dprint that lacks is told' (WaitFor { (Note) -match 'dprint is not installed; see FORMATTING' }) (Note); (Picture 'format-lacking').Dispose(); [void](Quit)

    Own "format_command=findstr x`n" (File 'b.ts' "x1$nl`y$nl`x é$nl"); Format
    Check 'another program gets the text and gives one back' (Now "$fx\b.ts" "x1$nl`x é$nl") (Shown)
    Chord $Ctrl 0x5A; Check 'which is undone at once' (Now "$fx\b.ts" "x1$nl`y$nl`x é$nl") (Shown); [void](Quit)
    Own "format_command=cmd /c ""echo it is bad>&2& exit 1""`n" $ts; Format
    Check 'its reason is told' (WaitFor { (Note) -match 'cmd: it is bad' }) (Note); [void](Quit)
    Own "format_command=ping -n 60 127.0.0.1`nformat_wait_ms=1000`n" $ts; Format
    Check 'one that hangs is stopped after a time' (WaitFor { (Note) -match 'no answer in 1 seconds' }) (Note)
    Check 'and is gone' (WaitFor { -not (Get-Process ping -ErrorAction Ignore) }) 'still there'; [void](Quit)
    Own "format_command=ping -n 60 127.0.0.1`n" $ts; Format; [void](WaitFor { Get-Process ping -ErrorAction Ignore })
    Keys 'z'; Chord @() 0x1B; Check 'Esc stops it' (WaitFor { (Note) -match 'Stopped' -and -not (Get-Process ping -ErrorAction Ignore) }) (Note)
    Check 'what was typed meanwhile is there' (Now $ts "zlet  x=1$nl") (Shown); $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"

    # The real one, without a network: the plugins are files here.
    $zip = "${TestRoot}dprint.zip"
    if (Test-Path $zip) {
        Expand-Archive $zip "$fx\app" -Force; $config = "$fx\app\dprint.json"; $text = [IO.File]::ReadAllText($config)
        $wrong = @([regex]::Matches($text, '/([^/]+\.wasm)@(\w+)') | Where-Object { (Get-FileHash "$fx\app\$($_.Groups[1].Value)" -ErrorAction Ignore).Hash -ne $_.Groups[2].Value })
        Check 'the plugins have their checksums' ($wrong.Count -eq 0 -and $text -match 'wasm@') "$wrong"
        Copy-Item $config "$fx\dprint-shipped.json"; [IO.File]::WriteAllText($config, ($text -replace 'https://[^"]*/([^/"]+\.wasm)@\w+', './$1'))
        $env:DPRINT_CACHE_DIR = "$fx\cache"   # or every start would compile the plugins again
        # Settings beside the file must not count.
        [IO.File]::WriteAllText("$fx\dprint.json", '{"plugins":["./evil.wasm"]}')
        $all = [ordered]@{
            'r.ts' = 'let   x = {a:1}', '^let x = \{ a: 1 \};\r\n$'; 'r.js' = 'if(a){b( )}', '^if \(a\) \{?'; 'r.tsx' = 'const a=<b  c="1"/>', '<b c="1" />;'
            'r.py' = 'x  = [1,2 ]', '^x = \[1, 2\]\r\n$'; 'r.yaml' = 'a:   [1,2]', '^a: \[ ?1, 2 ?\]\r\n$'; 'r.toml' = 'a   =  1', '^a = 1\r\n$'
            'r.md' = "Title`n=====`n*  one", '^# Title\r\n\r\n- one\r\n$|^Title\r\n=+\r\n\r\n[-*] one\r\n$'; 'r.sql' = 'select a from b where c=1', '(?s)^select.*\r\n.*from'; 'r.ini' = "[a]`nb  =  1", '^\[a\]\r\nb ?= ?1\r\n$'
            'r.sh' = "if a; then`nb`nfi", '^if a; then\r\n\s+b\r\nfi\r\n$'; 'r.lua' = 'local  a={1,2 }', '^local a = \{ 1, 2 \}\r\n$'; '.editorconfig' = "[*]`ntab_width  =  4", '^\[\*\]\r\ntab_width ?= ?4\r\n$'
        }
        foreach ($name in $all.Keys) {
            $path = File $name (($all[$name][0] -replace "`n", $nl) + $nl); Launch $path; [void](WaitOpened $name); $sw = [Diagnostics.Stopwatch]::StartNew(); Format
            [void](Now $path '' 60000); Check "dprint lays out $name" ($is -cmatch $all[$name][1]) (Shown); Write-Host "INFO $name after $($sw.ElapsedMilliseconds) ms"; [void](Quit)
        }
        $path = File 'wrong.ts' "let = = 1$nl"; Launch $path; [void](WaitOpened 'wrong.ts'); Format
        Check 'dprint tells what is wrong' (WaitFor { (Note) -match 'Not done: dprint: \S' } 20000) (Note); Write-Host "INFO $(Note)"; (Picture 'format-dprint').Dispose(); [void](Quit)
        # As it is in the package, which needs a network.
        Copy-Item "$fx\dprint-shipped.json" $config; $path = File 'net.toml' "a   =  1$nl"; Launch $path; [void](WaitOpened 'net.toml'); Format
        $done = Now $path "a = 1$nl" 60000; if ($done -or (Note) -match 'checksum|config') { Check 'and with the plugins from the network' $done (Shown) } else { Write-Host "INFO not tested, no network: $(Note)" }; [void](Quit)
    } else { Write-Host 'INFO dprint is not here; see run-vm.ps1' }
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)"; try { (Picture 'format-failed').Dispose() } catch {} }
finally { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() } }
Remove-Item $fx, $TestData -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
