using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;

namespace DashWall;

/// <summary>모니터 하나를 덮는 배경화면 창. 클릭/키보드 입력은 받지 않는다.</summary>
sealed class WallpaperWindow : Form
{
    const int WS_EX_TRANSPARENT = 0x20, WS_EX_TOOLWINDOW = 0x80, WS_EX_NOACTIVATE = 0x08000000;

    const string HideScrollbarScript = """
        (() => {
          const s = document.createElement('style');
          s.textContent = '::-webkit-scrollbar{display:none!important} html,body{scrollbar-width:none!important}';
          (document.head || document.documentElement).appendChild(s);
        })();
        """;

    readonly Screen _screen;
    readonly AppSettings _settings;
    readonly WebView2 _web = new() { Dock = DockStyle.Fill, DefaultBackgroundColor = Color.Black };
    readonly System.Windows.Forms.Timer _reloadTimer = new();
    readonly System.Windows.Forms.Timer _retryTimer = new() { Interval = 30_000 };
    readonly System.Windows.Forms.Timer _loginCheckTimer = new() { Interval = 20_000 };

    /// <summary>대시보드가 아닌 다른 호스트(=SSO 로그인 페이지)에 머물러 있을 때.</summary>
    public event Action? LoginRequired;
    public event Action<Exception>? Failed;

    public WallpaperWindow(Screen screen, AppSettings settings)
    {
        _screen = screen;
        _settings = settings;

        FormBorderStyle = FormBorderStyle.None;
        ShowInTaskbar = false;
        StartPosition = FormStartPosition.Manual;
        AutoScaleMode = AutoScaleMode.None;
        BackColor = Color.Black;
        Bounds = screen.Bounds;
        Controls.Add(_web);

        if (settings.ReloadMinutes > 0)
        {
            _reloadTimer.Interval = settings.ReloadMinutes * 60_000;
            _reloadTimer.Tick += (_, _) => GoHome();
        }
        _retryTimer.Tick += (_, _) => { _retryTimer.Stop(); GoHome(); };
        _loginCheckTimer.Tick += (_, _) =>
        {
            _loginCheckTimer.Stop();
            if (_web.CoreWebView2 is { } core && !AppSettings.SameHost(core.Source, _settings.Url))
                LoginRequired?.Invoke();
        };
    }

    protected override CreateParams CreateParams
    {
        get
        {
            var cp = base.CreateParams;
            cp.ExStyle |= WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT; // Alt+Tab 제외, 포커스/히트테스트 안 받음
            return cp;
        }
    }

    protected override bool ShowWithoutActivation => true;

    protected override async void OnShown(EventArgs e)
    {
        base.OnShown(e);
        try
        {
            DesktopHost.Attach(Handle, _screen.Bounds);
            await InitBrowserAsync();
        }
        catch (Exception ex) when (!IsDisposed)
        {
            Failed?.Invoke(ex);
        }
        catch { /* 초기화 도중 창이 닫힘(모니터 변경 등) */ }
    }

    async Task InitBrowserAsync()
    {
        var env = await Browser.GetEnvironmentAsync();
        await _web.EnsureCoreWebView2Async(env);
        if (IsDisposed) return;

        var core = _web.CoreWebView2;
        var s = core.Settings;
        s.AreDefaultContextMenusEnabled = false;
        s.AreDefaultScriptDialogsEnabled = false; // alert() 등으로 멈추지 않게
        s.AreBrowserAcceleratorKeysEnabled = false;
        s.AreDevToolsEnabled = false;
        s.IsStatusBarEnabled = false;
        s.IsZoomControlEnabled = false;

        core.NewWindowRequested += (_, a) => a.Handled = true; // 팝업 차단
        core.NavigationCompleted += OnNavigationCompleted;

        if (_settings.HideScrollbars)
            await core.AddScriptToExecuteOnDocumentCreatedAsync(HideScrollbarScript);

        _web.ZoomFactor = Math.Clamp(_settings.ZoomPercent, 25, 400) / 100.0;
        GoHome();
        if (_settings.ReloadMinutes > 0) _reloadTimer.Start();
    }

    void OnNavigationCompleted(object? sender, CoreWebView2NavigationCompletedEventArgs e)
    {
        if (!e.IsSuccess)
        {
            // 부팅 직후 네트워크/VPN 이 아직 안 붙은 경우 등: 잠시 후 재시도
            if (e.WebErrorStatus != CoreWebView2WebErrorStatus.OperationCanceled) _retryTimer.Start();
            return;
        }
        // SSO 는 여러 번 리다이렉트되므로 잠시 기다렸다가도 여전히 다른 호스트면 로그인 필요로 판단
        _loginCheckTimer.Stop();
        if (!AppSettings.SameHost(_web.CoreWebView2.Source, _settings.Url)) _loginCheckTimer.Start();
    }

    public void GoHome()
    {
        if (_web.CoreWebView2 is { } core && !string.IsNullOrEmpty(_settings.Url))
            core.Navigate(_settings.Url);
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing)
        {
            _reloadTimer.Dispose();
            _retryTimer.Dispose();
            _loginCheckTimer.Dispose();
            _web.Dispose();
        }
        base.Dispose(disposing);
    }
}
