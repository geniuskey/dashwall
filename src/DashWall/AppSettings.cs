using System.Text.Json;

namespace DashWall;

sealed class AppSettings
{
    public string Url { get; set; } = "";
    /// <summary>대시보드 URL 로 다시 이동하는 주기(분). 0 이면 안 함.</summary>
    public int ReloadMinutes { get; set; } = 30;
    public int ZoomPercent { get; set; } = 100;
    public bool AllMonitors { get; set; } = false;
    public bool HideScrollbars { get; set; } = true;
    /// <summary>로그인 후 세션 쿠키에 만료일을 붙여 재부팅 후에도 유지.</summary>
    public bool PersistSessionCookies { get; set; } = true;
    public int PersistDays { get; set; } = 30;
    /// <summary>WebView2 추가 인자 (예: --auth-server-allowlist=*.corp.example.com). 재시작 후 적용.</summary>
    public string BrowserArguments { get; set; } = "";

    public static string Dir =>
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "DashWall");

    static string FilePath => Path.Combine(Dir, "settings.json");

    public static AppSettings Current { get; private set; } = Load();

    static AppSettings Load()
    {
        try
        {
            if (File.Exists(FilePath))
                return JsonSerializer.Deserialize<AppSettings>(File.ReadAllText(FilePath)) ?? new();
        }
        catch { /* 손상된 설정은 기본값으로 */ }
        return new();
    }

    public void Save()
    {
        Directory.CreateDirectory(Dir);
        File.WriteAllText(FilePath, JsonSerializer.Serialize(this, new JsonSerializerOptions { WriteIndented = true }));
        Current = this;
    }

    public AppSettings Clone() => (AppSettings)MemberwiseClone();

    /// <summary>"dash.corp.com/x" 처럼 스킴이 없으면 https:// 를 붙이고, http(s) 절대 URL 만 허용.</summary>
    public static string? NormalizeUrl(string input)
    {
        var s = input.Trim();
        if (s.Length == 0) return null;
        if (!s.Contains("://")) s = "https://" + s;
        return Uri.TryCreate(s, UriKind.Absolute, out var u) && (u.Scheme == Uri.UriSchemeHttp || u.Scheme == Uri.UriSchemeHttps)
            ? u.ToString()
            : null;
    }

    public static bool SameHost(string? a, string? b) =>
        Uri.TryCreate(a, UriKind.Absolute, out var ua) &&
        Uri.TryCreate(b, UriKind.Absolute, out var ub) &&
        string.Equals(ua.Host, ub.Host, StringComparison.OrdinalIgnoreCase);
}
