# DashWall

URL 을 지정하면 그 웹페이지(사내 대시보드 등)를 Windows 바탕화면 배경으로 띄워 두는 도구.

- **로그인 모드**: 일반 브라우저 창에서 SSO/OTP 등 로그인을 끝까지 진행
- **배경화면 모드**: 바탕화면 아이콘 뒤에 페이지를 표시. 클릭·키보드 입력은 받지 않음 (클릭은 평소처럼 바탕화면으로 감)

## 사용법

1. `DashWall.exe` 실행 → 처음에는 설정 창이 뜸 → 대시보드 URL 입력 후 저장
2. 로그인 창이 열림 → 로그인 → (원하는 대시보드 페이지로 이동) → **완료 — 배경화면에 적용**
3. 이후에는 트레이 아이콘으로 조작
   - 더블클릭 / `로그인 / 브라우저 열기`: 세션이 만료됐거나 페이지를 조작해야 할 때
   - `새로고침`, `일시 정지`, `설정...`, `종료`

세션이 만료돼 SSO 페이지로 넘어가면 트레이 알림이 뜨고, 알림을 클릭하면 로그인 창이 열린다.

## 설정 (`%LOCALAPPDATA%\DashWall\settings.json`)

| 항목 | 기본값 | 설명 |
|---|---|---|
| Url | | 배경화면으로 띄울 주소 |
| ReloadMinutes | 30 | 이 주기마다 Url 로 다시 이동 (0 = 안 함) |
| ZoomPercent | 100 | 대시보드를 화면에 맞추기 위한 확대 비율 |
| AllMonitors | false | 모든 모니터에 표시 / 주 모니터만 |
| HideScrollbars | true | 스크롤바 숨김 |
| PersistSessionCookies | true | 로그인 완료 시 세션 쿠키에 만료일(PersistDays)을 붙여 재부팅 후에도 유지 |
| BrowserArguments | | WebView2 추가 인자. 사내 Windows 통합 인증(NTLM/Kerberos)이 자동으로 안 되면 `--auth-server-allowlist=*.corp.example.com` |

브라우저 프로필(쿠키 등)은 `%LOCALAPPDATA%\DashWall\WebView2` 에 저장된다.

## 빌드

Rust (stable, MSVC 툴체인) 가 설치된 Windows 에서:

```
cargo build --release
```

결과물은 `target/release/DashWall.exe` 하나다. WebView2 로더와 C 런타임을 정적 링크하므로 다른 DLL 이 필요 없다.

GitHub 에 push 하면 `.github/workflows/build.yml` 이 exe 를 빌드해 Artifact 로 올리고, `v*` 태그를 push 하면 GitHub Release 를 만든다.

```
git tag -a v0.0.3 -m "..." && git push origin v0.0.3
```

실행에는 WebView2 런타임이 필요하다 (Windows 10 최신 업데이트 / Windows 11 에는 기본 포함).

## 동작 원리

- `Progman` 에 `0x052C` 메시지를 보내면 Explorer 가 아이콘 레이어(`SHELLDLL_DefView`)와 배경 이미지 사이에 `WorkerW` 창을 만든다. 배경화면 창을 이 `WorkerW` 의 자식으로 붙인다.
  - Windows 11 24H2 부터는 `WorkerW` 가 `Progman` 의 자식이라 그쪽을 먼저 찾는다.
- 입력 차단: 배경화면 창을 `WS_DISABLED` 로 만들어(자식인 WebView2 도 함께 비활성) 입력을 받지 않고, `WS_EX_TRANSPARENT | WS_EX_NOACTIVATE` 도 지정. 위에 아이콘 레이어가 있어서 클릭은 바탕화면이 받는다.
- 로그인 창과 배경화면은 하나의 WebView2 환경(같은 프로필)을 공유하므로 로그인 상태가 그대로 넘어간다.
- 설정 창과 로그인 창의 툴바는 HTML 로 만들어 WebView2 로 띄운다 (UI 프레임워크 없이 Win32 + WebView2 만 사용).
- Explorer 재시작(`TaskbarCreated`)이나 모니터 구성 변경 시 배경화면 창을 다시 만든다. 종료할 때는 원래 배경을 다시 그리게 한다.
