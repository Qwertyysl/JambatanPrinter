# Temporary: what does the installer of before do when WMI hangs?
$exe = "$env:ProgramFiles\Jambatan\jambatan.exe"
Set-Service Spooler -StartupType Automatic; Start-Service Spooler
Add-Type -Namespace W -Name Nt -MemberDefinition '[DllImport("ntdll.dll")] public static extern int NtSuspendProcess(IntPtr h); [DllImport("ntdll.dll")] public static extern int NtResumeProcess(IntPtr h);'
$wmi = (sc.exe queryex Winmgmt | Select-String 'PID\s*:\s*(\d+)').Matches[0].Groups[1].Value
[Diagnostics.Process]::EnterDebugMode()
$wmi = Get-Process -Id $wmi
"suspended: $([W.Nt]::NtSuspendProcess($wmi.Handle))"
Start-Process (Resolve-Path 'dist\Jambatan-Setup.exe') -ArgumentList '/S' -Wait
foreach ($s in 5, 20, 30) {
    Start-Sleep $s
    "---- after $s more seconds"
    foreach ($m in 'status', 'host.printers') {
        $p = Start-Process $exe -ArgumentList 'call', $m -NoNewWindow -PassThru -RedirectStandardOutput o.txt -RedirectStandardError e.txt
        if (-not $p.WaitForExit(20000)) { $p.Kill(); "$m does not answer" }
        $t = "$(Get-Content o.txt -Raw)$(Get-Content e.txt -Raw)"; $t.Substring(0, [Math]::Min(700, $t.Length))
    }
}
"resumed: $([W.Nt]::NtResumeProcess($wmi.Handle))"
Get-Content "$env:ProgramData\Jambatan\jambatan.log"
Start-Process "$env:ProgramFiles\Jambatan\uninstall.exe" -ArgumentList '/S', "_?=$env:ProgramFiles\Jambatan" -Wait
Remove-Item "$env:ProgramData\Jambatan" -Recurse -Force
exit 0
