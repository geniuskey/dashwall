using Microsoft.Win32;

namespace DashWall;

/// <summary>트레이 아이콘이 앱의 본체. 배경화면 창들과 로그인/설정 창을 관리한다.</summary>
sealed class TrayContext : ApplicationContext
{
    readonly NotifyIcon _tray;
    readonly ToolStripMenuItem _pauseItem;
    readonly List<WallpaperWindow> _walls = [];
    readonly ExplorerWatcher _explorer;
    readonly System.Windows.Forms.Timer _rebuildDebounce = new() { Interval = 1500 };
    LoginWindow? _login;
    bool _settingsOpen;
    DateTime _lastLoginNotice = DateTime.MinValue;
    bool _errorShown;

    public TrayContext()
    {
        _pauseItem = new ToolStripMenuItem("일시 정지", null, (_, _) => { _pauseItem!.Checked = !_pauseItem.Checked; Rebuild(); });
        var menu = new ContextMenuStrip();
        menu.Items.Add("로그인 / 브라우저 열기", null, (_, _) => ShowLogin());
        menu.Items.Add("새로고침", null, (_, _) => _walls.ForEach(w => w.GoHome()));
        menu.Items.Add(_pauseItem);
        menu.Items.Add("설정...", null, (_, _) => ShowSettings());
        menu.Items.Add(new ToolStripSeparator());
        menu.Items.Add("종료", null, (_, _) => Quit());

        _tray = new NotifyIcon
        {
            Icon = SystemIcons.Application,
            Text = "DashWall",
            Visible = true,
            ContextMenuStrip = menu,
        };
        _tray.DoubleClick += (_, _) => ShowLogin();
        _tray.BalloonTipClicked += (_, _) => ShowLogin();

        // 모니터 추가/해상도 변경, Explorer 재시작 시 다시 붙이기 (연달아 오는 이벤트는 묶어서 한 번만)
        _rebuildDebounce.Tick += (_, _) => { _rebuildDebounce.Stop(); Rebuild(); };
        SystemEvents.DisplaySettingsChanged += OnDisplayChanged;
        _explorer = new ExplorerWatcher(ScheduleRebuild);

        if (string.IsNullOrWhiteSpace(AppSettings.Current.Url))
            ShowSettings();
        else
            Rebuild();
    }

    void OnDisplayChanged(object? sender, EventArgs e) => ScheduleRebuild();

    void ScheduleRebuild()
    {
        _rebuildDebounce.Stop();
        _rebuildDebounce.Start();
    }

    void Rebuild()
    {
        foreach (var w in _walls)
        {
            try { w.Close(); w.Dispose(); } catch { /* Explorer 재시작으로 이미 파괴된 창 */ }
        }
        _walls.Clear();

        var s = AppSettings.Current;
        if (_pauseItem.Checked || string.IsNullOrWhiteSpace(s.Url))
        {
            DesktopHost.RestoreWallpaper();
            return;
        }

        Screen[] screens = s.AllMonitors ? Screen.AllScreens : [Screen.PrimaryScreen!];
        foreach (var screen in screens)
        {
            var w = new WallpaperWindow(screen, s);
            w.LoginRequired += OnLoginRequired;
            w.Failed += OnWallpaperFailed;
            _walls.Add(w);
            w.Show();
        }
    }

    void OnLoginRequired()
    {
        if (_login is not null || DateTime.Now - _lastLoginNotice < TimeSpan.FromMinutes(30)) return;
        _lastLoginNotice = DateTime.Now;
        _tray.ShowBalloonTip(10_000, "DashWall", "대시보드 로그인이 필요합니다. 여기를 클릭해 로그인하세요.", ToolTipIcon.Warning);
    }

    void OnWallpaperFailed(Exception ex)
    {
        if (_errorShown) return;
        _errorShown = true;
        MessageBox.Show(ErrorText.Describe(ex), "DashWall", MessageBoxButtons.OK, MessageBoxIcon.Error);
    }

    void ShowLogin()
    {
        var url = AppSettings.Current.Url;
        if (string.IsNullOrWhiteSpace(url)) { ShowSettings(); return; }
        if (_login is not null) { _login.Activate(); return; }

        _login = new LoginWindow(url);
        _login.FormClosed += (_, _) =>
        {
            var applied = _login!.Applied;
            _login.Dispose();
            _login = null;
            _errorShown = false;
            if (applied) Rebuild(); // URL 이 바뀌었을 수도 있으니 새로 만든다
        };
        _login.Show();
    }

    void ShowSettings()
    {
        if (_settingsOpen) return;
        _settingsOpen = true;
        try
        {
            using var form = new SettingsForm();
            if (form.ShowDialog() != DialogResult.OK) return;
            Rebuild();
            // 처음 설정했거나 URL 이 바뀌었으면 바로 로그인 창을 띄운다
            if (form.PreviousUrl != AppSettings.Current.Url) ShowLogin();
        }
        finally { _settingsOpen = false; }
    }

    void Quit()
    {
        SystemEvents.DisplaySettingsChanged -= OnDisplayChanged;
        _rebuildDebounce.Dispose();
        _explorer.Dispose();
        _login?.Close();
        foreach (var w in _walls) { try { w.Close(); w.Dispose(); } catch { } }
        _walls.Clear();
        DesktopHost.RestoreWallpaper();
        _tray.Visible = false;
        _tray.Dispose();
        ExitThread();
    }
}
