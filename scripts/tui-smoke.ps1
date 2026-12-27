# Drives `nexthop.exe --tui` in a console window of its own: reads the
# screen, starts the relay, and quits. Used by CI, because release builds
# with the GUI have no console and must open one themselves.
#
#   pwsh scripts/tui-smoke.ps1 -Exe target\release\nexthop.exe -Log smoke.log
#
# The result goes to the log file: reading another program's console means
# leaving our own, and anything printed after that is lost.
param(
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string]$Log
)
$ErrorActionPreference = "Stop"

Add-Type -TypeDefinition @"
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;

public static class TestConsole {
    [StructLayout(LayoutKind.Sequential)]
    struct BufferInfo {
        public short Width, Height, CursorX, CursorY;
        public ushort Attributes;
        public short Left, Top, Right, Bottom, MaxWidth, MaxHeight;
    }
    [StructLayout(LayoutKind.Explicit, Size = 20)]
    struct KeyInput {
        [FieldOffset(0)] public ushort EventType;
        [FieldOffset(4)] public int KeyDown;
        [FieldOffset(8)] public ushort Repeat;
        [FieldOffset(10)] public ushort VirtualKey;
        [FieldOffset(12)] public ushort ScanCode;
        [FieldOffset(14)] public ushort Char;
        [FieldOffset(16)] public uint ControlState;
    }
    [DllImport("kernel32", SetLastError = true)] static extern bool FreeConsole();
    [DllImport("kernel32", SetLastError = true)] static extern bool AttachConsole(uint pid);
    [DllImport("kernel32", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern IntPtr CreateFileW(string name, uint access, uint share, IntPtr security,
                                     uint disposition, uint flags, IntPtr template);
    [DllImport("kernel32")] static extern bool CloseHandle(IntPtr handle);
    [DllImport("kernel32", SetLastError = true)]
    static extern bool GetConsoleScreenBufferInfo(IntPtr handle, out BufferInfo info);
    [DllImport("kernel32", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool ReadConsoleOutputCharacterW(IntPtr handle, [Out] char[] text, uint length,
                                                   uint origin, out uint read);
    [DllImport("kernel32", SetLastError = true)]
    static extern bool WriteConsoleInputW(IntPtr handle, KeyInput[] keys, uint count, out uint written);

    static void Check(bool ok, string what) {
        if (!ok) throw new Win32Exception(Marshal.GetLastWin32Error(), what);
    }
    static IntPtr Open(string name) {
        // Read and write access, shared, existing.
        IntPtr handle = CreateFileW(name, 0xC0000000, 3, IntPtr.Zero, 3, 0, IntPtr.Zero);
        Check(handle != new IntPtr(-1), "open " + name);
        return handle;
    }
    public static void Attach(int pid) {
        FreeConsole();
        Check(AttachConsole((uint)pid), "the program has no console");
    }
    public static string Screen() {
        IntPtr output = Open("CONOUT$");
        try {
            BufferInfo info;
            Check(GetConsoleScreenBufferInfo(output, out info), "screen size");
            var screen = new StringBuilder();
            var line = new char[info.Width];
            for (int y = info.Top; y <= info.Bottom; y++) {
                uint read;
                Check(ReadConsoleOutputCharacterW(output, line, (uint)line.Length, (uint)y << 16, out read), "read screen");
                screen.AppendLine(new string(line, 0, (int)read).TrimEnd());
            }
            return screen.ToString();
        } finally { CloseHandle(output); }
    }
    public static void Press(int virtualKey, char c) {
        var keys = new KeyInput[2];
        for (int i = 0; i < 2; i++) {
            keys[i].EventType = 1;
            keys[i].KeyDown = 1 - i;
            keys[i].Repeat = 1;
            keys[i].VirtualKey = (ushort)virtualKey;
            keys[i].Char = c;
        }
        IntPtr input = Open("CONIN$");
        try {
            uint written;
            Check(WriteConsoleInputW(input, keys, 2, out written), "press key");
        } finally { CloseHandle(input); }
    }
}
"@

$dir = Join-Path ([IO.Path]::GetTempPath()) "nexthop-tui-smoke-$PID"
New-Item -ItemType Directory $dir | Out-Null
$config = Join-Path $dir "nexthop.toml"
@"
[general]
[source]
protocol = "udp"
mode = "server"
address = "127.0.0.1:0"
[[destinations]]
protocol = "udp"
mode = "client"
address = "127.0.0.1:9"
"@ | Set-Content $config

$process = Start-Process $Exe -ArgumentList "--tui", "--config", "`"$config`"" -PassThru
$null = $process.Handle # keeps the exit code available after it ends

function Wait-ForText($text) {
    $screen = ""
    foreach ($attempt in 1..60) {
        if ($process.HasExited) { throw "exited early with code $($process.ExitCode)" }
        try {
            [TestConsole]::Attach($process.Id)
            $screen = [TestConsole]::Screen()
        } catch { $screen = "$_" }
        if ($screen.Contains($text)) { return $screen }
        Start-Sleep -Milliseconds 250
    }
    throw "'$text' did not appear. Last seen:`n$screen"
}

try {
    Wait-ForText "Data source" | Out-Null
    [TestConsole]::Press(0x74, [char]0)   # F5
    Wait-ForText "Running" | Out-Null
    [TestConsole]::Press(0x71, [char]0)   # F2
    Wait-ForText "Uptime" | Out-Null
    Start-Sleep -Seconds 1 # the first read can catch the screen half drawn
    $screen = [TestConsole]::Screen()
    if ($screen.Contains("Data source") -or -not $screen.Contains("Monitoring, every")) {
        throw "the Monitoring tab is not drawn properly:`n$screen"
    }
    [TestConsole]::Press(0x51, 'q')
    Wait-ForText "Stop it and quit?" | Out-Null
    [TestConsole]::Press(0x59, 'y')
    if (-not $process.WaitForExit(15000)) { throw "did not quit" }
    if ($process.ExitCode -ne 0) { throw "exit code $($process.ExitCode)" }
    Set-Content $Log $screen, "TUI smoke test passed."
} catch {
    Set-Content $Log "TUI smoke test FAILED: $_"
    exit 1
} finally {
    if (-not $process.HasExited) { $process.Kill() }
    Remove-Item -Recurse -Force $dir -ErrorAction SilentlyContinue
}
