# Adds our local printer to Windows with the driver that Windows brings along
# and prints to it. No vendor driver is involved.
$ErrorActionPreference = 'Continue'
$out = Join-Path (Get-Location) 'out'
$dir = Join-Path $out 'loop'
New-Item -ItemType Directory -Force $dir | Out-Null
$tool = 'target\debug\examples\print.exe'
Set-Service Spooler -StartupType Automatic; Start-Service Spooler
Get-WindowsOptionalFeature -Online | Where-Object FeatureName -like '*Print*' | Format-Table FeatureName, State
Get-PrinterDriver | Format-Table Name, MajorVersion
Get-Service *print*, *ipp*, *spool* | Format-Table Name, Status

$env:RUST_LOG = 'jambatan=info,jambatan_agent=trace'
$p = Start-Process 'target\debug\examples\loopback.exe' -ArgumentList $dir, 'add' -PassThru -NoNewWindow -RedirectStandardOutput "$out\loop.out" -RedirectStandardError "$out\loop.err"
for ($i = 0; $i -lt 600 -and -not (Select-String -Path "$out\loop.out" -Pattern '^ready' -Quiet); $i++) { Start-Sleep -Milliseconds 500 }
'==== what the agent said'; Get-Content "$out\loop.out"
'==== printers'; Get-Printer | Format-List Name, DriverName, PortName, Type, PrinterStatus
Get-PrinterPort | Format-Table Name, Description, PortMonitor
$noPort = Get-Printer | Where-Object { $_.Name -like '*Kaunter*' -and -not (Get-PrinterPort -Name $_.PortName -ErrorAction SilentlyContinue) }
$ours = Get-Printer | Where-Object { $_.Name -like 'Virtual*' -or $_.Name -like '*Kaunter*' }
New-Item -ItemType Directory -Force "$out\t" | Out-Null
$pdf = "$out\t\a4.pdf"
$c = '1 0 0 rg 72 698 72 72 re f'
$objs = '<< /Type /Catalog /Pages 2 0 R >>', '<< /Type /Pages /Kids [3 0 R] /Count 1 >>', '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << >> >>', "<< /Length $($c.Length) >>`nstream`n$c`nendstream"
$s = "%PDF-1.4`n"; $n = 0; foreach ($o in $objs) { $n++; $s += "$n 0 obj`n$o`nendobj`n" }; $s += "trailer << /Size 5 /Root 1 0 R >>`n%%EOF`n"
[IO.File]::WriteAllBytes($pdf, [Text.Encoding]::ASCII.GetBytes($s))
foreach ($q in $ours) {
    "==== $($q.Name)"
    $json = & $tool caps $q.Name; $json | Set-Content "$out\caps-$($q.Name -replace '\W','_').json"
    $k = $json -join "`n" | ConvertFrom-Json
    foreach ($f in $k.features) { "$($f.name) [$($f.id)] = $($f.default): $(($f.options | ForEach-Object name) -join ' | ')" }
    "$($k.media.Count) papers: $(($k.media | ForEach-Object name) -join ' | '); custom $($k.custom_media | ConvertTo-Json -Compress)"
}
$q = $ours | Where-Object Name -like '*Colour*' | Select-Object -First 1
if ($q) {
    '==== untouched, then changed, then from an ordinary program'
    & $tool $q.Name $pdf '{}'
    & $tool $q.Name $pdf '{"features":{"color":"mono","duplex":"one-sided"},"media":{"w_um":80000,"h_um":200000}}'
    & $tool $q.Name $pdf '{"features":{"color":"mono","duplex":"one-sided"}}'
    'Hello from an ordinary program' | Out-Printer -Name $q.Name
    for ($i = 0; $i -lt 60 -and (Get-ChildItem "$dir\paper" -ErrorAction SilentlyContinue).Count -lt 4; $i++) { Start-Sleep 1 }
    Get-PrintJob -PrinterName $q.Name | Format-List Id, DocumentName, JobStatus
}
if ($q) {
    '==== many short jobs in a row'
    wevtutil sl Microsoft-Windows-PrintService/Operational /e:true
    wevtutil sl Microsoft-Windows-PrintService/Operational /ms:104857600
    wevtutil sl Microsoft-Windows-PrintService/Admin /e:true
    # The same driver without Jambatan and without IPP, to compare with.
    $raw = Start-Job {
        $l = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 9100); $l.Start()
        while ($true) { $c = $l.AcceptTcpClient(); $m = [IO.MemoryStream]::new(); $c.GetStream().CopyTo($m); $c.Close(); if ($m.Length) { 1 } }
    }
    Add-PrinterPort -Name net9100 -PrinterHostAddress 127.0.0.1 -PortNumber 9100
    Add-Printer -Name 'Not ours' -DriverName $q.DriverName -PortName net9100
    $sum = @{}; $script:shown = 0
    function Arrived($name) { if ($name -eq 'Not ours') { @(Receive-Job $raw -Keep).Count } else { (Get-ChildItem "$dir\paper").Count } }
    function Row($name, $what, $jobs, [switch]$single) {
        $from = Get-Date; $before = Arrived $name
        foreach ($i in 1..$jobs) {
            "Page $i" | Out-Printer -Name $name
            if ($single) { for ($w = 0; $w -lt 200 -and (Get-PrintJob -PrinterName $name); $w++) { Start-Sleep -Milliseconds 100 } }
        }
        for ($i = 0; $i -lt 60 -and (Get-PrintJob -PrinterName $name); $i++) { Start-Sleep 1 }
        Start-Sleep 5
        $e = @(Get-WinEvent -FilterHashtable @{ LogName = 'Microsoft-Windows-PrintService/Operational'; StartTime = $from } -ErrorAction SilentlyContinue)
        $mine = $e | Where-Object { $_.Message -match [regex]::Escape($name) }
        $gone = @($mine | Where-Object Id -eq 310)
        $r = [pscustomobject]@{ jobs = $jobs; printed = @($mine | Where-Object Id -eq 307).Count; deleted = $gone.Count; arrived = (Arrived $name) - $before; seconds = [int]((Get-Date) - $from).TotalSeconds }
        "$what`: $($r | ConvertTo-Json -Compress)"
        if (-not $sum[$what]) { $sum[$what] = @() }
        $sum[$what] += $r
        foreach ($g in $gone) {
            if ($script:shown++ -ge 6) { break }
            '-- one that Windows deleted'
            $a = $g.TimeCreated.AddMilliseconds(-450); $b = $g.TimeCreated.AddMilliseconds(250)
            @($e) + @(Get-WinEvent -FilterHashtable @{ LogName = 'Microsoft-Windows-PrintService/Admin'; StartTime = $from } -ErrorAction SilentlyContinue) | Where-Object { $_ -and $_.TimeCreated -ge $a -and $_.TimeCreated -le $b } | Sort-Object TimeCreated | ForEach-Object { "$($_.TimeCreated.ToUniversalTime().ToString('HH:mm:ss.fff')) $($_.Id) $($_.Message)" }
            $ta = $a.ToUniversalTime().ToString('HH:mm:ss.fff'); $tb = $b.ToUniversalTime().ToString('HH:mm:ss.fff')
            Get-Content "$out\loop.err" | Where-Object { $_.Length -gt 23 -and $_ -match 'ipp answer|local connection' -and $_.Substring(11, 12) -ge $ta -and $_.Substring(11, 12) -le $tb } | ForEach-Object { $_.Substring(11, [Math]::Min(170, $_.Length - 11)) }
        }
    }
    function Queued($how) { rundll32.exe printui.dll,PrintUIEntry /Xs /n "$($q.Name)" attributes $how | Out-Null; Start-Sleep 3; (Get-CimInstance Win32_Printer | Where-Object Name -eq $q.Name).Queued }
    foreach ($block in 1..4) {
        Row $q.Name 'as Windows makes it' 500
        Row 'Not ours' 'same driver without Jambatan' 500
        Queued '+Queued'
        Row $q.Name 'printing after spooling' 500
        Queued '-Queued'
    }
    Row $q.Name 'one at a time' 300 -single
    '==== together'
    foreach ($k in $sum.Keys) { "$k`: " + (('jobs', 'printed', 'deleted', 'arrived' | ForEach-Object { $f = $_; "$f $(($sum[$k] | Measure-Object $f -Sum).Sum)" }) -join ', ') }
}
Get-ChildItem "$dir\paper" -Recurse -File -ErrorAction SilentlyContinue | Select-Object -First 30 | ForEach-Object { "$($_.FullName) $($_.Length)"; if ($_.Name -eq 'job.json') { Get-Content $_ } }
Stop-Process $p
'==== requests from Windows'
Get-Content "$out\loop.err" | ForEach-Object { ($_ -replace 'IppAttribute \{ name: BoundedString \{ inner: ', '' -replace 'BoundedString \{ inner: ', '') } | ForEach-Object { $_.Substring(0, [Math]::Min(2500, $_.Length)) } | Select-Object -First 80
Get-WinEvent -LogName 'Microsoft-Windows-PrintService/Admin' -MaxEvents 15 -ErrorAction SilentlyContinue | Format-List Message
$sheets = (Get-ChildItem "$dir\paper" -ErrorAction SilentlyContinue).Count
if (-not $q) { throw 'Windows did not add the printer' }
if ($noPort) { throw "no port: $($noPort.Name)" }
if ($sheets -lt 4) { throw "only $sheets of 4 jobs arrived" }
