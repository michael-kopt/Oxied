# Runs vmrun against the test machine, with a time limit.
#   . vm.ps1; Vm 20 listSnapshots      Guest 30 listProcessesInGuest
# What is special to this computer is not in the repository:
#   local\vm.psd1      @{ VmRun = '...\vmrun.exe'; Vmx = '...\machine.vmx'; Pwsh = '...\pwsh.exe in the machine' }
#   local\vm-key.xml   the password of the encrypted machine, and
#   local\vm-guest.xml the test account, both made with
#                      Get-Credential | Export-Clixml <file>
#                      which only this Windows account can decrypt.
$LocalRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\local'))
$Vm = Import-PowerShellDataFile "$LocalRoot\vm.psd1"
$VmRun = $Vm.VmRun; $VmFile = $Vm.Vmx
$VmKey = (Import-Clixml "$LocalRoot\vm-key.xml").GetNetworkCredential().Password
$VmUser = (Import-Clixml "$LocalRoot\vm-guest.xml").GetNetworkCredential()
function Invoke-VmRun([int]$Seconds,[string[]]$List) {
    $i=[Diagnostics.ProcessStartInfo]::new($VmRun); $i.UseShellExecute=$false; $i.RedirectStandardOutput=$true; $i.RedirectStandardError=$true; $i.CreateNoWindow=$true
    foreach($a in $List){$i.ArgumentList.Add($a)}
    $q=[Diagnostics.Process]::Start($i); $o=$q.StandardOutput.ReadToEndAsync(); $e=$q.StandardError.ReadToEndAsync()
    if(-not $q.WaitForExit($Seconds*1000)){ $q.Kill(); $script:VmExit=-1; return "TIMEOUT after $Seconds s" }
    $script:VmExit=$q.ExitCode; ($o.Result+$e.Result).Trim()
}
function Vm([int]$Seconds,[string]$Verb) { Invoke-VmRun $Seconds (@('-T','ws','-vp',$VmKey,$Verb,$VmFile)+$args) }
function Guest([int]$Seconds,[string]$Verb) { Invoke-VmRun $Seconds (@('-T','ws','-vp',$VmKey,'-gu',$VmUser.UserName,'-gp',$VmUser.Password,$Verb,$VmFile)+$args) }
# Turns the machine on, without a window on this PC, and waits until its desktop
# is there. Nothing reads what vmrun prints here: the machine would keep that
# open, and the wait endless.
function Start-TestVm([int]$Seconds = 120) {
    $sw=[Diagnostics.Stopwatch]::StartNew(); $asked=-60
    do {
        # Right after the power went, VMware can ignore a start. So ask again.
        if ((Invoke-VmRun 20 @('-T','ws','list')) -notmatch [regex]::Escape($VmFile) -and $sw.Elapsed.TotalSeconds - $asked -gt 25) {
            $asked=$sw.Elapsed.TotalSeconds
            $i=[Diagnostics.ProcessStartInfo]::new($VmRun); $i.UseShellExecute=$true; $i.WindowStyle='Hidden'
            foreach($a in '-T','ws','-vp',$VmKey,'start',$VmFile,'nogui'){$i.ArgumentList.Add($a)}
            [void][Diagnostics.Process]::Start($i)
        }
        Start-Sleep 3; $r = Guest 20 listProcessesInGuest
    } while (($VmExit -or $r -notmatch 'explorer\.exe') -and $sw.Elapsed.TotalSeconds -lt $Seconds)
    if ($VmExit -or $r -notmatch 'explorer\.exe') { throw "the machine is not ready after $Seconds s" }
}
