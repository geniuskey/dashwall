using Microsoft.Web.WebView2.Core;

namespace DashWall;

/// <summary>
/// 로그인 창과 배경화면이 하나의 WebView2 환경(=같은 프로필, 같은 브라우저 프로세스)을 공유한다.
/// 그래서 로그인 창에서 받은 쿠키/세션이 배경화면에 그대로 적용된다.
/// </summary>
static class Browser
{
    static Task<CoreWebView2Environment>? _env;

    public static string UserDataFolder => Path.Combine(AppSettings.Dir, "WebView2");

    public static Task<CoreWebView2Environment> GetEnvironmentAsync() => _env ??= CreateAsync();

    static async Task<CoreWebView2Environment> CreateAsync()
    {
        var options = new CoreWebView2EnvironmentOptions
        {
            // Entra ID(Azure AD) 계정으로 로그인된 PC 라면 SSO 가 자동으로 되도록
            AllowSingleSignOnUsingOSPrimaryAccount = true,
            AdditionalBrowserArguments = AppSettings.Current.BrowserArguments ?? "",
        };
        try
        {
            return await CoreWebView2Environment.CreateAsync(null, UserDataFolder, options);
        }
        catch
        {
            _env = null; // 다음 호출에서 재시도
            throw;
        }
    }

    /// <summary>
    /// 세션 쿠키(만료일 없음)는 브라우저 프로세스가 끝나면 사라진다.
    /// 배경화면은 재부팅 후에도 로그인 상태여야 하므로 만료일을 붙여 영구 쿠키로 바꾼다.
    /// </summary>
    public static async Task PersistSessionCookiesAsync(CoreWebView2 core, int days)
    {
        var manager = core.CookieManager;
        var cookies = await manager.GetCookiesAsync(null);
        var expires = DateTime.Now.AddDays(Math.Max(1, days));
        foreach (var c in cookies)
        {
            if (!c.IsSession) continue;
            c.Expires = expires;
            manager.AddOrUpdateCookie(c);
        }
    }
}
