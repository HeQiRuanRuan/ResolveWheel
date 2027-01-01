// A hidden Win32 message loop for test_running_upgrade.py. No hooks, input,
// Resolve API, child processes or user data. Compatible with Framework csc.
using System;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;

static class RunningWheel
{
    const string ClassName = "ResolveWheel.Surface";
    delegate IntPtr WindowProc(IntPtr hwnd, uint msg, IntPtr w, IntPtr l);
    static readonly WindowProc Callback = DefWindowProcW;

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct WindowClass {
        public uint style;
        public WindowProc proc;
        public int classExtra, windowExtra;
        public IntPtr module, icon, cursor, background;
        public string menu, name;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct Message {
        public IntPtr hwnd;
        public uint id;
        public IntPtr w, l;
        public uint time;
        public int x, y;
        public uint extra;
    }

    [DllImport("kernel32.dll")] static extern IntPtr GetModuleHandleW(IntPtr name);
    [DllImport("user32.dll")] static extern ushort RegisterClassW(ref WindowClass cls);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    static extern IntPtr CreateWindowExW(uint ex, string cls, string title, uint style,
        int x, int y, int width, int height, IntPtr parent, IntPtr menu, IntPtr module, IntPtr data);
    [DllImport("user32.dll")] static extern IntPtr DefWindowProcW(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] static extern int GetMessageW(out Message msg, IntPtr h, uint first, uint last);
    [DllImport("user32.dll")] static extern UIntPtr SetTimer(IntPtr h, UIntPtr id, uint ms, IntPtr callback);
    [DllImport("user32.dll")] static extern bool DestroyWindow(IntPtr h);

    static int Main() {
        try {
            string dir = AppDomain.CurrentDomain.BaseDirectory.TrimEnd('\\');
            if (dir != Environment.GetEnvironmentVariable("RW_FIXTURE_DIR")) return 2;
            string signal = Environment.GetEnvironmentVariable("RW_FIXTURE_SIGNAL");
            bool legacy = Environment.GetEnvironmentVariable("RW_FIXTURE_MODE") == "legacy";
            var cls = new WindowClass { module = GetModuleHandleW(IntPtr.Zero), name = ClassName, proc = Callback };
            if (RegisterClassW(ref cls) == 0) return 3;
            IntPtr h = CreateWindowExW(0x08000080, ClassName, "ResolveWheel", 0x88000000,
                0, 0, 0, 0, IntPtr.Zero, IntPtr.Zero, cls.module, IntPtr.Zero);
            if (h == IntPtr.Zero || SetTimer(h, (UIntPtr)1, 40, IntPtr.Zero) == UIntPtr.Zero) return 4;
            string pid = Process.GetCurrentProcess().Id.ToString();
            File.WriteAllText(Path.Combine(dir, "ready." + pid), legacy ? "legacy" : "current");
            var elapsed = Stopwatch.StartNew();
            string reason = "timeout";
            while (elapsed.Elapsed < TimeSpan.FromMinutes(2)) {
                Message msg;
                int result = GetMessageW(out msg, IntPtr.Zero, 0, 0);
                if (result < 0) return 5;
                if (result == 0) { reason = "quit"; break; }
                if (File.Exists(Path.Combine(dir, "fixture.stop"))) { reason = "cleanup"; break; }
                if (!legacy) {
                    EventWaitHandle waiting;
                    if (EventWaitHandle.TryOpenExisting(signal, out waiting)) {
                        using (waiting) {
                            if (waiting.WaitOne(0)) { reason = "event"; break; }
                        }
                    }
                }
            }
            DestroyWindow(h);
            File.WriteAllText(Path.Combine(dir, "exit." + pid), reason);
            return reason == "timeout" ? 6 : 0;
        } catch (Exception error) {
            Console.Error.WriteLine(error);
            return 7;
        }
    }
}
