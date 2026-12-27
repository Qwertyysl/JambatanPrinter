# Temporary: what does the version of before do when WMI hangs?
. "$PSScriptRoot\wmi.ps1"
$exe = "$env:ProgramFiles\Jambatan\jambatan.exe"
Start-Service Spooler
Start-Process (Resolve-Path 'dist\Jambatan-Setup.exe') -ArgumentList '/S' -Wait
Stop-Service Jambatan
Get-Process jambatan -ErrorAction SilentlyContinue | Stop-Process -Force
Without-Wmi {
    sc.exe start Jambatan | Out-Null
    foreach ($s in 5, 20) {
        Start-Sleep $s
        "---- after $s more seconds"
        foreach ($m in 'status', 'host.printers') {
            $p = Start-Process $exe -ArgumentList 'call', $m -NoNewWindow -PassThru -RedirectStandardOutput o.txt -RedirectStandardError e.txt
            if (-not $p.WaitForExit(10000)) { $p.Kill(); "$m does not answer" }
            $t = "$(Get-Content o.txt -Raw)$(Get-Content e.txt -Raw)"; $t.Substring(0, [Math]::Min(700, $t.Length))
        }
    }
}
Get-Content "$env:ProgramData\Jambatan\jambatan.log"
exit 0
