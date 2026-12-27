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

& $tool list
foreach ($p in Get-Printer) {
    "==== capabilities of $($p.Name)"
    & $tool caps $p.Name | Tee-Object "$out\caps-$($p.Name -replace '\W','_').json"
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
Run 'receipt with its own size' $pdf "$out\receipt.pdf" '{"media_from_document":true}' "$out\r-receipt.pdf"
Run 'two copies' $pdf "$out\a4.pdf" '{"copies":2}' "$out\r-copies.pdf"
if ($failed) { throw "failed: $($failed -join ', ')" }
