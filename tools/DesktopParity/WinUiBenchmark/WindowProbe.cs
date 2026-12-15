using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

sealed class WindowProbe : IDisposable
{
    private const int Width = 2400, Height = 1500;
    private readonly nint hwnd;
    private readonly Process process;
    private readonly SafeWaitHandle thread;
    private Rect placement;

    public static void UsePhysicalPixels()
    {
        if (!SetProcessDpiAwarenessContext(-4)) throw new Win32Exception();
    }

    public WindowProbe(Process process)
    {
        this.process = process;
        hwnd = process.MainWindowHandle;
        uint tid = GetWindowThreadProcessId(hwnd, out uint pid);
        if (tid == 0 || pid != process.Id) throw new InvalidOperationException("No WinUI HWND.");
        thread = OpenThread(0x0800, false, tid); // THREAD_QUERY_LIMITED_INFORMATION
        if (thread.IsInvalid) throw new Win32Exception();
    }

    public async Task PositionAsync((int X, int Y)? at, CancellationToken token)
    {
        var (x, y) = at ?? (0, 0);
        // Cross the DPI boundary before correcting the client size for the new non-client area.
        for (int i = 0; i < 3; i++)
        {
            var outer = Outer();
            var client = Client();
            if (!SetWindowPos(hwnd, 0, x, y, Width + outer.Width - client.Width,
                    Height + outer.Height - client.Height, 0x0014)) // NOZORDER | NOACTIVATE
                throw new Win32Exception();
            await Task.Delay(350, token);
        }
        placement = Outer();
        if (GetDpiForWindow(hwnd) != 144)
            throw new InvalidOperationException($"DPI={GetDpiForWindow(hwnd)}; use --at X Y on a 150% monitor.");
        if (MonitorFromPoint(new(placement.Left, placement.Top), 0) == 0 ||
            MonitorFromPoint(new(placement.Left, placement.Top), 0) !=
            MonitorFromPoint(new(placement.Right - 1, placement.Bottom - 1), 0))
            throw new InvalidOperationException("Place the whole window on one monitor with --at X Y.");
        SetForegroundWindow(hwnd);
        Console.WriteLine($"Desktop at {placement.Left},{placement.Top} 144dpi; keep focused through all rounds.");
        var wait = Stopwatch.StartNew();
        while (GetForegroundWindow() != hwnd && wait.Elapsed < TimeSpan.FromSeconds(20))
            await Task.Delay(100, token);
        Check();
    }

    public void Check()
    {
        if (GetForegroundWindow() != hwnd || IsIconic(hwnd) || !IsWindowVisible(hwnd) || IsHungAppWindow(hwnd) ||
            GetDpiForWindow(hwnd) != 144 || Outer() != placement || Client() is not { Width: Width, Height: Height })
            throw new InvalidOperationException("Lost focus/visibility or changed DPI/geometry; require 2400x1500 client.");
    }

    public Counters Read()
    {
        if (!GetProcessTimes(process.Handle, out _, out _, out long pk, out long pu) ||
            !GetThreadTimes(thread, out _, out _, out long tk, out long tu) ||
            !QueryProcessCycleTime(process.Handle, out ulong pc) || !QueryThreadCycleTime(thread, out ulong tc))
            throw new Win32Exception();
        return new(pk + pu, tk + tu, pc, tc);
    }

    public void Dispose() => thread.Dispose();
    private Rect Outer() => GetWindowRect(hwnd, out var rect) ? rect : throw new Win32Exception();
    private Rect Client() => GetClientRect(hwnd, out var rect) ? rect : throw new Win32Exception();

    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct Point(int X, int Y);
    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct Rect(int Left, int Top, int Right, int Bottom)
    {
        public int Width => Right - Left;
        public int Height => Bottom - Top;
    }

    [DllImport("user32", SetLastError = true)] private static extern bool SetProcessDpiAwarenessContext(nint context);
    [DllImport("user32")] private static extern nint MonitorFromPoint(Point point, uint flags);
    [DllImport("user32")] private static extern uint GetWindowThreadProcessId(nint window, out uint pid);
    [DllImport("user32")] private static extern nint GetForegroundWindow();
    [DllImport("user32")] private static extern bool SetForegroundWindow(nint window);
    [DllImport("user32")] private static extern bool IsIconic(nint window);
    [DllImport("user32")] private static extern bool IsHungAppWindow(nint window);
    [DllImport("user32")] private static extern bool IsWindowVisible(nint window);
    [DllImport("user32")] private static extern uint GetDpiForWindow(nint window);
    [DllImport("user32", SetLastError = true)] private static extern bool GetWindowRect(nint window, out Rect rect);
    [DllImport("user32", SetLastError = true)] private static extern bool GetClientRect(nint window, out Rect rect);
    [DllImport("user32", SetLastError = true)] private static extern bool SetWindowPos(nint window, nint after, int x, int y, int w, int h, uint flags);
    [DllImport("kernel32", SetLastError = true)] private static extern SafeWaitHandle OpenThread(uint access, bool inherit, uint id);
    [DllImport("kernel32", SetLastError = true)] private static extern bool GetThreadTimes(SafeWaitHandle handle, out long start, out long end, out long kernel, out long user);
    [DllImport("kernel32", SetLastError = true)] private static extern bool GetProcessTimes(nint handle, out long start, out long end, out long kernel, out long user);
    [DllImport("kernel32", SetLastError = true)] private static extern bool QueryThreadCycleTime(SafeWaitHandle handle, out ulong cycles);
    [DllImport("kernel32", SetLastError = true)] private static extern bool QueryProcessCycleTime(nint handle, out ulong cycles);
}

readonly record struct Counters(long ProcessTime, long UiTime, ulong ProcessCycles, ulong UiCycles);
