# Dialogs, messages and panels in the light and the dark theme. Pictures of all
# of them are in the results. The setting of Windows is put back in the end.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = Join-Path $Root 'look-fixture'
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue; [void][IO.Directory]::CreateDirectory($fx)
$file = "$fx\look.txt"; [IO.File]::WriteAllText($file, "one two`r`none three`r`n"); $Ctrl = 0x11; $Alt = 0x12
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize'; $before = (Get-ItemProperty $key).AppsUseLightTheme
function Theme([int]$light) { Set-ItemProperty $key AppsUseLightTheme $light -Type DWord; [void][M]::SendMessageW($main, 0x1A, 0, 0); Start-Sleep -Milliseconds 400 }
# The share of light pixels under the title bar, in percent, and whether the
# ground is that of the theme.
function Looks([string]$name, $window, [string]$ground) {
    $image = Picture $name $window; $light = $own = $all = 0; $want = [Drawing.ColorTranslator]::FromHtml($ground)
    for ($y = 40; $y -lt $image.Height - 8; $y += 2) { for ($x = 10; $x -lt $image.Width - 10; $x += 2) {
        $c = $image.GetPixel($x, $y); $all++; if ($c.GetBrightness() -gt 0.7) { $light++ }; if ([Math]::Abs($c.R - $want.R) + [Math]::Abs($c.G - $want.G) + [Math]::Abs($c.B - $want.B) -lt 6) { $own++ } } }
    $image.Dispose(); [int](100 * $light / $all), [int](100 * $own / $all)
}
function Test([string]$what, [string]$theme, $window, [string]$ground) {
    if ($window -eq 0) { return Check "$what, $theme" $false 'not open' }
    $light, $own = Looks "look-$theme-$($what -replace ' ', '-')" $window $ground
    Check "$what, $theme" ($own -gt 25 -and ($theme -eq 'light' -or $light -lt 12)) "light $light %, ground $own %"
}
function Opened([string]$title, [string]$class = '#32770') { [void](WaitFor { (Box $title $class) -ne 0 } 3000); Start-Sleep -Milliseconds 250; Box $title $class }
try {
    Launch $file; [void](WaitOpened 'look.txt')
    foreach ($row in @('light', 1, '#DADADA', '#ECECEC'), @('dark', 0, '#2A2F31', '#141718')) {
        $theme, $value, $bar, $ground = $row; Theme $value
        Chord $Ctrl 0x47; $box = Opened 'Go to'; Test 'go to' $theme $box $bar; BoxKeys $box '{ESC}'
        Menu 'File/Rename…'; $box = Opened 'Rename'; Test 'rename' $theme $box $bar; BoxKeys $box '{ESC}'
        Chord $Alt 0x43; [void](Asked); Start-Sleep -Milliseconds 250; $box = [W]::GetLastActivePopup($main); Test 'column editor' $theme $box $bar; BoxKeys $box '{ESC}'
        Menu 'Selection/Column Mode…'; [void](Asked); Start-Sleep -Milliseconds 250; Test 'message' $theme ([W]::GetLastActivePopup($main)) $bar; Dismiss 0x0D
        Chord $Ctrl 0x46; $box = Opened 'Find and Replace'; Test 'find' $theme $box $bar; BoxKeys $box '{ESC}'
        Chord $Ctrl 0x48; $box = Opened 'Find and Replace'; Test 'replace' $theme $box $bar; BoxKeys $box '{ESC}'
        Menu 'Text/Character Panel'; $box = Opened 'Characters' 'OxiedPanel'; Test 'characters' $theme $box $ground; BoxKeys $box '{ESC}'
        Test 'main window' $theme $main $ground
        $menu = TabMenu 0; (Picture "look-$theme-tab-menu" $menu).Dispose(); [Windows.Forms.SendKeys]::SendWait('{ESC}'); Start-Sleep -Milliseconds 150
    }
    Chord $Ctrl 0x46; $box = Opened 'Find and Replace'; Theme 1; Test 'find while the theme changes' 'light' $box '#DADADA'
    Theme 0; Test 'find while the theme changes' 'dark' $box '#2A2F31'; BoxKeys $box '{ESC}'
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)"; try { (Picture "$([IO.Path]::GetFileNameWithoutExtension($PSCommandPath))-failed").Dispose() } catch {} }
finally {
    if ($null -eq $before) { Remove-ItemProperty $key AppsUseLightTheme -ErrorAction SilentlyContinue } else { Set-ItemProperty $key AppsUseLightTheme $before -Type DWord }
    if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() }
}
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
