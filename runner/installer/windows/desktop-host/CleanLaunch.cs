using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;

namespace PaleBlueDot;

internal static class CleanLaunch
{
    private const int ProcessRedirectionTrustPolicy = 16;

    [StructLayout(LayoutKind.Sequential)]
    private struct RedirectionTrustPolicy
    {
        public uint Flags;
    }

    [DllImport("kernel32.dll")]
    private static extern IntPtr GetCurrentProcess();

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetProcessMitigationPolicy(
        IntPtr process,
        int mitigationPolicy,
        ref RedirectionTrustPolicy buffer,
        int length);

    public static bool RedirectionGuardEnforced()
    {
        var policy = new RedirectionTrustPolicy();
        if (!GetProcessMitigationPolicy(
                GetCurrentProcess(),
                ProcessRedirectionTrustPolicy,
                ref policy,
                Marshal.SizeOf<RedirectionTrustPolicy>()))
        {
            return false;
        }
        return (policy.Flags & 0x1) != 0;
    }

    public static bool RelaunchCurrentProcessIfGuarded()
    {
        if (!RedirectionGuardEnforced())
        {
            return false;
        }
        var exe = Environment.ProcessPath;
        if (string.IsNullOrWhiteSpace(exe))
        {
            return false;
        }
        try
        {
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
        if (TryWmiCreate(commandLine, workingDirectory))
        {
            return;
        }
        Process.Start(new ProcessStartInfo
        {
            FileName = "explorer.exe",
            Arguments = "\"" + exe + "\"",
            UseShellExecute = false,
        });
    }

    private static bool TryWmiCreate(string commandLine, string workingDirectory)
    {
        try
        {
            var script =
                "$startup = New-CimInstance -ClassName Win32_ProcessStartup -ClientOnly -Property @{ ShowWindow = [uint16]1 }; " +
                "$result = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{ CommandLine = " +
                PsQuote(commandLine) + "; CurrentDirectory = " + PsQuote(workingDirectory) +
                "; ProcessStartupInformation = $startup }; " +
                "if ($null -eq $result -or $result.ReturnValue -ne 0) { exit 1 }";
            var start = new ProcessStartInfo
            {
                FileName = "powershell.exe",
                Arguments = "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -Command " + QuoteArg(script),
                UseShellExecute = false,
                CreateNoWindow = true,
            };
            using var process = Process.Start(start);
            if (process == null) return false;
            if (!process.WaitForExit(15000)) return false;
            return process.ExitCode == 0;
        }
        catch (Exception ex)
        {
            Log("WMI launch failed, trying Explorer: " + ex.Message);
            return false;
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

    private static string PsQuote(string value) => "'" + value.Replace("'", "''") + "'";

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
