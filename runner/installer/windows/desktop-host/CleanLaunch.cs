using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;

namespace PaleBlueDot;

internal static class CleanLaunch
{
    private const int ProcessRedirectionTrustPolicy = 16;
    private static bool relaunchAttempted;

    [StructLayout(LayoutKind.Sequential)]
    private struct RedirectionTrustPolicy
    {
        public uint Flags;
    }

    [DllImport("kernel32.dll")]
    private static extern IntPtr GetCurrentProcess();

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr OpenProcess(uint access, bool inherit, int pid);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CloseHandle(IntPtr handle);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetProcessMitigationPolicy(
        IntPtr process,
        int mitigationPolicy,
        ref RedirectionTrustPolicy buffer,
        int length);

    public static bool RedirectionGuardEnforced()
    {
        return ProcessRedirectionGuardEnforced(Environment.ProcessId) == true;
    }

    public static bool? ProcessRedirectionGuardEnforced(int pid)
    {
        var handle = pid == Environment.ProcessId
            ? GetCurrentProcess()
            : OpenProcess(0x1000, false, pid);
        if (handle == IntPtr.Zero) return null;
        try
        {
            var policy = new RedirectionTrustPolicy();
            if (!GetProcessMitigationPolicy(handle, ProcessRedirectionTrustPolicy, ref policy, Marshal.SizeOf<RedirectionTrustPolicy>()))
            {
                return null;
            }
            return (policy.Flags & 0x1) != 0;
        }
        finally
        {
            if (pid != Environment.ProcessId) CloseHandle(handle);
        }
    }

    public static bool RelaunchCurrentProcessIfGuarded()
    {
        if (!RedirectionGuardEnforced())
        {
            ClearMarker();
            return false;
        }
        if (relaunchAttempted || RecentMarker())
        {
            Log("Redirection Guard is still on after one relaunch. Continuing without another restart.");
            ClearMarker();
            return false;
        }
        relaunchAttempted = true;
        var exe = Environment.ProcessPath;
        if (string.IsNullOrWhiteSpace(exe))
        {
            return false;
        }
        try
        {
            WriteMarker();
            LaunchIndependent(exe, AppContext.BaseDirectory);
            return true;
        }
        catch (Exception ex)
        {
            Log("Could not restart Pale Blue Dot without the installer folder-protection flag: " + ex.Message);
            return false;
        }
    }

    public static Process? StartRunner(string runnerExe, string arguments, string workingDirectory, IDictionary<string, string> environment)
    {
        if (!RedirectionGuardEnforced())
        {
            var start = new ProcessStartInfo
            {
                FileName = runnerExe,
                Arguments = arguments,
                WorkingDirectory = workingDirectory,
                UseShellExecute = false,
                CreateNoWindow = true,
            };
            foreach (var pair in environment)
            {
                start.Environment[pair.Key] = pair.Value;
            }
            return Process.Start(start);
        }

        foreach (var pair in environment)
        {
            Environment.SetEnvironmentVariable(pair.Key, pair.Value);
        }
        LaunchIndependent(runnerExe, workingDirectory, arguments);
        return FindStartedRunner(runnerExe);
    }

    public static void LaunchIndependent(string exe, string workingDirectory, string arguments = "")
    {
        var commandLine = string.IsNullOrWhiteSpace(arguments)
            ? "\"" + exe + "\""
            : "\"" + exe + "\" " + arguments;
        if (TryScheduledTask(commandLine, workingDirectory))
        {
            LogChildMitigation(exe);
            return;
        }
        Process.Start(new ProcessStartInfo
        {
            FileName = "explorer.exe",
            Arguments = "\"" + exe + "\"",
            UseShellExecute = false,
        });
        LogChildMitigation(exe);
    }

    private static bool TryScheduledTask(string commandLine, string workingDirectory)
    {
        var task = "PaleBlueDotCleanLaunch" + Environment.ProcessId;
        var script = Path.Combine(Path.GetTempPath(), "pbd-clean-launch-" + Environment.ProcessId + ".cmd");
        try
        {
            var body = new StringBuilder();
            body.Append("@echo off\r\n");
            body.Append("cd /d \"").Append(workingDirectory).Append("\"\r\n");
            foreach (System.Collections.DictionaryEntry entry in Environment.GetEnvironmentVariables())
            {
                var key = entry.Key?.ToString() ?? "";
                if (key.StartsWith("PBD_", StringComparison.Ordinal))
                {
                    body.Append("set \"").Append(key).Append('=').Append(entry.Value).Append("\"\r\n");
                }
            }
            body.Append("start \"\" ").Append(commandLine).Append("\r\n");
            File.WriteAllText(script, body.ToString());
            var tr = "\"" + script + "\"";
            if (RunSchtasks("/Create /F /TN " + task + " /TR " + QuoteArg(tr) + " /SC ONCE /ST 00:00 /IT") != 0
                && RunSchtasks("/Create /F /TN " + task + " /TR " + QuoteArg(tr) + " /SC ONCE /ST 00:00") != 0)
            {
                return false;
            }
            var run = RunSchtasks("/Run /TN " + task);
            Thread.Sleep(800);
            RunSchtasks("/Delete /F /TN " + task);
            return run == 0;
        }
        catch (Exception ex)
        {
            Log("Scheduled-task launch failed, trying Explorer: " + ex.Message);
            return false;
        }
        finally
        {
            if (script != null)
            {
                try { File.Delete(script); } catch { /* best effort */ }
            }
        }
    }

    private static int RunSchtasks(string arguments)
    {
        var start = new ProcessStartInfo
        {
            FileName = "schtasks.exe",
            Arguments = arguments,
            UseShellExecute = false,
            CreateNoWindow = true,
        };
        using var process = Process.Start(start);
        if (process == null) return 1;
        if (!process.WaitForExit(15000)) return 1;
        return process.ExitCode;
    }

    private static void LogChildMitigation(string exe)
    {
        Thread.Sleep(400);
        var name = Path.GetFileNameWithoutExtension(exe);
        foreach (var process in Process.GetProcessesByName(name))
        {
            var guard = ProcessRedirectionGuardEnforced(process.Id);
            Log("clean launch pid=" + process.Id + " redirection_guard=" + (guard == null ? "unknown" : guard.Value ? "enforced" : "off"));
        }
    }

    private static Process? FindStartedRunner(string runnerExe)
    {
        var name = Path.GetFileNameWithoutExtension(runnerExe);
        for (var i = 0; i < 40; i++)
        {
            foreach (var process in Process.GetProcessesByName(name))
            {
                try
                {
                    if (string.Equals(process.MainModule?.FileName, runnerExe, StringComparison.OrdinalIgnoreCase))
                    {
                        return process;
                    }
                }
                catch
                {
                    /* access to MainModule can fail briefly after start */
                }
            }
            Thread.Sleep(50);
        }
        return Process.GetProcessesByName(name).FirstOrDefault();
    }

    private static string MarkerPath()
    {
        return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "PaleBlueDot", "guard-relaunch.stamp");
    }

    private static bool RecentMarker()
    {
        try
        {
            var path = MarkerPath();
            if (!File.Exists(path)) return false;
            return DateTime.UtcNow - File.GetLastWriteTimeUtc(path) <= TimeSpan.FromSeconds(60);
        }
        catch
        {
            return false;
        }
    }

    private static void WriteMarker()
    {
        try
        {
            var path = MarkerPath();
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            File.WriteAllText(path, "1");
        }
        catch
        {
            /* marker is a loop guard, not required for launch */
        }
    }

    private static void ClearMarker()
    {
        try { File.Delete(MarkerPath()); } catch { /* ignore */ }
    }

    private static string QuoteArg(string value)
    {
        var builder = new StringBuilder();
        builder.Append('"');
        builder.Append(value.Replace("\"", "\\\""));
        builder.Append('"');
        return builder.ToString();
    }

    private static void Log(string message)
    {
        try
        {
            var dir = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                "PaleBlueDot");
            Directory.CreateDirectory(dir);
            File.AppendAllText(
                Path.Combine(dir, "desktop-host.log"),
                DateTime.Now.ToString("o") + " " + message + Environment.NewLine);
        }
        catch
        {
            /* logging must not block startup */
        }
    }
}
