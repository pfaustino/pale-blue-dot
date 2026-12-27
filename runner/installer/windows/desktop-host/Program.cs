using System.Diagnostics;

namespace PaleBlueDot;

internal static class Program
{
    private const string MutexName = "PaleBlueDotDesktopHost";
    private const string ShowEventName = "PaleBlueDotDesktopShow";

    [STAThread]
    private static void Main()
    {
        using var mutex = new Mutex(true, MutexName, out var created);
        using var showEvent = new EventWaitHandle(false, EventResetMode.AutoReset, ShowEventName);
        if (!created)
        {
            showEvent.Set();
            return;
        }

        ApplicationConfiguration.Initialize();
        Application.Run(new MainForm(showEvent));
    }
}
