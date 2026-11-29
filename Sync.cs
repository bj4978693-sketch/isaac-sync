using System.Diagnostics;
using System.Net.Http.Headers;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace IsaacSync;

/// <summary>Settings for this PC: %APPDATA%\IsaacSync\config.json. The token is encrypted for this Windows user.</summary>
public class Config
{
    public static readonly string Dir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "IsaacSync");
    static readonly string FilePath = Path.Combine(Dir, "config.json");

    public string User { get; set; } = "";
    public string TokenProtected { get; set; } = "";
    public string GameExe { get; set; } = "";
    /// <summary>Git blob sha of each file as of the last sync ("folder/name" -> sha).</summary>
    public Dictionary<string, string> Synced { get; set; } = new();

    public string Token
    {
        get => TokenProtected == "" ? "" : Encoding.UTF8.GetString(ProtectedData.Unprotect(Convert.FromBase64String(TokenProtected), null, DataProtectionScope.CurrentUser));
        set => TokenProtected = Convert.ToBase64String(ProtectedData.Protect(Encoding.UTF8.GetBytes(value), null, DataProtectionScope.CurrentUser));
    }

    public static Config Load()
    {
        try { return JsonSerializer.Deserialize<Config>(File.ReadAllText(FilePath)) ?? new Config(); }
        catch (Exception) { return new Config(); }
    }

    public void Save()
    {
        Directory.CreateDirectory(Dir);
        File.WriteAllText(FilePath, JsonSerializer.Serialize(this, new JsonSerializerOptions { WriteIndented = true }));
    }
}

/// <summary>Keeps Isaac's save files in a private GitHub repo (owner/isaac-saves) in step across PCs.</summary>
public class Sync
{
    public const string Repo = "isaac-saves";
    readonly HttpClient http = new() { BaseAddress = new Uri("https://api.github.com/") };
    readonly Config cfg;
    readonly Action<string> status;

    /// <summary>Where each Isaac build keeps its saves, by the folder name used in the repo.</summary>
    public static readonly Dictionary<string, string> Folders = new()
    {
        ["onlinefix"] = @"C:\Users\Public\Documents\OnlineFix\250900\Saves",
        ["mygames"] = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments), "My Games", "Binding of Isaac Repentance+"),
    };

    public Sync(Config cfg, Action<string> status)
    {
        this.cfg = cfg;
        this.status = status;
        http.DefaultRequestHeaders.UserAgent.ParseAdd("IsaacSync");
        http.DefaultRequestHeaders.Accept.ParseAdd("application/vnd.github+json");
        http.DefaultRequestHeaders.Authorization = new AuthenticationHeaderValue("Bearer", cfg.Token);
    }

    static bool IsSave(string name) => name.EndsWith(".dat", StringComparison.OrdinalIgnoreCase);

    public static string BlobSha(byte[] data)
    {
        var head = Encoding.ASCII.GetBytes($"blob {data.Length}\0");
        return Convert.ToHexString(SHA1.HashData(head.Concat(data).ToArray())).ToLowerInvariant();
    }

    async Task<JsonNode?> Get(string url)
    {
        var r = await http.GetAsync(url);
        if (r.StatusCode == System.Net.HttpStatusCode.NotFound) return null;
        r.EnsureSuccessStatusCode();
        return JsonNode.Parse(await r.Content.ReadAsStringAsync());
    }

    /// <summary>Checks the token belongs to the username, and makes the private saves repo on first use.</summary>
    public async Task Login()
    {
        var me = await Get("user") ?? throw new Exception("GitHub didn't accept that token.");
        var login = me["login"]!.GetValue<string>();
        if (!login.Equals(cfg.User, StringComparison.OrdinalIgnoreCase))
            throw new Exception($"That token belongs to {login}, not {cfg.User}.");
        cfg.User = login;
        if (await Get($"repos/{login}/{Repo}") == null)
        {
            var r = await http.PostAsync("user/repos", Json(new JsonObject { ["name"] = Repo, ["private"] = true, ["auto_init"] = true,
                ["description"] = "Binding of Isaac saves, kept in sync by Isaac Sync" }));
            if (!r.IsSuccessStatusCode) throw new Exception("Couldn't create the private saves repo: " + await r.Content.ReadAsStringAsync());
        }
    }

    static StringContent Json(JsonNode n) => new(n.ToJsonString(), Encoding.UTF8, "application/json");

    async Task<Dictionary<string, string>> Remote(string folder)
    {
        var list = await Get($"repos/{cfg.User}/{Repo}/contents/{folder}") as JsonArray;
        return (list ?? new JsonArray()).Where(f => f!["type"]!.GetValue<string>() == "file")
            .ToDictionary(f => f!["name"]!.GetValue<string>(), f => f!["sha"]!.GetValue<string>());
    }

    static string Backup(string file)
    {
        var dir = Path.Combine(Config.Dir, "backups", DateTime.Now.ToString("yyyyMMdd-HHmmss"));
        Directory.CreateDirectory(dir);
        var target = Path.Combine(dir, Path.GetFileName(Path.GetDirectoryName(file)!) + "_" + Path.GetFileName(file));
        File.Copy(file, target, true);
        return target;
    }

    /// <summary>Before playing: take every save another PC changed since this one last synced.
    /// If both changed, the newer one wins and the other is backed up.</summary>
    public async Task Download()
    {
        foreach (var (folder, path) in Folders)
        {
            status($"Checking {folder} saves...");
            foreach (var (name, sha) in await Remote(folder))
            {
                if (!IsSave(name)) continue;
                var local = Path.Combine(path, name);
                var key = $"{folder}/{name}";
                var localSha = File.Exists(local) ? BlobSha(File.ReadAllBytes(local)) : null;
                if (localSha == sha) { cfg.Synced[key] = sha; continue; }
                cfg.Synced.TryGetValue(key, out var last);
                bool localChanged = localSha != null && localSha != last;
                // only ours changed, or both changed and ours is newer: keep ours, Upload sends it later
                if (localChanged && (last == sha || !await RemoteIsNewer(key, local))) continue;
                var data = await Get($"repos/{cfg.User}/{Repo}/contents/{folder}/{name}");
                var bytes = Convert.FromBase64String(data!["content"]!.GetValue<string>().Replace("\n", ""));
                Directory.CreateDirectory(path);
                if (File.Exists(local)) Backup(local);
                File.WriteAllBytes(local, bytes);
                cfg.Synced[key] = sha;
                status($"Got newer {name}");
            }
        }
        cfg.Save();
    }

    async Task<bool> RemoteIsNewer(string key, string local)
    {
        var commits = await Get($"repos/{cfg.User}/{Repo}/commits?path={Uri.EscapeDataString(key)}&per_page=1") as JsonArray;
        var date = commits?.FirstOrDefault()?["commit"]?["committer"]?["date"]?.GetValue<DateTime>();
        return date == null || date.Value.ToUniversalTime() > File.GetLastWriteTimeUtc(local);
    }

    /// <summary>After playing: upload every save that changed on this PC.</summary>
    public async Task Upload()
    {
        foreach (var (folder, path) in Folders)
        {
            if (!Directory.Exists(path)) continue;
            status($"Uploading {folder} saves...");
            var remote = await Remote(folder);
            foreach (var file in Directory.GetFiles(path).Where(f => IsSave(Path.GetFileName(f))))
            {
                var name = Path.GetFileName(file);
                var bytes = File.ReadAllBytes(file);
                var sha = BlobSha(bytes);
                if (remote.TryGetValue(name, out var rsha) && rsha == sha) { cfg.Synced[$"{folder}/{name}"] = sha; continue; }
                var body = new JsonObject
                {
                    ["message"] = $"{Environment.MachineName}: {folder}/{name}",
                    ["content"] = Convert.ToBase64String(bytes),
                };
                if (rsha != null) body["sha"] = rsha;
                var r = await http.PutAsync($"repos/{cfg.User}/{Repo}/contents/{folder}/{name}", Json(body));
                if (!r.IsSuccessStatusCode) throw new Exception($"Upload of {name} failed: {(int)r.StatusCode}");
                cfg.Synced[$"{folder}/{name}"] = sha;
            }
        }
        cfg.Save();
    }

    public static bool GameRunning => Process.GetProcessesByName("isaac-ng").Length > 0;
}
