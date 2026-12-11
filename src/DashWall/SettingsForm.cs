using Microsoft.Win32;

namespace DashWall;

sealed class SettingsForm : Form
{
    const string RunKey = @"Software\Microsoft\Windows\CurrentVersion\Run";
    const string RunName = "DashWall";

    readonly TextBox _url = new() { Width = 460 };
    readonly NumericUpDown _reload = new() { Minimum = 0, Maximum = 1440, Width = 80 };
    readonly NumericUpDown _zoom = new() { Minimum = 25, Maximum = 400, Increment = 5, Width = 80 };
    readonly CheckBox _allMonitors = new() { Text = "모든 모니터에 표시 (끄면 주 모니터만)", AutoSize = true };
    readonly CheckBox _hideScroll = new() { Text = "스크롤바 숨기기", AutoSize = true };
    readonly CheckBox _persist = new() { Text = "로그인 유지 (세션 쿠키를 영구 저장 → 재부팅 후에도 재로그인 불필요)", AutoSize = true };
    readonly CheckBox _autostart = new() { Text = "Windows 시작 시 자동 실행", AutoSize = true };
    readonly TextBox _args = new() { Width = 460, PlaceholderText = "예: --auth-server-allowlist=*.corp.example.com (재시작 후 적용)" };

    public string? PreviousUrl { get; }

    public SettingsForm()
    {
        Text = "DashWall 설정";
        FormBorderStyle = FormBorderStyle.FixedDialog;
        MaximizeBox = MinimizeBox = false;
        StartPosition = FormStartPosition.CenterScreen;
        AutoSize = true;
        AutoSizeMode = AutoSizeMode.GrowAndShrink;
        Padding = new Padding(12);

        var s = AppSettings.Current;
        PreviousUrl = s.Url;
        _url.Text = s.Url;
        _reload.Value = Math.Clamp(s.ReloadMinutes, 0, 1440);
        _zoom.Value = Math.Clamp(s.ZoomPercent, 25, 400);
        _allMonitors.Checked = s.AllMonitors;
        _hideScroll.Checked = s.HideScrollbars;
        _persist.Checked = s.PersistSessionCookies;
        _args.Text = s.BrowserArguments;
        _autostart.Checked = IsAutostart();

        var t = new TableLayoutPanel { ColumnCount = 2, AutoSize = true, Dock = DockStyle.Fill };
        void Row(string label, Control c)
        {
            t.Controls.Add(new Label { Text = label, AutoSize = true, Anchor = AnchorStyles.Left, Margin = new Padding(3, 6, 12, 3) });
            t.Controls.Add(c);
        }
        Row("대시보드 URL", _url);
        Row("새로고침 주기 (분, 0=안 함)", _reload);
        Row("확대 비율 (%)", _zoom);
        Row("", _allMonitors);
        Row("", _hideScroll);
        Row("", _persist);
        Row("", _autostart);
        Row("추가 브라우저 인자", _args);

        var ok = new Button { Text = "저장", AutoSize = true };
        var cancel = new Button { Text = "취소", AutoSize = true, DialogResult = DialogResult.Cancel };
        ok.Click += (_, _) => Save();
        var buttons = new FlowLayoutPanel { FlowDirection = FlowDirection.RightToLeft, AutoSize = true, Dock = DockStyle.Fill, Margin = new Padding(0, 12, 0, 0) };
        buttons.Controls.AddRange([cancel, ok]);
        t.Controls.Add(new Label());
        t.Controls.Add(buttons);

        Controls.Add(t);
        AcceptButton = ok;
        CancelButton = cancel;
    }

    void Save()
    {
        var url = AppSettings.NormalizeUrl(_url.Text);
        if (url is null)
        {
            MessageBox.Show(this, "http:// 또는 https:// 로 시작하는 올바른 URL 을 입력해 주세요.", "DashWall",
                MessageBoxButtons.OK, MessageBoxIcon.Warning);
            return;
        }

        var s = AppSettings.Current.Clone();
        s.Url = url;
        s.ReloadMinutes = (int)_reload.Value;
        s.ZoomPercent = (int)_zoom.Value;
        s.AllMonitors = _allMonitors.Checked;
        s.HideScrollbars = _hideScroll.Checked;
        s.PersistSessionCookies = _persist.Checked;
        s.BrowserArguments = _args.Text.Trim();
        s.Save();
        SetAutostart(_autostart.Checked);

        DialogResult = DialogResult.OK;
        Close();
    }

    static bool IsAutostart()
    {
        using var key = Registry.CurrentUser.OpenSubKey(RunKey);
        return key?.GetValue(RunName) is string;
    }

    static void SetAutostart(bool enable)
    {
        using var key = Registry.CurrentUser.CreateSubKey(RunKey);
        if (enable) key.SetValue(RunName, $"\"{Environment.ProcessPath}\"");
        else key.DeleteValue(RunName, throwOnMissingValue: false);
    }
}
