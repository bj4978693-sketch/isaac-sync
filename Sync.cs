using System.Diagnostics;
using System.Net.Http.Headers;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace IsaacSync;

/// <summary>Settings for this PC: %APPDATA%\IsaacSync\config.json. The password is encrypted for this Windows user.</summary>
public class Config
{
    public static readonly string Dir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "IsaacSync");
    static readonly string FilePath = Path.Combine(Dir, "config.json");

    public string User { get; set; } = "";
    public string PasswordProtected { get; set; } = "";
    public string GameExe { get; set; } = "";
    /// <summary>Git blob sha of each file as of the last sync ("folder/name" -> sha).</summary>
    public Dictionary<string, string> Synced { get; set; } = new();

    public string Password
    {
        get => PasswordProtected == "" ? "" : Encoding.UTF8.GetString(ProtectedData.Unprotect(Convert.FromBase64String(PasswordProtected), null, DataProtectionScope.CurrentUser));
        set => PasswordProtected = Convert.ToBase64String(ProtectedData.Protect(Encoding.UTF8.GetBytes(value), null, DataProtectionScope.CurrentUser));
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

/// <summary>Keeps Isaac's save files in step across PCs. Everyone's saves live in one private GitHub repo,
/// each account under users/&lt;name&gt;/, reached with a token that can only touch that repo (Secret.Token).</summary>
public class Sync
{
    public static string Repo = "bj4978693-sketch/isaac-saves";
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
        http.DefaultRequestHeaders.Authorization = new AuthenticationHeaderValue("Bearer", Secret.Token);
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

    public static bool ValidName(string u) => System.Text.RegularExpressions.Regex.IsMatch(u, "^[A-Za-z0-9_-]{3,20}$");

    string Account => $"repos/{Repo}/contents/users/{cfg.User.ToLowerInvariant()}/account.json";

    static string Hash(string password, byte[] salt) =>
        Convert.ToBase64String(Rfc2898DeriveBytes.Pbkdf2(password, salt, 200_000, HashAlgorithmName.SHA256, 32));

    /// <summary>Logs in, or makes the account first. Passwords are never stored in the repo, only a salted PBKDF2 hash.</summary>
    public async Task Login(bool create)
    {
        if (!ValidName(cfg.User)) throw new Exception("Username: 3-20 letters, numbers, - or _.");
        if (cfg.Password.Length < 4) throw new Exception("Password: at least 4 characters.");
        var existing = await Get(Account);
        if (create)
        {
            if (existing != null) throw new Exception("That username is taken. Pick another, or log in.");
            var salt = RandomNumberGenerator.GetBytes(16);
            var acct = new JsonObject { ["salt"] = Convert.ToBase64String(salt), ["hash"] = Hash(cfg.Password, salt) };
            var r = await http.PutAsync(Account, Json(new JsonObject { ["message"] = $"new account {cfg.User}",
                ["content"] = Convert.ToBase64String(Encoding.UTF8.GetBytes(acct.ToJsonString())) }));
            if (!r.IsSuccessStatusCode) throw new Exception($"Couldn't create the account ({(int)r.StatusCode}).");
            return;
        }
        if (existing == null) throw new Exception("No account with that username. Press Create account.");
        var stored = JsonNode.Parse(Encoding.UTF8.GetString(Convert.FromBase64String(existing["content"]!.GetValue<string>().Replace("\n", ""))))!;
        var hash = Hash(cfg.Password, Convert.FromBase64String(stored["salt"]!.GetValue<string>()));
        if (!CryptographicOperations.FixedTimeEquals(Encoding.ASCII.GetBytes(hash), Encoding.ASCII.GetBytes(stored["hash"]!.GetValue<string>())))
            throw new Exception("Wrong password.");
    }

    string Dir(string path) => $"users/{cfg.User.ToLowerInvariant()}/{path}";

    static StringContent Json(JsonNode n) => new(n.ToJsonString(), Encoding.UTF8, "application/json");

    async Task<Dictionary<string, string>> Remote(string folder)
    {
        var list = await Get($"repos/{Repo}/contents/{Dir(folder)}") as JsonArray;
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
                var data = await Get($"repos/{Repo}/contents/{Dir(folder)}/{name}");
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
        var commits = await Get($"repos/{Repo}/commits?path={Uri.EscapeDataString(Dir(key))}&per_page=1") as JsonArray;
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
                var r = await http.PutAsync($"repos/{Repo}/contents/{Dir(folder)}/{name}", Json(body));
                if (!r.IsSuccessStatusCode) throw new Exception($"Upload of {name} failed: {(int)r.StatusCode}");
                cfg.Synced[$"{folder}/{name}"] = sha;
            }
        }
        cfg.Save();
    }

    public static bool GameRunning => Process.GetProcessesByName("isaac-ng").Length > 0;
}
