using System;
using System.IO;
using System.Runtime.InteropServices;

// Stands in for Overseer with a second window in front of its own, as the
// overlay is. Neither is ever shown.
static class Window
{
    delegate IntPtr Handler(IntPtr window, uint message, IntPtr w, IntPtr l);

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct Class
    {
        public uint style;
        public Handler handler;
        public int classExtra, windowExtra;
        public IntPtr instance, icon, cursor, background;
        public string menu, name;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct Message
    {
        public IntPtr window;
        public uint message;
        public IntPtr w, l;
        public uint time;
        public int x, y;
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern ushort RegisterClassW(ref Class kind);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr CreateWindowExW(uint extended, string kind, string title, uint style, int x, int y,
        int width, int height, IntPtr parent, IntPtr menu, IntPtr instance, IntPtr value);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr DefWindowProcW(IntPtr window, uint message, IntPtr w, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern int GetMessageW(out Message message, IntPtr window, uint first, uint last);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr DispatchMessageW(ref Message message);

    static readonly string Here = AppDomain.CurrentDomain.BaseDirectory;
    static bool stays;
    static IntPtr main;

    static IntPtr Handle(IntPtr window, uint message, IntPtr w, IntPtr l)
    {
        if (message != 0x10) return DefWindowProcW(window, message, w, l);
        if (window == main)
        {
            File.WriteAllText(Path.Combine(Here, "asked"), "");
            if (!stays) Environment.Exit(0);
        }
        return IntPtr.Zero;
    }

    static void Main(string[] args)
    {
        stays = args[0] == "stay";
        var kind = new Class { handler = Handle, name = "Window Class" };
        RegisterClassW(ref kind);
        main = CreateWindowExW(0, kind.name, "Valorant Overseer", 0, 0, 0, 9, 9, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero);
        CreateWindowExW(0, kind.name, "Overlay", 0, 0, 0, 9, 9, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero);
        File.WriteAllText(Path.Combine(Here, "ready"), "");
        Message message;
        while (GetMessageW(out message, IntPtr.Zero, 0, 0) > 0) DispatchMessageW(ref message);
        GC.KeepAlive(kind);
    }
}
