# Prints through the real Windows spooler and checks the paper that comes out.
$ErrorActionPreference = 'Stop'
$out = Join-Path (Get-Location) 'out'
New-Item -ItemType Directory -Force $out | Out-Null
$tool = 'target\debug\examples\print.exe'

Set-Service Spooler -StartupType Automatic
Start-Service Spooler
Get-CimInstance Win32_OperatingSystem | Format-List Caption, Version
Get-Printer | Format-Table Name, DriverName, PortName, Type
Get-PrinterDriver | Format-Table Name, MajorVersion
Get-WindowsOptionalFeature -Online | Where-Object FeatureName -like '*Print*' | Format-Table FeatureName, State

if (-not (Get-Printer -Name 'Microsoft Print to PDF' -ErrorAction SilentlyContinue)) {
    Enable-WindowsOptionalFeature -Online -FeatureName Printing-PrintToPDFServices-Features -NoRestart -ErrorAction Continue
}

function New-Pdf($path, $w, $h, $content) {
    $objs = @(
        '<< /Type /Catalog /Pages 2 0 R >>',
        '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 $w $h] /Contents 4 0 R /Resources << >> >>",
        "<< /Length $($content.Length) >>`nstream`n$content`nendstream")
    $s = "%PDF-1.4`n"; $at = @()
    for ($i = 0; $i -lt 4; $i++) { $at += $s.Length; $s += "$($i+1) 0 obj`n$($objs[$i])`nendobj`n" }
    $x = $s.Length
    $s += "xref`n0 5`n0000000000 65535 f `n" + (($at | ForEach-Object { '{0:D10} 00000 n ' -f $_ }) -join "`n") + "`ntrailer << /Size 5 /Root 1 0 R >>`nstartxref`n$x`n%%EOF`n"
    [IO.File]::WriteAllBytes($path, [Text.Encoding]::ASCII.GetBytes($s))
}
New-Pdf "$out\a4.pdf" 595 842 '1 0 0 rg 72 698 72 72 re f 0 0 1 RG 4 w 0 0 m 595 842 l S'
New-Pdf "$out\receipt.pdf" 226.77 566.93 '0 0 1 rg 20 500 60 40 re f 0 g 20 100 100 100 re f'

# Drivers that ship with Windows, printing into files.
'==== printer drivers in the driver store'
Get-WindowsDriver -Online -All | Where-Object ClassName -eq 'Printer' | Format-Table OriginalFileName, Driver
Get-ChildItem C:\Windows\INF\*pr*.inf | Where-Object { Select-String -Path $_ -Pattern 'Class\s*=\s*Printer' -Quiet } | ForEach-Object Name
$extra = @{}
foreach ($d in 'Generic / Text Only', 'Microsoft PS Class Driver', 'Microsoft PCL6 Class Driver', 'Microsoft PWG Raster Class Driver', 'Microsoft Office Finisher Class Driver', 'MS Publisher Color Printer', 'MS Publisher Imagesetter', 'Microsoft OpenXPS Class Driver 2') {
    try {
        Add-PrinterDriver -Name $d
        $port = "$out\$($d -replace '\W','_').prn"
        Add-PrinterPort -Name $port
        Add-Printer -Name "T $d" -DriverName $d -PortName $port
        $extra["T $d"] = $port
        "added $d"
    } catch { "not available: $d ($($_.Exception.Message.Trim()))" }
}

& $tool list
foreach ($p in Get-Printer) {
    "==== capabilities of $($p.Name)"
    $json = & $tool caps $p.Name
    $json | Set-Content "$out\caps-$($p.Name -replace '\W','_').json"
    $c = $json -join "`n" | ConvertFrom-Json
    foreach ($f in $c.features) { "$($f.group) / $($f.name) [$($f.id)] = $($f.default): $(($f.options | ForEach-Object name) -join ' | ')" }
    "$($c.media.Count) papers; custom: $($c.custom_media | ConvertTo-Json -Compress); default: $($c.default_media | ConvertTo-Json -Compress)"
}

$failed = @()
function Run($name, $printer, $file, $settings, $output) {
    "==== $name"
    & $tool $printer $file $settings $output
    if ($LASTEXITCODE -ne 0) { $script:failed += $name }
    for ($i = 0; $i -lt 40 -and -not ((Test-Path $output) -and (Get-Item $output).Length -gt 0); $i++) { Start-Sleep -Milliseconds 250 }
    if (Test-Path $output) { Get-Item $output | Format-Table Name, Length } else { $script:failed += "$name (no output)" }
}
$pdf = 'Microsoft Print to PDF'
Run 'A4 as set on the host' $pdf "$out\a4.pdf" '{}' "$out\r-default.pdf"
Run 'A4 on A4 paper' $pdf "$out\a4.pdf" '{"media":{"w_um":210000,"h_um":297000}}' "$out\r-a4.pdf"
Run 'mono' $pdf "$out\a4.pdf" '{"features":{"color":"mono"}}' "$out\r-mono.pdf"
# This driver has named papers only. It must say so, not print on the wrong one.
$caps = Get-Content "$out\caps-Microsoft_Print_to_PDF.json" -Raw | ConvertFrom-Json
if ($caps.custom_media) { $failed += 'Print to PDF offers sizes that it refuses' }
# So has this older one; it was seen to refuse 250 × 300 mm.
$caps = Get-Content "$out\caps-T_MS_Publisher_Color_Printer.json" -Raw | ConvertFrom-Json
if ($caps.custom_media) { $failed += 'MS Publisher Color Printer offers sizes that it refuses' }
$refused = (& $tool $pdf "$out\receipt.pdf" '{"media_from_document":true}' "$out\r-receipt.pdf" 2>&1) -join ' '
$refused
if ($refused -notmatch 'refused a paper size|custom paper sizes') { $failed += 'own size on Print to PDF is refused with the reason' }
Run 'two copies' $pdf "$out\a4.pdf" '{"copies":2}' "$out\r-copies.pdf"
foreach ($p in $extra.Keys) {
    "==== $p"
    & $tool $p "$out\a4.pdf" '{"features":{"color":"mono"}}'
    & $tool $p "$out\receipt.pdf" '{"media_from_document":true}'
    if ($p -match 'Imagesetter' -and $LASTEXITCODE -ne 0) { $failed += "$p with its own size" }
    if (Test-Path $extra[$p]) { Get-Item $extra[$p] | Format-Table Name, Length }
}

'==== how long the drivers need for long documents'
powershell -NoProfile -ExecutionPolicy Bypass -File tests/windows/long.ps1 make $out
$fast = 'target\release\examples\print.exe'
foreach ($p in @($pdf) + @($extra.Keys | Where-Object { $_ -match 'PCL6|Color' })) {
    foreach ($k in 'photos', 'text') {
        $to = "$out\long-$k.out"; Remove-Item $to, $extra[$p] -ErrorAction SilentlyContinue
        $t = Measure-Command { & $fast $p "$out\$k.pdf" '{}' $to | Out-Null }
        if ($LASTEXITCODE -ne 0) { $failed += "$k on $p" }
        "{0}: {1}, {2:N1} MB, {3:N1} s, {4:N1} MB came out" -f $p, $k, ((Get-Item "$out\$k.pdf").Length / 1MB), $t.TotalSeconds, ((Get-Item $to -ErrorAction SilentlyContinue).Length / 1MB)
        Remove-Item $to -ErrorAction SilentlyContinue
    }
}
Get-ChildItem $out | Format-Table Name, Length
if ($failed) { throw "failed: $($failed -join ', ')" }
