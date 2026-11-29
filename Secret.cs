namespace IsaacSync;

/// <summary>The saves-only GitHub token, built in from token.txt (never committed). It can read and write
/// bj4978693-sketch/isaac-saves and nothing else, so it's safe enough to ship inside the exe.</summary>
static class Secret
{
    public static readonly string Token = Read();

    static string Read()
    {
        using var s = typeof(Secret).Assembly.GetManifestResourceStream("token");
        return s == null ? "" : new StreamReader(s).ReadToEnd().Trim();
    }
}
