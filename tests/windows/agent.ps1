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
    '==== long documents from an ordinary program'
    foreach ($k in 'photos', 'text') {
        $n = (Get-ChildItem "$dir\paper").Count; $t = [Diagnostics.Stopwatch]::StartNew()
        powershell -NoProfile -ExecutionPolicy Bypass -File tests/windows/long.ps1 print $q.Name $k
        $handed = $t.Elapsed.TotalSeconds
        while ((Get-ChildItem "$dir\paper").Count -le $n -and $t.Elapsed.TotalSeconds -lt 180) { Start-Sleep -Milliseconds 100 }
        $came = $t.Elapsed.TotalSeconds
        $d = Get-ChildItem "$dir\paper" | Sort-Object Name | Select-Object -Last 1 | ForEach-Object { Get-Item "$($_.FullName)\document" }
        $small = New-Object IO.MemoryStream; $z = New-Object IO.Compression.DeflateStream($small, [IO.Compression.CompressionLevel]::Fastest, $true)
        $b = [IO.File]::ReadAllBytes($d.FullName); $z.Write($b, 0, $b.Length); $z.Dispose()
        "{0}: the program was done after {1:N1} s, the other computer had it after {2:N1} s; {3:N2} MB, {4:N2} MB when packed; starts with {5}" -f $k, $handed, $came, ($b.Length / 1MB), ($small.Length / 1MB), [Text.Encoding]::ASCII.GetString($b, 0, 8)
        Copy-Item $d.FullName "$out\long-$k"
    }
}
$missing = 0
if ($q) {
    # Windows Server 2025 loses about one of 700 jobs when it prints while it
    # spools: it opens the spool file before there is one (event 372, error 2).
    '==== many short jobs in a row'
    $queued = (Get-CimInstance Win32_Printer | Where-Object Name -eq $q.Name).Queued
    "prints after spooling: $queued"
    wevtutil sl Microsoft-Windows-PrintService/Operational /e:true
    wevtutil sl Microsoft-Windows-PrintService/Operational /ms:104857600
    $before = (Get-ChildItem "$dir\paper").Count; $from = Get-Date
    1..500 | ForEach-Object { "Page $_" | Out-Printer -Name $q.Name }
    for ($i = 0; $i -lt 90 -and (Get-ChildItem "$dir\paper").Count -lt $before + 500; $i++) { Start-Sleep 1 }
    $came = (Get-ChildItem "$dir\paper").Count - $before
    "$came of 500 after $([int]((Get-Date) - $from).TotalSeconds) s"
    $missing = 500 - $came
    if ($missing) {
        Get-PrintJob -PrinterName $q.Name | Format-List Id, DocumentName, JobStatus, SubmittedTime
        $e = 'Operational', 'Admin' | ForEach-Object { Get-WinEvent -FilterHashtable @{ LogName = "Microsoft-Windows-PrintService/$_"; StartTime = $from } -ErrorAction SilentlyContinue } | Sort-Object TimeCreated
        foreach ($g in ($e | Where-Object Id -eq 310 | Select-Object -First 3)) {
            '-- one that Windows deleted'
            $a = $g.TimeCreated.AddMilliseconds(-450); $b = $g.TimeCreated.AddMilliseconds(250)
            $e | Where-Object { $_.TimeCreated -ge $a -and $_.TimeCreated -le $b } | ForEach-Object { "$($_.TimeCreated.ToUniversalTime().ToString('HH:mm:ss.fff')) $($_.Id) $($_.Message)" }
            $ta = $a.ToUniversalTime().ToString('HH:mm:ss.fff'); $tb = $b.ToUniversalTime().ToString('HH:mm:ss.fff')
            Get-Content "$out\loop.err" | Where-Object { $_.Length -gt 23 -and $_ -notmatch 'ipp request' -and $_.Substring(11, 12) -ge $ta -and $_.Substring(11, 12) -le $tb } | ForEach-Object { $_.Substring(11, [Math]::Min(170, $_.Length - 11)) }
        }
    }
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
if (-not $queued) { throw 'Windows prints while it spools' }
if ($missing) { throw "$missing jobs of a row are missing" }
