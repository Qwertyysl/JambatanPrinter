# Installs Jambatan as a user would, prints from a second device through the
# service, and removes it again.
$ErrorActionPreference = 'Stop'
$out = Join-Path (Get-Location) 'out'
New-Item -ItemType Directory -Force "$out\two" | Out-Null
$exe = "$env:ProgramFiles\Jambatan\jambatan.exe"
$failed = @()
$asked = 0
function Check($name, $ok) { "$(if ($ok) { 'ok    ' } else { 'FAILED' }) $name"; if (-not $ok) { $script:failed += $name } }
function Jambatan {
    # Not -Wait: that also waits for the icon next to the clock, which a command
    # starts when it comes while the service is changing its role, and which stays.
    # The icon may keep these files open, so every command gets its own.
    $text = "$out\cli-$(++$script:asked).txt"; $errors = "$out\cli-$script:asked-err.txt"
    $p = Start-Process $exe -ArgumentList $args -PassThru -NoNewWindow -RedirectStandardOutput $text -RedirectStandardError $errors
    if (-not $p.WaitForExit(180000)) { $p.Kill(); Write-Host "  no answer to: $args" }
    Get-Content $errors | ForEach-Object { Write-Host "  $_" }
    Get-Content $text -Raw
}
function Api($method, $p) {
    $token = Get-Content "$env:ProgramData\Jambatan\local-token" -Raw
    $r = Invoke-RestMethod "http://127.0.0.1:47632/api/$method" -Method Post -Headers @{ Authorization = "Bearer $token" } -ContentType 'application/json' -Body (ConvertTo-Json $p -Compress -Depth 9) -TimeoutSec 170
    if ($r.error) { Write-Host "  $method`: $($r.error)" }
    $r.ok
}
function Processes($kind) { @(Get-CimInstance Win32_Process -Filter "Name='jambatan.exe'" | Where-Object { $_.CommandLine -match $kind }) }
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
$entry = Get-ItemProperty 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Jambatan'
$about = (Get-Item "$($entry.InstallLocation)\jambatan.exe").VersionInfo
"  version $($entry.DisplayVersion), publisher '$($entry.Publisher)', company '$($about.CompanyName)'"
Check 'names its maintainer' ($entry.Publisher -and $entry.Publisher -eq $about.CompanyName)
Check 'service starts with the computer' ((sc.exe qc Jambatan) -match 'AUTO_START')
Check 'icon starts with the user' ((Get-ItemProperty 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Run').Jambatan -match 'background')
Check 'shares nothing before anyone chose' (Wait-Until 20 { (Jambatan status) -match '"is_host": false' })
Api 'settings.set' @{ role = 'server' }
Check 'answers as a server' (Wait-Until 20 { (Jambatan status) -match '"is_host": true' })
Check 'knows its printers' (Wait-Until 20 { (Api 'host.printers' | Where-Object name -eq 'Kaunter PS').caps.media.Count -gt 0 })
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
Check 'second device finds the server by itself' (Wait-Until 15 { (Ask 'client.nearby') -match [Net.Dns]::GetHostName() })
python tests\windows\networks.py
Check 'the server announces itself on every network' ($LASTEXITCODE -eq 0)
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
$i = [Diagnostics.ProcessStartInfo]::new((Resolve-Path 'target\debug\examples\node.exe'))
$i.ArgumentList.Add("$out\office"); $i.ArgumentList.Add('Office PC'); $i.ArgumentList.Add('host')
$i.RedirectStandardInput = $true; $i.RedirectStandardOutput = $true; $i.UseShellExecute = $false
$office = [Diagnostics.Process]::Start($i)
$office.StandardInput.WriteLine('host.pair_begin')
$link = ($office.StandardOutput.ReadLine().Substring(2) | ConvertFrom-Json).link
$clock = [Diagnostics.Stopwatch]::StartNew()
Api 'queue.connect' @{ target = $link } | Out-Null
Check 'printers of the other computer are added by themselves' (Wait-Until 90 { @(Api 'queue.list').Count -ge 2 })
"  after $([int]$clock.Elapsed.TotalSeconds) s; refused: $(Api 'queue.refused' | ConvertTo-Json -Compress)"
$q = Api 'queue.list' | Where-Object os_name -like 'Printer Kaunter*'
Get-Printer | Format-Table Name, DriverName, PortName, Shared
if (Get-Printer -Name $q.os_name -ErrorAction SilentlyContinue) {
    'Hello from an ordinary program' | Out-Printer -Name $q.os_name
    Check 'an ordinary program prints on the other computer' (Wait-Until 60 { (Get-ChildItem "$out\office\paper" -ErrorAction SilentlyContinue).Count -ge 1 })
    $again = Api 'host.printers' | Where-Object name -eq $q.os_name
    Check 'it is known and not shared onwards' ($again -and -not $again.shareable)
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

'==== nothing to do'
Start-Process $exe -ArgumentList 'background'
Check 'no process with drivers stays' (Wait-Until 90 { (Processes ' driver ').Count -eq 0 })
Start-Sleep 30
Check 'and none was started since' ((Processes ' driver ').Count -eq 0)
Get-Process jambatan | Format-Table Id, SessionId, @{ n = 'MB'; e = { [math]::Round($_.WorkingSet64 / 1MB, 1) } }, @{ n = 'private MB'; e = { [math]::Round($_.PrivateMemorySize64 / 1MB, 1) } }, CPU, Threads

'==== window'
Start-Process $exe
Start-Sleep 12
Start-Process $exe
Start-Sleep 3
Check 'only one window' (@(Get-Process jambatan | Where-Object MainWindowTitle -eq 'Jambatan').Count -eq 1)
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
Add-Type -Namespace W -Name User -MemberDefinition '[DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int how);'
$w = Get-Process jambatan | Where-Object MainWindowTitle -eq 'Jambatan'
[W.User]::ShowWindow($w.MainWindowHandle, 6) | Out-Null
Check 'minimised, the window ends' ($w.WaitForExit(10000))
Check 'and the icon stays' ((Processes ' background').Count -eq 1)

. "$PSScriptRoot\clicks.ps1"
'==== clicks on the icon'
Find-Icon
Click 15 60
$w, $o = Most 13
Check 'fifteen fast clicks open one window' ($w -eq 1 -and (Windows).Count -eq 1)
if (Reachable) { Check 'and start one program' ($o -eq 1) }
$first = @(Windows).Id
Click 10 200
$w, $o = Most 4
Check 'ten more clicks keep it' ($w -eq 1 -and @(Windows).Id -eq $first)
# 6 minimises, 0x10 is the X. A click while the window goes brings it back.
$lost = 0
foreach ($how in 'minimised', 'closed') {
    foreach ($ms in 0, 0, 0, 20, 50, 100, 200, 500, 1000) {
        $h = @(Windows)[0].MainWindowHandle
        if ($how -eq 'minimised') { [W.Tray]::ShowWindow($h, 6) | Out-Null } else { [W.Tray]::PostMessage($h, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null }
        Start-Sleep -Milliseconds $ms; Click 1 0
        $n = 0; for ($i = 0; $i -lt 12; $i++) { Start-Sleep -Milliseconds 500; $n = (Windows).Count; if ($n -gt 1) { break } }
        if ($n -ne 1) { "  $n windows after a click $ms ms after it was $how"; $lost++; if (-not $n) { Start-Process $exe; Start-Sleep 5 } }
    }
}
Check 'a click while the window goes brings it back' ($lost -eq 0)
[W.Tray]::ShowWindow(@(Windows)[0].MainWindowHandle, 6) | Out-Null; Start-Sleep 3
1..8 | ForEach-Object { Start-Process $exe }
$w, $o = Most 13
Check 'eight starts from the menu open one window' ($w -eq 1 -and (Windows).Count -eq 1)
Check 'and the others end' ((Openers) -eq 1)
Check 'it opens again' (Wait-Until 15 { [bool](Get-Process jambatan | Where-Object MainWindowTitle -eq 'Jambatan') })

'==== installed again, as an update of a version without the choice'
$c = Get-Content "$env:ProgramData\Jambatan\config.json" -Raw | ConvertFrom-Json
Stop-Service Jambatan
$c.PSObject.Properties.Remove('role'); $c | ConvertTo-Json -Depth 9 | Set-Content "$env:ProgramData\Jambatan\config.json"
# Somebody looks at the service, so Windows could not delete and make it anew.
$look = (Get-Service Jambatan).ServiceHandle
Start-Process (Resolve-Path 'dist\Jambatan-Setup.exe') -ArgumentList '/S' -Wait
Check 'still a server, and the same one' (Wait-Until 20 { $n = Jambatan status | ConvertFrom-Json; $n.is_host -and $n.id -eq $id })
$look.Dispose()

'==== a new version'
if ($env:JAMBATAN_TEST_UPDATES) {
    # This build looks for releases here and trusts the key made for this run.
    New-Item -ItemType Directory -Force "$out\release" | Out-Null
    Copy-Item dist\Jambatan-Setup.exe "$out\release"
    'not a real one' | Set-Content "$out\release\Jambatan.apk"
    python installer\sign.py "$out\release" 9.9.9 key.pem
    $server = Start-Process python -ArgumentList 'tests\release_server.py', "$out\release", '8099' -PassThru -WindowStyle Hidden
    Check 'finds the release' (Wait-Until 10 { (Api 'update.check').newer -eq '9.9.9' })
    $before = @(Get-Process jambatan).Id
    Start-Process $exe -ArgumentList 'update'
    Check 'the service, the icon and the window are new' (Wait-Until 60 {
        $new = Get-Process jambatan -ErrorAction SilentlyContinue | Where-Object Id -notin $before
        ($new | Where-Object MainWindowTitle -eq 'Jambatan') -and ($new | Where-Object SessionId -eq 0) -and (Processes ' background' | Where-Object ProcessId -in $new.Id)
    })
    Check 'nothing else has changed' (Wait-Until 20 { $n = Jambatan status | ConvertFrom-Json; $n.is_host -and $n.id -eq $id })
    Stop-Process $server
    Remove-Item "$out\release" -Recurse -Force
} else {
    $u = Api 'update.check'
    $u | ConvertTo-Json -Compress
    Check 'reads the release on GitHub' ($u -and -not $u.error)
}

'==== as a client'
Api 'settings.set' @{ role = 'client' }
Check 'shares nothing' (Wait-Until 20 { (Jambatan status) -match '"is_host": false' })
if ($q) {
    'Hello from a client' | Out-Printer -Name $q.os_name
    Check 'and prints on the other computer' (Wait-Until 60 { (Get-ChildItem "$out\office\paper").Count -ge 2 })
    # Windows asks about each job while it is taken in, and the service starts
    # anew with each role. None may be lost by that.
    '==== many prints in a row, after each change'
    wevtutil sl Microsoft-Windows-PrintService/Operational /e:true
    New-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Services\Jambatan' -Name Environment -PropertyType MultiString -Value 'JAMBATAN_LOG=warn,jambatan=info,jambatan_node=debug,jambatan_agent=debug' -Force | Out-Null
    # As 0.1.1 left it: the service puts it right when it starts.
    function Queued { (Get-CimInstance Win32_Printer | Where-Object Name -eq $q.os_name).Queued }
    Check 'Windows prints after spooling' (Queued)
    rundll32.exe printui.dll,PrintUIEntry /Xs /q /n "$($q.os_name)" attributes -Queued | Out-Null
    Check 'the setting can be taken away' (Wait-Until 10 { -not (Queued) })
    Restart-Service Jambatan
    Check 'and comes back for a printer of an older version' (Wait-Until 30 { Queued })
    function Paper { (Get-ChildItem "$out\office\paper").Count }
    $lost = 0
    for ($round = 1; $round -le 12 -and -not $lost; $round++) {
        foreach ($role in 'server', 'client') {
            Wait-Until 20 { try { Api 'settings.set' @{ role = $role }; $true } catch { $false } } | Out-Null
            Wait-Until 20 { (Jambatan status) -match "`"is_host`": $(("$($role -eq 'server')").ToLower())" } | Out-Null
        }
        $n = Paper; $from = Get-Date
        1..10 | ForEach-Object { "Round $round page $_" | Out-Printer -Name $q.os_name }
        Wait-Until 45 { (Paper) -ge $n + 10 } | Out-Null
        $came = (Paper) - $n
        "  round $round`: $came of 10 after $([int]((Get-Date) - $from).TotalSeconds) s"
        if ($came -ne 10) {
            $lost = 10 - $came
            '-- queue of Windows'
            Get-PrintJob -PrinterName $q.os_name | Format-List Id, DocumentName, JobStatus, SubmittedTime
            '-- jobs of this computer'
            Api 'client.jobs' | Select-Object -First 14 | ForEach-Object { "$($_.id) $($_.state) $($_.message) $($_.created_ms)" }
            '-- jobs of the other computer'
            $office.StandardInput.WriteLine('host.jobs')
            $office.StandardOutput.ReadLine().Substring(2) | ConvertFrom-Json | Select-Object -First 14 | ForEach-Object { "$($_.id) $($_.state) $($_.message) $($_.created_ms)" }
            '-- events of Windows'
            Get-WinEvent -FilterHashtable @{ LogName = 'Microsoft-Windows-PrintService/Operational'; StartTime = $from } -ErrorAction SilentlyContinue | Sort-Object TimeCreated | ForEach-Object { "$($_.TimeCreated.ToUniversalTime().ToString('HH:mm:ss.fff')) $($_.Id) $(($_.Message -split "`n")[0])" }
            '-- log'
            Get-Content "$env:ProgramData\Jambatan\jambatan.log" -Tail 400 | Where-Object { $_ -notmatch 'ipp request' } | ForEach-Object { $_.Substring(0, [Math]::Min(260, $_.Length)) }
        }
    }
    Check 'all of them arrive' (-not $lost)
}

'==== log of the service'
Get-Content "$env:ProgramData\Jambatan\jambatan.log" | Where-Object { $_ -notmatch ' DEBUG ' } | Select-Object -Last 40
'==== remove'
# The uninstaller continues in a copy of itself; this keeps it in place.
Start-Process "$env:ProgramFiles\Jambatan\uninstall.exe" -ArgumentList '/S', "_?=$env:ProgramFiles\Jambatan" -Wait
Check 'service is gone' (-not (Get-Service Jambatan -ErrorAction SilentlyContinue))
Check 'program is gone' (-not (Test-Path $exe))
Check 'settings are kept' (Test-Path "$env:ProgramData\Jambatan\config.json")
$office.Kill()
# Whoever does without the service and the firewall rule keeps it that way.
Start-Process (Resolve-Path 'dist\Jambatan-Setup.exe') -ArgumentList '/S /UPDATE' -Wait
Check 'an update adds no service' ((Test-Path $exe) -and -not (Get-Service Jambatan -ErrorAction SilentlyContinue))
Check 'and no firewall rule' (-not (Get-NetFirewallRule -DisplayName Jambatan -ErrorAction SilentlyContinue))
Start-Process "$env:ProgramFiles\Jambatan\uninstall.exe" -ArgumentList '/S', "_?=$env:ProgramFiles\Jambatan" -Wait
Remove-Item "$out\two" -Recurse -Force
if ($failed) { throw "failed: $($failed -join ', ')" }
