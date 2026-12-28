# For one run only: what the version on GitHub does with the same clicks.
$ErrorActionPreference = 'Stop'
$exe = "$env:ProgramFiles\Jambatan\jambatan.exe"
. "$PSScriptRoot\clicks.ps1"
Invoke-WebRequest https://github.com/Qwertyysl/JambatanPrinter/releases/download/0.0.2/Jambatan-Setup.exe -OutFile old.exe
foreach ($s in 'old.exe', 'dist\Jambatan-Setup.exe') {
    "==== $s $((Get-FileHash $s).Hash.Substring(0, 12))"
    Start-Process (Resolve-Path $s) -ArgumentList '/S' -Wait
    if (-not (Get-CimInstance Win32_Process -Filter "Name='jambatan.exe'" | Where-Object CommandLine -match ' background')) { Start-Process $exe -ArgumentList background }
    Start-Sleep 8
    "  version $((Get-Item $exe).VersionInfo.ProductVersion)"
    Find-Icon
    Click 6 400
    $null = Most 10
}
