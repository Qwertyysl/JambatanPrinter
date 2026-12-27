# Stands for a computer where WMI does not answer: whoever asks it waits for
# ever. Freezes its process for as long as `$test` runs.
Add-Type -Namespace W -Name Nt -MemberDefinition '[DllImport("ntdll.dll")] public static extern int NtSuspendProcess(IntPtr h); [DllImport("ntdll.dll")] public static extern int NtResumeProcess(IntPtr h);'
function Without-Wmi($test) {
    Start-Service Winmgmt
    $id = (sc.exe queryex Winmgmt | Select-String 'PID\s*:\s*(\d+)').Matches[0].Groups[1].Value
    Write-Host "  in the process of WMI: $((tasklist.exe /svc /fi "PID eq $id" /fo csv /nh) -join ' ')"
    [Diagnostics.Process]::EnterDebugMode()
    $p = Get-Process -Id $id
    [W.Nt]::NtSuspendProcess($p.Handle) | Out-Null
    try { & $test } finally { [W.Nt]::NtResumeProcess($p.Handle) | Out-Null }
}
