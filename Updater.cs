using System.Diagnostics;
using System.Text.Json.Nodes;

namespace IsaacSync;

/// <summary>On every start: if GitHub has a newer release, download it, swap it in for this exe and restart.
/// Windows can't overwrite a running exe but can rename it, so the old one becomes IsaacSync.exe.old.</summary>
static class Updater
{
    const string Releases = "https://api.github.com/repos/bj4978693-sketch/isaac-sync/releases/latest";

    /// <summary>True when a new version was started and this one should close.</summary>
    public static async Task<bool> Update(Action<string> status)
    {
        var exe = Environment.ProcessPath!;
        foreach (var old in Directory.GetFiles(Path.GetDirectoryName(exe)!, "*.old"))
            try { File.Delete(old); } catch (Exception) { /* still running; next start */ }
        try
        {
            using var http = new HttpClient { Timeout = TimeSpan.FromMinutes(5) };
            http.DefaultRequestHeaders.UserAgent.ParseAdd("IsaacSync");
            using var check = new CancellationTokenSource(TimeSpan.FromSeconds(8)); // offline: just play
            var rel = JsonNode.Parse(await http.GetStringAsync(Releases, check.Token))!;
            var mine = typeof(Updater).Assembly.GetName().Version!;
            if (!Version.TryParse(rel["tag_name"]!.GetValue<string>().TrimStart('v'), out var latest) ||
                latest <= new Version(mine.Major, mine.Minor, mine.Build)) return false;
            var url = (rel["assets"] as JsonArray)?.Select(a => a?["browser_download_url"]?.GetValue<string>())
                .FirstOrDefault(u => u != null && u.EndsWith(".exe", StringComparison.OrdinalIgnoreCase));
            if (url == null) return false;
            status($"Updating Isaac Sync to v{latest}...");
            var tmp = exe + ".new";
            await File.WriteAllBytesAsync(tmp, await http.GetByteArrayAsync(url));
            File.Move(exe, exe + ".old", true);
            File.Move(tmp, exe);
            Process.Start(new ProcessStartInfo(exe) { UseShellExecute = true });
            return true;
        }
        catch (Exception) { return false; } // never let an update problem stop someone playing
    }
}
