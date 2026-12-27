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

$env:RUST_LOG = 'jambatan=info,jambatan_agent=debug'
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
    # Another queue of the same kind without Jambatan, to compare with.
    $raw = Start-Job {
        $l = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 9100); $l.Start(); $n = 0
        while ($true) { $c = $l.AcceptTcpClient(); $m = [IO.MemoryStream]::new(); $c.GetStream().CopyTo($m); $c.Close(); if ($m.Length) { $n++; $n } }
    }
    Add-PrinterDriver -Name 'Microsoft PS Class Driver'
    Add-PrinterPort -Name net9100 -PrinterHostAddress 127.0.0.1 -PortNumber 9100
    Add-Printer -Name 'Not ours' -DriverName 'Microsoft PS Class Driver' -PortName net9100
    function Row($name, $what) {
        $from = Get-Date
        1..400 | ForEach-Object { "Page $_" | Out-Printer -Name $name }
        for ($i = 0; $i -lt 60 -and (Get-PrintJob -PrinterName $name); $i++) { Start-Sleep 1 }
        Start-Sleep 5
        $e = Get-WinEvent -FilterHashtable @{ LogName = 'Microsoft-Windows-PrintService/Operational'; StartTime = $from } -ErrorAction SilentlyContinue | Where-Object { $_.Message -match [regex]::Escape($name) -or $_.Id -in 800, 801, 805 }
        "$what`: printed $(@($e | Where-Object Id -eq 307).Count), deleted by Windows $(@($e | Where-Object Id -eq 310).Count), $([int]((Get-Date) - $from).TotalSeconds) s"
    }
    $before = (Get-ChildItem "$dir\paper").Count
    Row $q.Name 'as Windows makes it'
    "  arrived $((Get-ChildItem "$dir\paper").Count - $before)"
    Row 'Not ours' 'without Jambatan'
    "  arrived $(@(Receive-Job $raw).Count)"
    rundll32.exe printui.dll,PrintUIEntry /Xs /n "$($q.Name)" attributes +Queued | Out-Null
    Start-Sleep 3
    Get-CimInstance Win32_Printer | Format-Table Name, Queued, DoCompleteFirst, Attributes
    $before = (Get-ChildItem "$dir\paper").Count
    Row $q.Name 'printing after spooling'
    "  arrived $((Get-ChildItem "$dir\paper").Count - $before)"
}
Get-ChildItem "$dir\paper" -Recurse -File -ErrorAction SilentlyContinue | ForEach-Object { "$($_.FullName) $($_.Length)"; if ($_.Name -eq 'job.json') { Get-Content $_ } }
Stop-Process $p
'==== requests from Windows'
Get-Content "$out\loop.err" | ForEach-Object { ($_ -replace 'IppAttribute \{ name: BoundedString \{ inner: ', '' -replace 'BoundedString \{ inner: ', '') } | ForEach-Object { $_.Substring(0, [Math]::Min(2500, $_.Length)) } | Select-Object -First 80
Get-WinEvent -LogName 'Microsoft-Windows-PrintService/Admin' -MaxEvents 15 -ErrorAction SilentlyContinue | Format-List Message
$sheets = (Get-ChildItem "$dir\paper" -ErrorAction SilentlyContinue).Count
if (-not $q) { throw 'Windows did not add the printer' }
if ($noPort) { throw "no port: $($noPort.Name)" }
if ($sheets -lt 4) { throw "only $sheets of 4 jobs arrived" }
