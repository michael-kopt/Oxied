# The menu of a tab, moving tabs with the mouse and the keyboard, pinning,
# renaming files, and closing several tabs.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = Join-Path $Root 'tabs-fixture'
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue; [void][IO.Directory]::CreateDirectory($fx)
$Ctrl = 0x11; $Shift = 0x10; $HomeKey = 0x24; $PgUp = 0x21; $PgDn = 0x22; $Pin = [char]::ConvertFromUtf32(0x1F4CC) + ' '
$files = foreach ($name in 'a.txt', 'a longer name.txt', 'c.txt', 'd.txt') { $file = "$fx\$name"; [IO.File]::WriteAllText($file, "in $name"); $file }
$wide = 'a longer name.txt'
function Order { (TabNames) -join ',' }
function Ordered([string]$want) { WaitFor { (Order) -ceq $want } 2000 }
function Press([string]$keys) { [Windows.Forms.SendKeys]::SendWait($keys); Start-Sleep -Milliseconds 200 }
function Copied([string]$letters) { [Windows.Forms.Clipboard]::Clear(); [void](TabMenu 0); Press $letters; [void](WaitFor { [Windows.Forms.Clipboard]::ContainsText() } 2000); [Windows.Forms.Clipboard]::GetText() }
function Rename([string]$to) { if (-not (WaitFor { $script:renameBox = Box 'Rename'; $renameBox -ne 0 } 3000)) { throw 'no dialog for the name' }; BoxKeys $script:renameBox "$to{ENTER}" }
try {
    Launch $files; [void](WaitOpened 'd.txt'); [void](Ordered "a.txt,$wide,c.txt,d.txt")
    PullTab 0 2; Check 'a tab is pulled to the right, past a wide one' (Ordered "$wide,c.txt,a.txt,d.txt") (Order)
    Check 'and it is the active one' ((ActiveTab) -eq 'a.txt' -and (Title) -eq 'a.txt - Oxied') "$(ActiveTab)"
    PullTab 3 0 -60; Check 'another one to the very left' (Ordered "d.txt,$wide,c.txt,a.txt") (Order)
    PullTab 1 1 2; Check 'a click with a shaking hand moves nothing' ((Ordered "d.txt,$wide,c.txt,a.txt") -and (ActiveTab) -eq $wide) (Order)
    PullTab 0 3 200; Check 'past the last one it is the last' (Ordered "$wide,c.txt,a.txt,d.txt") (Order)
    Chord $Ctrl, $Shift $PgUp; Check 'keys move it to the left' (Ordered "$wide,c.txt,d.txt,a.txt") (Order)
    Chord $Ctrl, $Shift $PgDn; Chord $Ctrl, $Shift $PgDn; Check 'and to the right, up to the end' (Ordered "$wide,c.txt,a.txt,d.txt") (Order)

    $menu = TabMenu 1; $items = [M]::Open($menu) -replace '\t.*' -ne ''
    $want = 'Close', 'Close Multiple Tabs', 'Pin Tab', 'Save', 'Save As…', 'Rename…', 'Reload', 'Copy to Clipboard'
    Check 'a tab has a menu' (($items -join ',') -eq ($want -join ',')) ($items -join ',')
    Check 'for the tab under the mouse' ((ActiveTab) -eq 'c.txt') "$(ActiveTab)"; (Picture 'tabs-menu' $menu).Dispose()
    Press 'p'; Check 'pinned, it is the first' (Ordered "$($Pin)c.txt,$wide,a.txt,d.txt") (Order); (Picture 'tabs-pinned').Dispose()
    Check 'the title has no pin' ((Title) -eq 'c.txt - Oxied') (Title)
    PullTab 2 0; Check 'others stay behind it' (Ordered "$($Pin)c.txt,a.txt,$wide,d.txt") (Order)
    PullTab 0 3; Check 'and it stays before them' (Ordered "$($Pin)c.txt,a.txt,$wide,d.txt") (Order)
    Check 'copies the path' ((Copied 'yp') -ceq "$fx\c.txt") ([Windows.Forms.Clipboard]::GetText())
    Check 'the name' ((Copied 'yf') -ceq 'c.txt') ([Windows.Forms.Clipboard]::GetText())
    Check 'the folder' ((Copied 'yd') -ceq $fx) ([Windows.Forms.Clipboard]::GetText())
    $code = Quit; Launch @() -Keep; [void](WaitOpened 'c.txt')
    Check 'order and pin are there after a restart' ($code -eq 0 -and (Ordered "$($Pin)c.txt,a.txt,$wide,d.txt")) "exit=$code $(Order)"

    [void](TabMenu 1); Press 'n'; (Picture 'tabs-rename' (Box 'Rename')).Dispose(); Rename 'd.txt'
    Check 'no other file is replaced' ((BoxText $script:renameBox) -match 'There is a file|open in another' -and [IO.File]::ReadAllText("$fx\d.txt") -eq 'in d.txt') (BoxText $script:renameBox)
    BoxKeys $script:renameBox '%nx?.txt{ENTER}'; Check 'nor an impossible name taken' ((BoxText $script:renameBox) -match 'not possible') (BoxText $script:renameBox)
    BoxKeys $script:renameBox '%nb.log{ENTER}'
    Check 'the file has the new name' ((Ordered "$($Pin)c.txt,b.log,$wide,d.txt") -and (Test-Path "$fx\b.log") -and -not (Test-Path "$fx\a.txt")) "$(Order) $((Get-ChildItem $fx).Name)"
    Start-Sleep -Milliseconds 1500; Check 'and is not missed' (-not (Asked 300) -and "$(Status)" -notmatch 'gone|changed|missing') "$(Status)"
    Chord $Ctrl $HomeKey; Keys 'x'; [void](WaitFor { (Title) -eq '*b.log - Oxied' }); [void](TabMenu 1); Press 'n'; Rename 'e.log'
    Check 'also with changes, which stay' ((WaitFor { (Title) -eq '*e.log - Oxied' }) -and [IO.File]::ReadAllText("$fx\e.log") -eq 'in a.txt') (Title)
    Start-Sleep -Milliseconds 1500; $p.Kill(); $p.WaitForExit(); Launch @() -Keep; [void](WaitFor { (Title) -eq '*e.log - Oxied' })
    Check 'a crash after that loses nothing' (Has 'xin a.txt') "$(Title) $seen"
    Chord $Ctrl 0x53; Check 'it is saved under the new name' ((WaitFor { (Title) -eq 'e.log - Oxied' }) -and (WaitFor { [IO.File]::ReadAllText("$fx\e.log") -eq 'xin a.txt' }) -and -not (Test-Path "$fx\b.log")) (Title)
    Chord $Ctrl 0x4E; [void](WaitFor { (Title) -eq 'new 1 - Oxied' }); Menu 'File/Rename…'; Rename 'ideas'; Keys 'one'
    Check 'a tab without a file gets a name' (Ordered "$($Pin)c.txt,e.log,$wide,d.txt,*ideas") (Order)
    Start-Sleep -Milliseconds 1200; $code = Quit; Launch @() -Keep; Check 'and keeps it' ((WaitFor { (Title) -eq '*ideas - Oxied' }) -and (Has 'one')) "exit=$code $(Title)"

    [void](TabMenu 4); Press '{ESC}'; [void](TabMenu 2); Press 'ul'
    Check 'all to the left close, but not pinned ones' (Ordered "$($Pin)c.txt,$wide,d.txt,*ideas") (Order)
    [void](TabMenu 1); Press 'uu'; Check 'unchanged ones close' (Ordered "$($Pin)c.txt,*ideas") (Order)
    [void][W]::Drop($main, @($files[1], $files[3])); [void](WaitOpened 'd.txt')
    Check 'more tabs open' (Ordered "$($Pin)c.txt,*ideas,$wide,d.txt") (Order)
    PullTab 2 2; Chord $Ctrl $HomeKey; Keys 'y'; [void](WaitFor { (Title) -match '^\*a longer' })
    [void](TabMenu 0); Press 'ut'; if (-not (Asked)) { throw 'nothing was asked' }
    Check 'one with changes is asked about' ((Question) -match 'ideas') (Question); (Picture 'tabs-question' ([W]::GetLastActivePopup($main))).Dispose()
    Dismiss 0x1B; Check 'Cancel ends it' ((Order) -eq "$($Pin)c.txt,*ideas,*$wide,d.txt") (Order)
    [void](TabMenu 0); Press 'ut'; [void](Asked); Start-Sleep -Milliseconds 300; Press 'n'; if (-not (WaitFor { (Question) -match 'longer' })) { throw 'the second was not asked about' }; Answer 'y'
    Check 'No drops one, Yes saves the other, and the rest closes' ((Ordered "$($Pin)c.txt") -and [IO.File]::ReadAllText($files[1]) -eq "yin $wide") "$(Order) $([IO.File]::ReadAllText($files[1]))"
    Check 'the tab with the menu is shown again' ((Title) -eq 'c.txt - Oxied') (Title)
    [void](TabMenu 0); Press 'p'; Check 'a pin can be taken away' (Ordered 'c.txt') (Order)
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)"; try { (Picture "$([IO.Path]::GetFileNameWithoutExtension($PSCommandPath))-failed").Dispose() } catch {} }
finally { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() } }
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
