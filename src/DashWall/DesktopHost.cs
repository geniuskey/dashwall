using System.Runtime.InteropServices;
using System.Text;

namespace DashWall;

/// <summary>
/// 창을 바탕화면 아이콘 "뒤", 기본 배경 이미지 "앞"에 끼워 넣는 Win32 처리.
///
/// Progman 에 0x052C 를 보내면 Explorer 가 아이콘 레이어(SHELLDLL_DefView)와
/// 배경 이미지 사이에 WorkerW 창을 만든다. 우리 창을 그 WorkerW 의 자식으로 붙이면 배경화면이 된다.
///  - Windows 10 ~ 11 23H2: WorkerW 는 SHELLDLL_DefView 를 가진 최상위 창 다음의 최상위 WorkerW
///  - Windows 11 24H2 이상: WorkerW 가 Progman 의 자식으로 생성됨
/// </summary>
static class DesktopHost
{
    public static void Attach(IntPtr hwnd, Rectangle screenBounds)
    {
        var host = FindHost();
        SetParent(hwnd, host);

        // 입력 완전 차단: 비활성 창(과 그 자식인 WebView2)은 마우스/키보드 입력을 받지 않는다.
        EnableWindow(hwnd, false);

        // 화면 좌표 -> 부모(WorkerW) 클라이언트 좌표
        var pt = new POINT { X = screenBounds.X, Y = screenBounds.Y };
        ScreenToClient(host, ref pt);
        SetWindowPos(hwnd, IntPtr.Zero, pt.X, pt.Y, screenBounds.Width, screenBounds.Height,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }

    static IntPtr FindHost()
    {
        var progman = FindWindow("Progman", null);
        if (progman == IntPtr.Zero) throw new InvalidOperationException("Progman 창을 찾지 못했습니다. (Explorer 가 실행 중인지 확인)");

        SendMessageTimeout(progman, 0x052C, IntPtr.Zero, IntPtr.Zero, SMTO_NORMAL, 1000, out _);
        SendMessageTimeout(progman, 0x052C, (IntPtr)0xD, (IntPtr)1, SMTO_NORMAL, 1000, out _);

        // Windows 11 24H2+
        var child = FindWindowEx(progman, IntPtr.Zero, "WorkerW", null);
        if (child != IntPtr.Zero) return child;

        // Windows 10 ~ 11 23H2
        var worker = IntPtr.Zero;
        EnumWindows((top, _) =>
        {
            if (FindWindowEx(top, IntPtr.Zero, "SHELLDLL_DefView", null) != IntPtr.Zero)
                worker = FindWindowEx(IntPtr.Zero, top, "WorkerW", null);
            return worker == IntPtr.Zero;
        }, IntPtr.Zero);

        return worker != IntPtr.Zero ? worker : progman;
    }

    /// <summary>우리 창을 떼어낸 뒤 WorkerW 에 남은 마지막 프레임을 지우고 원래 배경을 다시 그리게 한다.</summary>
    public static void RestoreWallpaper()
    {
        var sb = new StringBuilder(1024);
        if (SystemParametersInfo(SPI_GETDESKWALLPAPER, (uint)sb.Capacity, sb, 0))
            SystemParametersInfo(SPI_SETDESKWALLPAPER, 0, sb.ToString(), SPIF_UPDATEINIFILE);
    }

    // ---- Win32 ----
    const uint SMTO_NORMAL = 0x0;
    const uint SWP_NOZORDER = 0x0004, SWP_NOACTIVATE = 0x0010, SWP_SHOWWINDOW = 0x0040;
    const uint SPI_SETDESKWALLPAPER = 0x0014, SPI_GETDESKWALLPAPER = 0x0073, SPIF_UPDATEINIFILE = 0x01;

    [StructLayout(LayoutKind.Sequential)] struct POINT { public int X, Y; }
    delegate bool EnumWindowsProc(IntPtr hwnd, IntPtr lParam);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindow(string? cls, string? name);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string? cls, string? name);
    [DllImport("user32.dll")] static extern IntPtr SendMessageTimeout(IntPtr hwnd, uint msg, IntPtr w, IntPtr l, uint flags, uint timeout, out IntPtr result);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumWindowsProc cb, IntPtr lParam);
    [DllImport("user32.dll")] static extern IntPtr SetParent(IntPtr child, IntPtr parent);
    [DllImport("user32.dll")] static extern bool EnableWindow(IntPtr hwnd, bool enable);
    [DllImport("user32.dll")] static extern bool ScreenToClient(IntPtr hwnd, ref POINT pt);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr hwnd, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern bool SystemParametersInfo(uint action, uint param, StringBuilder pv, uint winIni);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern bool SystemParametersInfo(uint action, uint param, string pv, uint winIni);
}

/// <summary>Explorer 가 재시작되면(크래시 등) WorkerW 와 함께 우리 창도 사라지므로 다시 만들어야 한다.</summary>
sealed class ExplorerWatcher : NativeWindow, IDisposable
{
    static readonly int WM_TASKBARCREATED = (int)RegisterWindowMessage("TaskbarCreated");
    readonly Action _onRestart;

    public ExplorerWatcher(Action onRestart)
    {
        _onRestart = onRestart;
        CreateHandle(new CreateParams()); // 브로드캐스트를 받아야 하므로 message-only 창이 아닌 숨김 최상위 창
    }

    protected override void WndProc(ref Message m)
    {
        if (m.Msg == WM_TASKBARCREATED) _onRestart();
        base.WndProc(ref m);
    }

    public void Dispose() => DestroyHandle();

    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern uint RegisterWindowMessage(string msg);
}
