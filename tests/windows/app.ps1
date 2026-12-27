# Installs Jambatan as a user would, prints from a second device through the
# service, and removes it again.
$ErrorActionPreference = 'Stop'
$out = Join-Path (Get-Location) 'out'
New-Item -ItemType Directory -Force "$out\two" | Out-Null
$exe = "$env:ProgramFiles\Jambatan\jambatan.exe"
$failed = @()
function Check($name, $ok) { "$(if ($ok) { 'ok    ' } else { 'FAILED' }) $name"; if (-not $ok) { $script:failed += $name } }
function Jambatan {
    Start-Process $exe -ArgumentList $args -Wait -NoNewWindow -RedirectStandardOutput "$out\cli.txt" -RedirectStandardError "$out\cli-err.txt"
    Get-Content "$out\cli-err.txt" | ForEach-Object { Write-Host "  $_" }
    Get-Content "$out\cli.txt" -Raw
}
function Wait-Until($seconds, $test) { for ($i = 0; $i -lt $seconds; $i++) { if (& $test) { return $true }; Start-Sleep 1 }; $false }

Set-Service Spooler -StartupType Automatic; Start-Service Spooler
Add-PrinterDriver -Name 'Microsoft PS Class Driver'
# A printer on the network, as Windows sees it.
$net = Start-Job -ArgumentList "$out\real.ps" {
    param($file)
    $l = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 9100); $l.Start()
    while ($true) { $c = $l.AcceptTcpClient(); $f = [IO.File]::Open($file, 'Append'); $c.GetStream().CopyTo($f); $f.Close(); $c.Close() }
}
Add-PrinterPort -Name net9100 -PrinterHostAddress 127.0.0.1 -PortNumber 9100
Add-Printer -Name 'Kaunter PS' -DriverName 'Microsoft PS Class Driver' -PortName net9100

'==== install'
Start-Process (Resolve-Path 'dist\Jambatan-Setup.exe') -ArgumentList '/S' -Wait
Check 'service runs' (Wait-Until 20 { (Get-Service Jambatan -ErrorAction SilentlyContinue).Status -eq 'Running' })
$rule = Get-NetFirewallRule -DisplayName Jambatan -ErrorAction SilentlyContinue
Check 'firewall rule for every kind of network' ($rule -and "$($rule.Profile)" -in 'Any', 'Domain, Private, Public')
Check 'answers' (Wait-Until 20 { (Jambatan status) -match '"is_host": true' })
$id = (Jambatan status | ConvertFrom-Json).id
Jambatan call host.printers | Set-Content "$out\printers.json"
$printers = Get-Content "$out\printers.json" -Raw | ConvertFrom-Json
$printers | ForEach-Object { "  $($_.name): shared $($_.shared), $($_.caps.media.Count) papers, $($_.caps.features.Count) settings" }
Check 'service sees the printer' ($printers.name -contains 'Kaunter PS')
'==== rights'
icacls "$env:ProgramData\Jambatan"; icacls "$env:ProgramData\Jambatan\key"; icacls "$env:ProgramData\Jambatan\local-token"
$acl = (icacls "$env:ProgramData\Jambatan\key") -join ' '
Check 'only the system and administrators read the key' ($acl -notmatch 'Users|Everyone|INTERACTIVE|Authenticated')

'==== second device'
$link = (Jambatan link).Trim()
$i = [Diagnostics.ProcessStartInfo]::new((Resolve-Path 'target\debug\examples\node.exe'))
$i.ArgumentList.Add("$out\two"); $i.ArgumentList.Add('Second PC'); $i.ArgumentList.Add('client')
$i.RedirectStandardInput = $true; $i.RedirectStandardOutput = $true; $i.UseShellExecute = $false
$two = [Diagnostics.Process]::Start($i)
function Ask($line) {
    $two.StandardInput.WriteLine($line)
    while ($true) { $l = $two.StandardOutput.ReadLine(); if ($null -eq $l) { throw 'the second device stopped' }; if ($l -match '^[=!] ') { return $l } }
}
Ask "client.pair $(@{ target = $link } | ConvertTo-Json -Compress)"
$h = $null
Check 'second device is let in and sees the printer' (Wait-Until 30 { $script:h = ((Ask 'client.hosts').Substring(2) | ConvertFrom-Json); $h[0].printers.info.name -contains 'Kaunter PS' })
$p = $h[0].printers | Where-Object { $_.info.name -eq 'Kaunter PS' }
$c = '1 0 0 rg 72 698 72 72 re f'
$objs = '<< /Type /Catalog /Pages 2 0 R >>', '<< /Type /Pages /Kids [3 0 R] /Count 1 >>', '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << >> >>', "<< /Length $($c.Length) >>`nstream`n$c`nendstream"
$s = "%PDF-1.4`n"; $n = 0; foreach ($o in $objs) { $n++; $s += "$n 0 obj`n$o`nendobj`n" }; $s += "trailer << /Size 5 /Root 1 0 R >>`n%%EOF`n"
[IO.File]::WriteAllBytes("$out\a4.pdf", [Text.Encoding]::ASCII.GetBytes($s))
function Send { Ask "client.print $(@{ host_id = $h[0].id; printer_id = $p.info.id; path = "$out\a4.pdf" } | ConvertTo-Json -Compress)" }
function States { ((Ask 'client.jobs').Substring(2) | ConvertFrom-Json) | ForEach-Object { $_.state } }
Send | Out-Null
Check 'a job from the second device is printed by the service' (Wait-Until 40 { @(States | Where-Object { $_ -eq 'done' }).Count -eq 1 })
Check 'the driver made output' ((Test-Path "$out\real.ps") -and (Get-Item "$out\real.ps").Length -gt 1000)

'==== this computer uses the printer of another one'
"Windows $([Environment]::OSVersion.Version), Add-Printer: $((Get-Command Add-Printer).Parameters.Keys -join ' ')"
$token = Get-Content "$env:ProgramData\Jambatan\local-token" -Raw
function Api($method, $p) {
    $r = Invoke-RestMethod "http://127.0.0.1:47632/api/$method" -Method Post -Headers @{ Authorization = "Bearer $token" } -ContentType 'application/json' -Body (ConvertTo-Json $p -Compress -Depth 9) -TimeoutSec 170
    if ($r.error) { Write-Host "  $method`: $($r.error)" }
    , $r.ok
}
$i = [Diagnostics.ProcessStartInfo]::new((Resolve-Path 'target\debug\examples\node.exe'))
$i.ArgumentList.Add("$out\office"); $i.ArgumentList.Add('Office PC'); $i.ArgumentList.Add('host')
$i.RedirectStandardInput = $true; $i.RedirectStandardOutput = $true; $i.UseShellExecute = $false
$office = [Diagnostics.Process]::Start($i)
$office.StandardInput.WriteLine('host.pair_begin')
$link = ($office.StandardOutput.ReadLine().Substring(2) | ConvertFrom-Json).link
Api 'client.pair' @{ target = $link } | Out-Null
$h = $null
Check 'sees the printers of the other computer' (Wait-Until 30 { $script:h = (Api 'client.hosts')[0]; $h.printers.Count -gt 0 })
$p = $h.printers | Where-Object { $_.info.name -like '*Colour*' } | Select-Object -First 1
$clock = [Diagnostics.Stopwatch]::StartNew()
$q = Api 'queue.add' @{ host_id = $h.id; printer_id = $p.info.id }
"  added in $([int]$clock.Elapsed.TotalSeconds) s: $($q | ConvertTo-Json -Compress)"
Get-Printer | Format-Table Name, DriverName, PortName, Shared
$there = [bool](Get-Printer -Name $q.os_name -ErrorAction SilentlyContinue)
Check 'the printer is on the list of Windows' $there
if ($there) {
    'Hello from an ordinary program' | Out-Printer -Name $q.os_name
    Check 'an ordinary program prints on the other computer' (Wait-Until 60 { (Get-ChildItem "$out\office\paper" -ErrorAction SilentlyContinue).Count -ge 1 })
    Get-ChildItem "$out\office\paper" -Recurse -File -ErrorAction SilentlyContinue | ForEach-Object { "  $($_.Name) $($_.Length)" }
    Start-Sleep 7
    Check 'it is not shared onwards' (-not ((Api 'host.printers') | Where-Object { $_.info.name -eq $q.os_name -and $_.shareable }))
}

'==== the service is killed'
Get-CimInstance Win32_Service -Filter "Name='Jambatan'" | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }
Send | Out-Null
Check 'the service comes back and prints the waiting job' (Wait-Until 60 { @(States | Where-Object { $_ -eq 'done' }).Count -eq 2 })
Ask 'client.jobs'
$two.Kill()
Stop-Job $net

'==== WMI does not answer'
. "$PSScriptRoot\wmi.ps1"
Stop-Service Jambatan
Without-Wmi {
    sc.exe start Jambatan | Out-Null
    Check 'on the network without WMI' (Wait-Until 15 { (Jambatan status) -match '"online": true' })
    Check 'reads the printers without WMI' (Wait-Until 15 { (Jambatan call host.printers) -match 'Kaunter PS' })
}

'==== window'
Start-Process $exe
Start-Sleep 12
Check 'the window belongs to the same computer' ((Jambatan status | ConvertFrom-Json).id -eq $id)
Check 'the problem report tells about the printers' ((Jambatan call problems) -match 'Kaunter PS')
Check 'window is open' ([bool](Get-Process jambatan -ErrorAction SilentlyContinue | Where-Object MainWindowTitle -eq 'Jambatan'))
Get-Process jambatan -ErrorAction SilentlyContinue | Format-Table Id, SessionId, MainWindowTitle, @{ n = 'MB'; e = { [int]($_.WorkingSet64 / 1MB) } }, @{ n = 'private MB'; e = { [int]($_.PrivateMemorySize64 / 1MB) } }, CPU
try {
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $m = [Drawing.Bitmap]::new($b.Width, $b.Height)
    [Drawing.Graphics]::FromImage($m).CopyFromScreen(0, 0, 0, 0, $m.Size)
    $m.Save("$out\window.png")
} catch { "no picture: $_" }

'==== log of the service'
Get-Content "$env:ProgramData\Jambatan\jambatan.log" -Tail 40
'==== remove'
# The uninstaller continues in a copy of itself; this keeps it in place.
Start-Process "$env:ProgramFiles\Jambatan\uninstall.exe" -ArgumentList '/S', "_?=$env:ProgramFiles\Jambatan" -Wait
Check 'service is gone' (-not (Get-Service Jambatan -ErrorAction SilentlyContinue))
Check 'program is gone' (-not (Test-Path $exe))
Check 'settings are kept' (Test-Path "$env:ProgramData\Jambatan\config.json")
$office.Kill()
Remove-Item "$out\two" -Recurse -Force
if ($failed) { throw "failed: $($failed -join ', ')" }
