using System.Diagnostics;

namespace PaleBlueDot;

internal static class Program
{
    private const string MutexName = "PaleBlueDotDesktopHost";
    private const string ShowEventName = "PaleBlueDotDesktopShow";
    internal const string QuitEventName = "PaleBlueDotDesktopQuit";

    [STAThread]
    private static void Main()
    {
        if (CleanLaunch.RelaunchCurrentProcessIfGuarded())
        {
            return;
        }

        using var mutex = new Mutex(true, MutexName, out var created);
        using var showEvent = new EventWaitHandle(false, EventResetMode.AutoReset, ShowEventName);
        using var quitEvent = new EventWaitHandle(false, EventResetMode.AutoReset, QuitEventName);
        if (!created)
        {
            showEvent.Set();
            return;
        }

        ApplicationConfiguration.Initialize();
        Application.Run(new MainForm(showEvent, quitEvent));
    }
}
