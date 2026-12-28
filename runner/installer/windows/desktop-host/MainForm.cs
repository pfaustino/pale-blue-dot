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
    private bool hideNoticeShown;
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

        var dataDir = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
            "PaleBlueDot",
            "data");
        Directory.CreateDirectory(dataDir);

        var start = new ProcessStartInfo
        {
            FileName = runnerExe,
            Arguments = "run --port 4180 --host 127.0.0.1",
            WorkingDirectory = root,
            UseShellExecute = false,
            CreateNoWindow = true,
        };
        start.Environment["PBD_INSTALLED"] = "1";
        start.Environment["PBD_NO_OPEN"] = "1";
        start.Environment["PBD_DATA_DIR"] = dataDir;
        start.Environment["PBD_DASHBOARD_DIR"] = Path.Combine(root, "public");
        runner = Process.Start(start);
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
                    BeginInvoke(QuitAndStop);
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
                        BeginInvoke(QuitAndStop);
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
        quitting = true;
        lifetime.Cancel();
        StopRunner();
        tray.Visible = false;
        Close();
        Application.Exit();
    }

    private void StopRunner()
    {
        try
        {
            if (runner != null && !runner.HasExited)
            {
                runner.Kill(entireProcessTree: true);
                runner.WaitForExit(3000);
            }
        }
        catch
        {
            /* already stopped */
        }

        var dataDir = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
            "PaleBlueDot",
            "data");
        var lockPath = Path.Combine(dataDir, "runner.lock");
        try
        {
            if (!File.Exists(lockPath)) return;
            var json = File.ReadAllText(lockPath);
            var marker = "\"pid\":";
            var index = json.IndexOf(marker, StringComparison.Ordinal);
            if (index < 0) return;
            var digits = new string(json[(index + marker.Length)..].SkipWhile(c => !char.IsDigit(c)).TakeWhile(char.IsDigit).ToArray());
            if (int.TryParse(digits, out var pid))
            {
                Process.GetProcessById(pid).Kill(entireProcessTree: true);
            }
        }
        catch
        {
            /* runner already exited */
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
