# Clicks on the icon next to the clock, and counts what they open. Needs $exe.
Add-Type -Namespace W -Name Tray -MemberDefinition @'
[StructLayout(LayoutKind.Sequential)] public struct Icon { public uint size; public IntPtr window; public uint id; public Guid guid; }
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string name, string title);
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint what, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int how);
[DllImport("user32.dll")] public static extern bool GetCursorPos(out long at);
[DllImport("shell32.dll")] public static extern int Shell_NotifyIconGetRect(ref Icon icon, out Guid rect);
public static int Place(IntPtr window) {
    for (uint id = 0; id < 4; id++) {
        Guid r; Icon i = new Icon(); i.size = (uint)Marshal.SizeOf(typeof(Icon)); i.window = window; i.id = id;
        if (Shell_NotifyIconGetRect(ref i, out r) == 0) return (int)id;
    }
    return -1;
}
'@
function Find-Icon {
    $script:icon = [W.Tray]::FindWindow('tray_icon_app', [NullString]::Value)
    $at = 0L
    # The program hears of a click only if Windows can say where the icon is.
    $script:reachable = $icon -ne [IntPtr]::Zero -and [W.Tray]::Place($icon) -ge 0 -and [W.Tray]::GetCursorPos([ref]$at)
    "  icon $icon, place $([W.Tray]::Place($icon)), explorer $(@(Get-Process explorer -ErrorAction SilentlyContinue).Count); clicks arrive: $reachable"
    if (-not $reachable) { '  starts the program instead of clicking' }
}
function Reachable { $script:reachable }
# What Windows tells the program when somebody clicks its icon.
function Click($times, $ms) {
    for ($n = 0; $n -lt $times; $n++) {
        if ($reachable) { foreach ($l in 0x201, 0x202) { [W.Tray]::PostMessage($icon, 6002, [IntPtr]::Zero, [IntPtr]$l) | Out-Null } } else { Start-Process $exe -ArgumentList 'window' }
        Start-Sleep -Milliseconds $ms
    }
}
function Windows { @(Get-Process jambatan -ErrorAction SilentlyContinue | Where-Object MainWindowTitle -eq 'Jambatan') }
function Openers { @(Get-CimInstance Win32_Process -Filter "Name='jambatan.exe'" | Where-Object { $_.CommandLine -match 'jambatan.exe"?\s+window|jambatan.exe"?\s*$' }).Count }
# The most there were at one time, looking for some seconds.
function Most($seconds) {
    $w = 0; $o = 0; $end = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $end) { $w = [Math]::Max($w, (Windows).Count); $o = [Math]::Max($o, (Openers)); Start-Sleep -Milliseconds 100 }
    "  at most $w windows and $o programs that open one" | Write-Host
    $w, $o
}
