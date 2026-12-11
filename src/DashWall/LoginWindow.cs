using Microsoft.Web.WebView2.WinForms;

namespace DashWall;

/// <summary>
/// 일반 브라우저 창. 여기서 로그인(SSO, OTP 등)을 마치고 "완료"를 누르면 배경화면에 적용된다.
/// 배경화면과 같은 WebView2 프로필을 쓰므로 로그인 상태가 공유된다.
/// </summary>
sealed class LoginWindow : Form
{
    readonly WebView2 _web = new() { Dock = DockStyle.Fill };
    readonly TextBox _address = new() { Dock = DockStyle.Fill, Margin = new Padding(6, 7, 6, 3) };
    readonly string _startUrl;

    /// <summary>"완료"로 닫혔는지 여부.</summary>
    public bool Applied { get; private set; }

    public LoginWindow(string url)
    {
        _startUrl = url;
        Text = "DashWall — 로그인 후 [완료]를 누르세요";
        Size = new Size(1280, 860);
        StartPosition = FormStartPosition.CenterScreen;

        var back = new Button { Text = "←", AutoSize = true };
        var reload = new Button { Text = "새로고침", AutoSize = true };
        var apply = new Button { Text = "완료 — 배경화면에 적용", AutoSize = true, Font = new Font(Font, FontStyle.Bold) };
        back.Click += (_, _) => { if (_web.CanGoBack) _web.GoBack(); };
        reload.Click += (_, _) => _web.Reload();
        apply.Click += async (_, _) => await ApplyAsync();
        _address.KeyDown += (_, e) =>
        {
            if (e.KeyCode != Keys.Enter) return;
            e.SuppressKeyPress = true;
            if (AppSettings.NormalizeUrl(_address.Text) is { } u) _web.CoreWebView2?.Navigate(u);
        };

        var bar = new TableLayoutPanel { Dock = DockStyle.Top, Height = 40, ColumnCount = 4, Padding = new Padding(4) };
        bar.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
        bar.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
        bar.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        bar.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
        bar.Controls.AddRange([back, reload, _address, apply]);

        // Dock 순서: 나중에 추가한 bar 가 먼저 위를 차지하고, _web 이 나머지를 채움
        Controls.Add(_web);
        Controls.Add(bar);
    }

    protected override async void OnLoad(EventArgs e)
    {
        base.OnLoad(e);
        try
        {
            await _web.EnsureCoreWebView2Async(await Browser.GetEnvironmentAsync());
            _web.CoreWebView2.SourceChanged += (_, _) => _address.Text = _web.CoreWebView2.Source;
            // 팝업(SSO 창 등)은 기본 동작대로 허용 — 같은 프로필의 새 창으로 열린다.
            _web.CoreWebView2.Navigate(_startUrl);
        }
        catch (Exception ex)
        {
            MessageBox.Show(this, ErrorText.Describe(ex), "DashWall", MessageBoxButtons.OK, MessageBoxIcon.Error);
            Close();
        }
    }

    async Task ApplyAsync()
    {
        var core = _web.CoreWebView2;
        if (core is null) return;

        var settings = AppSettings.Current.Clone();
        var current = core.Source;

        // 로그인 후 특정 대시보드 페이지로 이동했다면 그 주소를 배경화면 URL 로 쓸지 묻는다.
        if (AppSettings.NormalizeUrl(current) is { } cur && cur != settings.Url && AppSettings.SameHost(cur, settings.Url))
        {
            var r = MessageBox.Show(this, $"현재 페이지를 배경화면 URL 로 저장할까요?\n\n{cur}", "DashWall",
                MessageBoxButtons.YesNoCancel, MessageBoxIcon.Question);
            if (r == DialogResult.Cancel) return;
            if (r == DialogResult.Yes) settings.Url = cur;
        }

        if (settings.PersistSessionCookies)
            await Browser.PersistSessionCookiesAsync(core, settings.PersistDays);

        settings.Save();
        Applied = true;
        Close();
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing) _web.Dispose();
        base.Dispose(disposing);
    }
}

static class ErrorText
{
    public static string Describe(Exception ex) => ex is Microsoft.Web.WebView2.Core.WebView2RuntimeNotFoundException
        ? "WebView2 런타임이 설치되어 있지 않습니다.\nhttps://go.microsoft.com/fwlink/p/?LinkId=2124703 에서 설치해 주세요."
        : ex.Message;
}
