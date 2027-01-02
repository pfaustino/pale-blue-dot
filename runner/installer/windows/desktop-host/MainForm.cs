using System.Diagnostics;
using System.Net.Http;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;

namespace PaleBlueDot;

internal sealed class MainForm : Form
{
    private const string DashboardUrl = "http://127.0.0.1:4180";
    private static readonly HttpClient DashboardClient = new() { Timeout = TimeSpan.FromSeconds(3) };
    private readonly EventWaitHandle showEvent;
    private readonly EventWaitHandle quitEvent;
    private readonly Label loadingLabel;
    private readonly WebView2 webView;
    private readonly NotifyIcon tray;
    private Process? runner;
    private bool quitting;
    private bool updateHandoff;
    private bool hideNoticeShown;
    private bool dashboardShown;
    private int restartCount;
    private readonly object runnerGate = new();
    private readonly CancellationTokenSource lifetime = new();

    public MainForm(EventWaitHandle showEvent, EventWaitHandle quitEvent)
    {
        this.showEvent = showEvent;
        this.quitEvent = quitEvent;
        Text = "Pale Blue Dot";
        Width = 1280;
        Height = 860;
        StartPosition = FormStartPosition.CenterScreen;
        BackColor = Color.FromArgb(7, 16, 24);
        MinimumSize = new Size(960, 640);

        loadingLabel = new Label
        {
            Dock = DockStyle.Fill,
            Text = "Starting Pale Blue Dot…",
            ForeColor = Color.FromArgb(231, 241, 246),
            BackColor = Color.FromArgb(7, 16, 24),
            TextAlign = ContentAlignment.MiddleCenter,
            Font = new Font("Segoe UI", 16f, FontStyle.Regular),
        };

        webView = new WebView2
        {
            Dock = DockStyle.Fill,
            Visible = false,
        };

        Controls.Add(webView);
        Controls.Add(loadingLabel);

        tray = new NotifyIcon
        {
            Text = "Pale Blue Dot",
            Visible = true,
            Icon = SystemIcons.Application,
        };
        var menu = new ContextMenuStrip();
        menu.Items.Add("Open Pale Blue Dot", null, (_, _) => RestoreWindow());
        menu.Items.Add("Quit & Stop Runner", null, (_, _) => QuitAndStop());
        tray.ContextMenuStrip = menu;
        tray.DoubleClick += (_, _) => RestoreWindow();

        Shown += async (_, _) => await StartAsync();
        FormClosing += OnFormClosing;
        var supervisor = new Thread(SuperviseRunner) { IsBackground = true };
        supervisor.Start();

        var waiter = new Thread(WaitForShowSignal) { IsBackground = true };
        waiter.Start();
        var quitWaiter = new Thread(WaitForQuitSignal) { IsBackground = true };
        quitWaiter.Start();
        var updatePoller = new Thread(PollForUpdateHandoff) { IsBackground = true };
        updatePoller.Start();
    }

    private async Task StartAsync()
    {
        try
        {
            if (!await DashboardReadyAsync())
            {
                StartRunner();
            }
            if (!await WaitForDashboardAsync())
            {
                ShowStartupError("Pale Blue Dot could not start the local runner.");
                return;
            }
            await ShowDashboardAsync();
            dashboardShown = true;
        }
        catch (Exception ex)
        {
            ShowStartupError("Pale Blue Dot failed to start.\n" + ex.Message, ex);
        }
    }

    private void StartRunner()
    {
        var root = AppContext.BaseDirectory;
        var runnerExe = Path.Combine(root, "pale-blue-dot-rs.exe");
        if (!File.Exists(runnerExe))
        {
            throw new FileNotFoundException("Bundled pale-blue-dot-rs.exe is missing.");
        }

        var dataDir = Environment.GetEnvironmentVariable("PBD_DATA_DIR");
        if (string.IsNullOrWhiteSpace(dataDir))
        {
            dataDir = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                "PaleBlueDot",
                "data");
        }
        Directory.CreateDirectory(dataDir);

        var environment = new Dictionary<string, string>
        {
            ["PBD_INSTALLED"] = "1",
            ["PBD_NO_OPEN"] = "1",
            ["PBD_DATA_DIR"] = dataDir,
            ["PBD_DASHBOARD_DIR"] = Path.Combine(root, "public"),
        };
        lock (runnerGate)
        {
            runner = CleanLaunch.StartRunner(
                runnerExe,
                "run --port 4180 --host 127.0.0.1",
                root,
                environment);
        }
    }

    private void SuperviseRunner()
    {
        var backoffMs = 1000;
        while (!lifetime.IsCancellationRequested)
        {
            try
            {
                Thread.Sleep(1000);
                if (quitting || updateHandoff || UpdaterIsRunning())
                {
                    continue;
                }
                if (!RunnerHasExited())
                {
                    backoffMs = 1000;
                    continue;
                }
                if (!dashboardShown && runner == null)
                {
                    continue;
                }

                var exitCode = ReadRunnerExitCode();
                restartCount++;
                var message = "The local runner exited unexpectedly and is restarting.";
                LogDesktopHost(message + " exit=" + exitCode + " restart=" + restartCount);
                WriteSupervisorNotice(message, exitCode, restartCount);
                try
                {
                    BeginInvoke(() =>
                    {
                        webView.Visible = false;
                        loadingLabel.Visible = true;
                        loadingLabel.Text = message;
                    });
                }
                catch
                {
                    /* form may be closing */
                }

                Thread.Sleep(backoffMs);
                backoffMs = Math.Min(backoffMs * 2, 30000);
                if (quitting || updateHandoff || lifetime.IsCancellationRequested)
                {
                    return;
                }
                if (DashboardReadyAsync().GetAwaiter().GetResult())
                {
                    backoffMs = 1000;
                    continue;
                }
                StartRunner();
                if (WaitForDashboardAsync().GetAwaiter().GetResult())
                {
                    LogDesktopHost("Runner restarted; dashboard is ready.");
                    try
                    {
                        BeginInvoke(() =>
                        {
                            if (webView.CoreWebView2 != null)
                            {
                                webView.CoreWebView2.Reload();
                                webView.Visible = true;
                                loadingLabel.Visible = false;
                            }
                        });
                    }
                    catch
                    {
                        /* form may be closing */
                    }
                    backoffMs = 1000;
                }
                else
                {
                    LogDesktopHost("Runner restart did not bring the dashboard back yet.");
                }
            }
            catch (Exception ex)
            {
                LogDesktopHost("Runner supervisor error: " + ex.Message);
            }
        }
    }

    private bool RunnerHasExited()
    {
        try
        {
            lock (runnerGate)
            {
                if (runner != null)
                {
                    return runner.HasExited;
                }
            }
            var lockPid = ReadLockPid();
            if (lockPid is int pid)
            {
                return ProcessHasExited(pid);
            }
            return dashboardShown;
        }
        catch
        {
            return true;
        }
    }

    private int ReadRunnerExitCode()
    {
        try
        {
            lock (runnerGate)
            {
                if (runner != null && runner.HasExited)
                {
                    return runner.ExitCode;
                }
            }
        }
        catch
        {
            /* exit code may be unavailable */
        }
        return -1;
    }

    private void WriteSupervisorNotice(string message, int exitCode, int restarts)
    {
        try
        {
            var dataDir = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                "PaleBlueDot",
                "data");
            Directory.CreateDirectory(dataDir);
            var json = "{\"message\":\"" + message.Replace("\"", "'") +
                       "\",\"restarts\":" + restarts +
                       ",\"lastExitCode\":" + exitCode +
                       ",\"updatedAt\":\"" + DateTime.UtcNow.ToString("o") + "\"}";
            File.WriteAllText(Path.Combine(dataDir, "runner-supervisor.json"), json);
        }
        catch
        {
            /* dashboard notice must not block a restart */
        }
    }

    private async Task<bool> WaitForDashboardAsync()
    {
        for (var i = 0; i < 60; i++)
        {
            if (await DashboardReadyAsync()) return true;
            await Task.Delay(250, lifetime.Token);
        }
        return false;
    }

    private static async Task<bool> DashboardReadyAsync()
    {
        try
        {
            using var response = await DashboardClient.GetAsync(DashboardUrl + "/api/status");
            return response.IsSuccessStatusCode;
        }
        catch
        {
            return false;
        }
    }

    private async Task ShowDashboardAsync()
    {
        try
        {
            var userData = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                "PaleBlueDot",
                "webview2");
            Directory.CreateDirectory(userData);
            var environment = await CoreWebView2Environment.CreateAsync(null, userData);
            await webView.EnsureCoreWebView2Async(environment);
            webView.CoreWebView2.Settings.AreDefaultContextMenusEnabled = true;
            webView.CoreWebView2.Settings.AreDevToolsEnabled = false;
            webView.CoreWebView2.WebMessageReceived += OnDashboardMessage;
            webView.CoreWebView2.NavigationStarting += OnNavigationStarting;
            webView.CoreWebView2.NewWindowRequested += OnNewWindowRequested;
            webView.Source = new Uri(DashboardUrl);
            webView.Visible = true;
            loadingLabel.Visible = false;
        }
        catch (Exception ex)
        {
            ShowStartupError("WebView2 failed to open the dashboard.\n" + ex.Message, ex);
            LaunchAppWindowFallback();
        }
    }

    private void ShowStartupError(string message, Exception? error = null)
    {
        loadingLabel.Visible = true;
        loadingLabel.Text = message;
        LogDesktopHost(error == null ? message : message + Environment.NewLine + error);
    }

    private static void LogDesktopHost(string message)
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
            /* logging must not hide the on-screen error */
        }
    }

    private void LaunchAppWindowFallback()
    {
        var candidates = new[]
        {
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86), "Microsoft", "Edge", "Application", "msedge.exe"),
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), "Microsoft", "Edge", "Application", "msedge.exe"),
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), "Google", "Chrome", "Application", "chrome.exe"),
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Google", "Chrome", "Application", "chrome.exe"),
        };
        var browser = candidates.FirstOrDefault(File.Exists);
        if (browser == null)
        {
            ShowStartupError(loadingLabel.Text + "\nWebView2 Runtime is not installed, and Edge or Chrome was not found.");
            return;
        }
        Process.Start(new ProcessStartInfo
        {
            FileName = browser,
            Arguments = "--app=" + DashboardUrl,
            UseShellExecute = false,
        });
        loadingLabel.Text = loadingLabel.Text + "\nOpened Pale Blue Dot in a standalone app window.";
        LogDesktopHost("Opened Pale Blue Dot in a standalone app window.");
    }

    private void WaitForShowSignal()
    {
        while (!lifetime.IsCancellationRequested)
        {
            if (showEvent.WaitOne(500))
            {
                try
                {
                    BeginInvoke(RestoreWindow);
                }
                catch
                {
                    return;
                }
            }
        }
    }

    private void WaitForQuitSignal()
    {
        while (!lifetime.IsCancellationRequested)
        {
            if (quitEvent.WaitOne(500))
            {
                try
                {
                    BeginInvoke(QuitForUpdate);
                }
                catch
                {
                    return;
                }
            }
        }
    }

    private void PollForUpdateHandoff()
    {
        while (!lifetime.IsCancellationRequested)
        {
            try
            {
                using var response = DashboardClient.GetAsync(DashboardUrl + "/api/update").GetAwaiter().GetResult();
                if (response.IsSuccessStatusCode)
                {
                    var json = response.Content.ReadAsStringAsync().GetAwaiter().GetResult();
                    if (json.Contains("\"phase\":\"installing\"", StringComparison.Ordinal) ||
                        json.Contains("\"phase\": \"installing\"", StringComparison.Ordinal))
                    {
                        BeginInvoke(QuitForUpdate);
                        return;
                    }
                }
            }
            catch
            {
                /* dashboard may be restarting */
            }
            Thread.Sleep(1000);
        }
    }

    private void OnDashboardMessage(object? sender, CoreWebView2WebMessageReceivedEventArgs e)
    {
        try
        {
            var json = e.WebMessageAsJson;
            if (json.Contains("\"pickFolder\"", StringComparison.Ordinal))
            {
                BeginInvoke(PickDatasetFolder);
            }
            else if (json.Contains("\"openExternal\"", StringComparison.Ordinal))
            {
                var url = ReadOpenExternalUrl(json);
                if (!string.IsNullOrWhiteSpace(url))
                {
                    BeginInvoke(() => OpenExternalUrl(url));
                }
            }
        }
        catch (Exception ex)
        {
            LogDesktopHost("Dashboard message failed: " + ex.Message);
        }
    }

    private void OnNavigationStarting(object? sender, CoreWebView2NavigationStartingEventArgs e)
    {
        if (IsDashboardUri(e.Uri)) return;
        e.Cancel = true;
        OpenExternalUrl(e.Uri);
    }

    private void OnNewWindowRequested(object? sender, CoreWebView2NewWindowRequestedEventArgs e)
    {
        e.Handled = true;
        if (IsDashboardUri(e.Uri))
        {
            webView.CoreWebView2?.Navigate(e.Uri);
            return;
        }
        OpenExternalUrl(e.Uri);
    }

    private static bool IsDashboardUri(string? uri)
    {
        if (string.IsNullOrWhiteSpace(uri)) return false;
        return uri.StartsWith(DashboardUrl, StringComparison.OrdinalIgnoreCase)
            || uri.StartsWith("http://localhost:4180", StringComparison.OrdinalIgnoreCase)
            || uri.StartsWith("about:", StringComparison.OrdinalIgnoreCase);
    }

    private static string? ReadOpenExternalUrl(string json)
    {
        try
        {
            using var doc = System.Text.Json.JsonDocument.Parse(json);
            if (doc.RootElement.ValueKind == System.Text.Json.JsonValueKind.String)
            {
                var inner = doc.RootElement.GetString();
                if (string.IsNullOrWhiteSpace(inner)) return null;
                using var nested = System.Text.Json.JsonDocument.Parse(inner);
                return nested.RootElement.TryGetProperty("url", out var nestedUrl) ? nestedUrl.GetString() : null;
            }
            return doc.RootElement.TryGetProperty("url", out var url) ? url.GetString() : null;
        }
        catch
        {
            return null;
        }
    }

    private void OpenExternalUrl(string? uri)
    {
        if (string.IsNullOrWhiteSpace(uri) || !IsSafeExternalUri(uri)) return;
        try
        {
            Process.Start(new ProcessStartInfo
            {
                FileName = uri,
                UseShellExecute = true,
            });
        }
        catch (Exception ex)
        {
            LogDesktopHost("Could not open an external link: " + ex.Message);
        }
    }

    private static bool IsSafeExternalUri(string uri)
    {
        return uri.StartsWith("https://", StringComparison.OrdinalIgnoreCase)
            || uri.StartsWith("http://", StringComparison.OrdinalIgnoreCase)
            || uri.StartsWith("mailto:", StringComparison.OrdinalIgnoreCase);
    }

    private void PickDatasetFolder()
    {
        using var dialog = new FolderBrowserDialog
        {
            Description = "Choose a folder for downloaded research data",
            UseDescriptionForTitle = true,
            ShowNewFolderButton = true,
        };
        var result = dialog.ShowDialog(this);
        var path = result == DialogResult.OK ? dialog.SelectedPath : "";
        var payload = "{\"type\":\"folderPicked\",\"path\":" + System.Text.Json.JsonSerializer.Serialize(path) + "}";
        try
        {
            webView.CoreWebView2?.PostWebMessageAsJson(payload);
        }
        catch (Exception ex)
        {
            LogDesktopHost("Could not return the chosen folder: " + ex.Message);
        }
    }

    private void RestoreWindow()
    {
        Show();
        WindowState = FormWindowState.Normal;
        Activate();
    }

    private void OnFormClosing(object? sender, FormClosingEventArgs e)
    {
        if (quitting) return;
        e.Cancel = true;
        Hide();
        if (!hideNoticeShown)
        {
            hideNoticeShown = true;
            tray.ShowBalloonTip(4000, "Pale Blue Dot", "Pale Blue Dot is still crunching in the background.", ToolTipIcon.Info);
        }
    }

    private void QuitAndStop()
    {
        if (quitting) return;
        quitting = true;
        lifetime.Cancel();
        if (updateHandoff || UpdaterIsRunning())
        {
            StopRunnerForUpdate();
        }
        else
        {
            StopRunner();
        }
        tray.Visible = false;
        Close();
        Application.Exit();
    }

    private void QuitForUpdate()
    {
        if (quitting) return;
        updateHandoff = true;
        LogDesktopHost("Update handoff: waiting for pale-blue-dot-rs.exe to exit before closing.");
        QuitAndStop();
    }

    private void StopRunner()
    {
        try
        {
            lock (runnerGate)
            {
                if (runner != null && !runner.HasExited)
                {
                    runner.Kill(entireProcessTree: true);
                    runner.WaitForExit(3000);
                }
            }
        }
        catch
        {
            /* already stopped */
        }

        KillLockPid(entireProcessTree: true);
    }

    private void StopRunnerForUpdate()
    {
        WaitForRunnerExit(8000);
        try
        {
            if (runner != null && !runner.HasExited)
            {
                LogDesktopHost("Update handoff: runner still alive, stopping runner PID only.");
                runner.Kill(entireProcessTree: false);
                runner.WaitForExit(3000);
            }
        }
        catch
        {
            /* already stopped */
        }

        var lockPid = ReadLockPid();
        if (lockPid is int pid && !ProcessHasExited(pid))
        {
            WaitForPidExit(pid, 3000);
            if (!ProcessHasExited(pid))
            {
                LogDesktopHost("Update handoff: lock PID still alive, stopping runner PID only.");
                try
                {
                    Process.GetProcessById(pid).Kill(entireProcessTree: false);
                }
                catch
                {
                    /* runner already exited */
                }
            }
        }
    }

    private void WaitForRunnerExit(int timeoutMs)
    {
        try
        {
            if (runner != null && !runner.HasExited)
            {
                runner.WaitForExit(timeoutMs);
            }
        }
        catch
        {
            /* already stopped */
        }

        var lockPid = ReadLockPid();
        if (lockPid is int pid)
        {
            WaitForPidExit(pid, timeoutMs);
        }
    }

    private static void WaitForPidExit(int pid, int timeoutMs)
    {
        var started = Environment.TickCount64;
        while (Environment.TickCount64 - started < timeoutMs)
        {
            if (ProcessHasExited(pid)) return;
            Thread.Sleep(100);
        }
    }

    private static bool ProcessHasExited(int pid)
    {
        try
        {
            using var process = Process.GetProcessById(pid);
            return process.HasExited;
        }
        catch
        {
            return true;
        }
    }

    private static bool UpdaterIsRunning()
    {
        try
        {
            return Process.GetProcessesByName("pale-blue-dot-updater").Length > 0;
        }
        catch
        {
            return false;
        }
    }

    private void KillLockPid(bool entireProcessTree)
    {
        try
        {
            var pid = ReadLockPid();
            if (pid is not int value) return;
            Process.GetProcessById(value).Kill(entireProcessTree);
        }
        catch
        {
            /* runner already exited */
        }
    }

    private static int? ReadLockPid()
    {
        var dataDir = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
            "PaleBlueDot",
            "data");
        var lockPath = Path.Combine(dataDir, "runner.lock");
        try
        {
            if (!File.Exists(lockPath)) return null;
            var json = File.ReadAllText(lockPath);
            var marker = "\"pid\":";
            var index = json.IndexOf(marker, StringComparison.Ordinal);
            if (index < 0) return null;
            var digits = new string(json[(index + marker.Length)..].SkipWhile(c => !char.IsDigit(c)).TakeWhile(char.IsDigit).ToArray());
            return int.TryParse(digits, out var pid) ? pid : null;
        }
        catch
        {
            return null;
        }
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing)
        {
            lifetime.Cancel();
            tray.Dispose();
            webView.Dispose();
        }
        base.Dispose(disposing);
    }
}
