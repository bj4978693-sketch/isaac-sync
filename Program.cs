using System.Diagnostics;
using System.Runtime.InteropServices;

namespace IsaacSync;

static class Program
{
    static readonly string InstalledExe = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "IsaacSync", "install_path.txt");

    [STAThread]
    static void Main(string[] args)
    {
        ApplicationConfiguration.Initialize();
        var self = Environment.ProcessPath!;
        // the downloaded IsaacSyncSetup.exe installs; the installed IsaacSync.exe syncs and plays
        if (Path.GetFileName(self).Contains("setup", StringComparison.OrdinalIgnoreCase)) { Install(self); return; }
        Application.Run(new SyncForm());
    }

    static void Install(string self)
    {
        using var dlg = new FolderBrowserDialog
        {
            Description = "Choose where to install Isaac Sync",
            UseDescriptionForTitle = true,
            InitialDirectory = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Programs"),
        };
        if (dlg.ShowDialog() != DialogResult.OK) return;
        var dir = Path.Combine(dlg.SelectedPath, "Isaac Sync");
        Directory.CreateDirectory(dir);
        var exe = Path.Combine(dir, "IsaacSync.exe");
        File.Copy(self, exe, true);
        Shortcut(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), "Isaac Sync.lnk"), exe);
        Shortcut(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Programs), "Isaac Sync.lnk"), exe);
        MessageBox.Show($"Installed to {dir}.\n\nOpen \"Isaac Sync\" from your desktop to log in and play.", "Isaac Sync");
        Process.Start(new ProcessStartInfo(exe) { UseShellExecute = true });
    }

    static void Shortcut(string lnk, string target)
    {
        try
        {
            dynamic shell = Activator.CreateInstance(Type.GetTypeFromProgID("WScript.Shell")!)!;
            var s = shell.CreateShortcut(lnk);
            s.TargetPath = target;
            s.WorkingDirectory = Path.GetDirectoryName(target);
            s.IconLocation = target;
            s.Save();
            Marshal.FinalReleaseComObject(shell);
        }
        catch (Exception) { /* a missing shortcut isn't worth failing the install */ }
    }
}

/// <summary>Login once per PC, then: download newer saves, play, upload.</summary>
class SyncForm : Form
{
    readonly Config cfg = Config.Load();
    readonly Label status = new() { Dock = DockStyle.Top, Height = 40, TextAlign = ContentAlignment.MiddleCenter };
    readonly TextBox user = new() { PlaceholderText = "Username", Width = 300 };
    readonly TextBox password = new() { PlaceholderText = "Password", Width = 300, UseSystemPasswordChar = true };
    readonly TextBox game = new() { PlaceholderText = "Path to isaac-ng.exe", Width = 230 };
    readonly Button browse = new() { Text = "Browse...", Width = 66 };
    readonly Button go = new() { Text = "Log in and play", Width = 300, Height = 34 };
    readonly Button create = new() { Text = "Create account", Width = 300, Height = 28 };

    public SyncForm()
    {
        Text = "Isaac Sync";
        Width = 360; Height = 300;
        FormBorderStyle = FormBorderStyle.FixedSingle;
        MaximizeBox = false;
        StartPosition = FormStartPosition.CenterScreen;
        try { Icon = Icon.ExtractAssociatedIcon(Environment.ProcessPath!); } catch (Exception) { }
        var flow = new FlowLayoutPanel { Dock = DockStyle.Fill, FlowDirection = FlowDirection.TopDown, Padding = new Padding(18, 4, 18, 8) };
        var row = new FlowLayoutPanel { AutoSize = true, Margin = Padding.Empty };
        row.Controls.AddRange(new Control[] { game, browse });
        flow.Controls.AddRange(new Control[] { user, password, row, go, create });
        Controls.Add(flow);
        Controls.Add(status);
        user.Text = cfg.User;
        game.Text = cfg.GameExe != "" ? cfg.GameExe : Guess();
        browse.Click += (_, _) =>
        {
            using var d = new OpenFileDialog { Filter = "Isaac (isaac-ng.exe)|isaac-ng.exe", Title = "Find isaac-ng.exe" };
            if (d.ShowDialog() == DialogResult.OK) game.Text = d.FileName;
        };
        go.Click += async (_, _) => await Run(true, false);
        create.Click += async (_, _) => await Run(true, true);
        status.Text = cfg.PasswordProtected == "" ? "Log in once on each PC (or create an account)." : "Syncing...";
        Shown += async (_, _) =>
        {
            if (await Updater.Update(s => status.Text = s)) { Close(); return; }
            if (cfg.PasswordProtected != "" && File.Exists(cfg.GameExe)) await Run(false, false);
        };
    }

    static string Guess()
    {
        var steam = @"C:\Program Files (x86)\Steam\steamapps\common\The Binding of Isaac Rebirth\isaac-ng.exe";
        return File.Exists(steam) ? steam : "";
    }

    async Task Run(bool fromLogin, bool createAccount)
    {
        if (fromLogin)
        {
            if (user.Text.Trim() == "" || password.Text == "" || !File.Exists(game.Text))
            {
                status.Text = "Fill in your username, password and where isaac-ng.exe is.";
                return;
            }
            cfg.User = user.Text.Trim();
            cfg.Password = password.Text;
            cfg.GameExe = game.Text;
        }
        Controls[0].Enabled = false;
        try
        {
            var sync = new Sync(cfg, s => status.Text = s);
            status.Text = "Logging in...";
            await sync.Login(createAccount);
            cfg.Save();
            if (Sync.GameRunning) { status.Text = "Close Isaac first, then open Isaac Sync again."; return; }
            var session = await sync.LastSession();
            status.Text = session == null ? "No saved session yet - starting fresh." : $"Loading data from your session at {session}...";
            await sync.Download();
            await Task.Delay(2500); // long enough to read which session is loading
            status.Text = "Playing... your saves upload when you close Isaac.";
            WindowState = FormWindowState.Minimized;
            var p = Process.Start(new ProcessStartInfo(cfg.GameExe) { WorkingDirectory = Path.GetDirectoryName(cfg.GameExe), UseShellExecute = true });
            await Task.Delay(5000);
            while (Sync.GameRunning || (p != null && !p.HasExited)) await Task.Delay(2000);
            await Task.Delay(1500); // let Isaac finish writing
            WindowState = FormWindowState.Normal;
            await sync.Upload();
            status.Text = "Saved to your account. See you next time!";
            await Task.Delay(1500);
            Close();
        }
        catch (Exception ex)
        {
            status.Text = ex.Message.Length > 90 ? ex.Message[..90] : ex.Message;
            Controls[0].Enabled = true;
        }
    }
}
