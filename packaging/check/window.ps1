# What the Windows package check does with windows: find the one a program opened and take a
# picture of it. Dot-source this file.

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class Win {
    public delegate bool EnumProc(IntPtr window, IntPtr data);
    [StructLayout(LayoutKind.Sequential)]
    public struct Rect { public int Left, Top, Right, Bottom; }

    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc proc, IntPtr data);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr window, IntPtr dc, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr window, StringBuilder text, int count);

    // The visible top-level windows of a process, the largest first.
    public static IntPtr[] WindowsOf(uint process) {
        var found = new List<KeyValuePair<long, IntPtr>>();
        EnumWindows((window, data) => {
            uint owner;
            GetWindowThreadProcessId(window, out owner);
            Rect rect;
            if (owner == process && IsWindowVisible(window) && GetWindowRect(window, out rect)) {
                long area = (long)(rect.Right - rect.Left) * (rect.Bottom - rect.Top);
                if (area > 0) found.Add(new KeyValuePair<long, IntPtr>(area, window));
            }
            return true;
        }, IntPtr.Zero);
        found.Sort((a, b) => b.Key.CompareTo(a.Key));
        var windows = new IntPtr[found.Count];
        for (int i = 0; i < found.Count; i++) windows[i] = found[i].Value;
        return windows;
    }

    public static string TitleOf(IntPtr window) {
        var text = new StringBuilder(512);
        GetWindowText(window, text, text.Capacity);
        return text.ToString();
    }
}
'@

Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
[void][Win]::SetProcessDPIAware()

# The main window of the process: the largest visible one, once it is at least `MinWidth` wide.
# Waits for it, and fails when the process ends first or the time runs out.
function Wait-Window([System.Diagnostics.Process] $Process, [int] $Seconds = 90, [int] $MinWidth = 400) {
    $until = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $until) {
        if ($Process.HasExited) { throw "Vireo ended with code $($Process.ExitCode) before it showed a window" }
        $window = [Win]::WindowsOf([uint32] $Process.Id) | Select-Object -First 1
        if ($window) {
            $rect = New-Object Win+Rect
            [void][Win]::GetWindowRect($window, [ref] $rect)
            if (($rect.Right - $rect.Left) -ge $MinWidth) { return $window }
        }
        Start-Sleep -Milliseconds 500
    }
    throw "Vireo showed no window within $Seconds seconds"
}

# Saves the window as `<Path>`, drawn by the window itself (PrintWindow), and the same part of
# the screen as `<Path without extension>-screen.png`, which is what is really visible.
function Save-Window([IntPtr] $Window, [string] $Path) {
    $rect = New-Object Win+Rect
    [void][Win]::GetWindowRect($Window, [ref] $rect)
    $width = $rect.Right - $rect.Left
    $height = $rect.Bottom - $rect.Top
    $picture = New-Object System.Drawing.Bitmap $width, $height
    $graphics = [System.Drawing.Graphics]::FromImage($picture)
    $dc = $graphics.GetHdc()
    # 2 asks the window for its whole content, drawn by the GPU as well.
    [void][Win]::PrintWindow($Window, $dc, 2)
    $graphics.ReleaseHdc($dc)
    $graphics.Dispose()
    $picture.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png)
    $picture.Dispose()

    $screen = New-Object System.Drawing.Bitmap $width, $height
    $graphics = [System.Drawing.Graphics]::FromImage($screen)
    $graphics.CopyFromScreen($rect.Left, $rect.Top, 0, 0, $screen.Size)
    $graphics.Dispose()
    $screen.Save(($Path -replace '\.png$', '-screen.png'), [System.Drawing.Imaging.ImageFormat]::Png)
    $screen.Dispose()
}

# The whole screen, for when a window is not where it should be.
function Save-Screen([string] $Path) {
    $bounds = [System.Windows.Forms.SystemInformation]::VirtualScreen
    $screen = New-Object System.Drawing.Bitmap $bounds.Width, $bounds.Height
    $graphics = [System.Drawing.Graphics]::FromImage($screen)
    $graphics.CopyFromScreen($bounds.Left, $bounds.Top, 0, 0, $screen.Size)
    $graphics.Dispose()
    $screen.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png)
    $screen.Dispose()
}
