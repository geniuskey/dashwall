# DashWall

<p>
  <img src="assets/dashwall-preview.png" alt="DashWall 아이콘" width="400" align="top">
  <a href="https://github.com/geniuskey/dashwall/releases/latest/download/DashWall.exe"><img src="https://img.shields.io/github/v/release/geniuskey/dashwall?label=%EB%8B%A4%EC%9A%B4%EB%A1%9C%EB%93%9C&logo=windows&style=for-the-badge&color=0067c0" alt="다운로드" align="top"></a>
  <a href="https://github.com/geniuskey/dashwall/releases"><img src="https://img.shields.io/github/downloads/geniuskey/dashwall/total?style=for-the-badge" alt="다운로드 수" align="top"></a>
</p>

소개 페이지: https://pages.euiyun.com/dashwall/

URL 을 지정하면 그 웹페이지(사내 대시보드 등)를 Windows 바탕화면 배경으로 띄워 두는 도구.

- **로그인 모드**: 일반 브라우저 창에서 SSO/OTP 등 로그인을 끝까지 진행
- **배경화면 모드**: 바탕화면 아이콘 뒤에 페이지를 표시. 클릭·키보드 입력은 받지 않음 (클릭은 평소처럼 바탕화면으로 감)

## 다운로드

**[⬇ DashWall.exe 최신 버전 받기](https://github.com/geniuskey/dashwall/releases/latest/download/DashWall.exe)** (Windows 10/11 x64, 관리자 권한 필요 없음)

이전 버전과 변경 내역은 [Releases](https://github.com/geniuskey/dashwall/releases) 에 있다. 한 번 실행하면 이후 새 버전은 [자동 업데이트](#자동-업데이트)된다.

## 사용법

1. 받은 `DashWall.exe` 를 실행 → 스스로 [설치](#설치와-제거)되고, 처음에는 [샘플 대시보드](https://pages.euiyun.com/dashwall/sample/)를 배경화면에 띄운 채로 설정 창이 뜸 → 기본 URL 을 내 대시보드 주소로 바꿔 저장하면 바로 배경화면에 표시
2. 사내 SSO(Windows 계정으로 자동 로그인)가 되는 사이트는 따로 로그인할 필요가 없다.
   로그인이 필요하면 트레이 알림("대시보드 로그인이 필요합니다")이 뜨고, 알림을 클릭하면 로그인 창이 열린다.
   로그인 후 **완료 — 배경화면에 적용**을 누른다. 대시보드 페이지까지 들어간 상태라면 창을 그냥 닫아도(X) 똑같이 적용된다.
3. 이후에는 트레이 아이콘으로 조작. 아이콘에 마우스를 올리면 지금 상태(표시 중 / 로그인 필요 / 연결 안 됨과 그 이유 / 일시 정지)가 보인다.
   - 더블클릭 / `설정...`: 설정 창
   - `배경화면 조작 모드`, `새로고침`, `일시 정지`, `로그인 창 열기`, `업데이트 확인`, `로그 폴더 열기`, `종료`
   - 종료한 뒤에는 시작 메뉴의 DashWall 로 다시 켠다. 이미 실행 중일 때 다시 실행하면 설정 창이 뜬다.

### 설치와 제거

설치 프로그램은 따로 없다. 받은 `DashWall.exe` 를 어디서 실행하든(다운로드 폴더 등) 현재 사용자용으로 스스로 설치한다. 관리자 권한은 필요 없다.

- `%LOCALAPPDATA%\Programs\DashWall\DashWall.exe` 로 복사하고 그것을 실행한다. 받은 파일은 지워도 된다.
- 시작 메뉴에 DashWall 바로가기를, `설정 > 앱 > 설치된 앱`(프로그램 추가/제거)에 DashWall 항목을 만든다.
- 처음 설치할 때는 Windows 시작 시 자동 실행을 켠다 (설정에서 끌 수 있음).
- 이미 설치돼 있으면 받은 exe 로 바꾼다. 설치된 쪽이 더 새 버전이면 그대로 두고 그것을 실행한다.
- 예전처럼 다른 폴더에 두고 쓰던 경우에도 다음 실행(업데이트 후 다시 시작 포함) 때 같은 방식으로 옮겨 가고, 자동 실행도 새 위치로 바뀐다.

제거는 `설치된 앱`의 DashWall → `제거`(또는 `DashWall.exe --uninstall`). 실행 중인 DashWall 을 끝내고 바탕화면을 원래대로 돌린 뒤, 자동 실행·바로가기·설치 폴더와 설정·로그인 정보(`%LOCALAPPDATA%\DashWall`)를 모두 지운다.

### 여러 모니터

설정 창의 `모니터별 설정`에서 모니터마다 표시 여부와 URL 을 정한다. URL 을 비우면 기본 URL 을 쓴다. 위쪽 배치도는 Windows 디스플레이 설정처럼 모니터의 상대 위치와 해상도·배율을 보여 주고, 배경화면이 떠 있는 모니터에는 지금 화면을 미리보기로 보여 준다(저장 전에 바꾼 URL 은 저장해야 반영). 모니터를 클릭하면 표시 여부가 바뀐다.
모니터마다 사이트가 다르면 로그인 창 툴바의 `대시보드 선택…` 목록에서 사이트를 골라 각각 로그인한다.
모니터는 Windows 디스플레이 이름(`\\.\DISPLAY1` 등)으로 구분한다. 그래픽 드라이버를 다시 설치하는 등으로 이름이 바뀌면 다시 설정해야 할 수 있다.

### 조작 모드 (Ctrl+Alt+D)

평소 배경화면은 클릭을 받지 않는다. 필터를 바꾸거나 스크롤하고 싶으면 `Ctrl+Alt+D`(또는 트레이 메뉴 `배경화면 조작 모드`)를 누른다.
마우스가 있는 모니터의 대시보드가 맨 앞으로 와서 클릭·스크롤·키보드 입력을 받는다. 같은 페이지이므로 조작한 상태가 배경화면에도 그대로 남는다.
주기 새로고침·트레이 `새로고침`·절전 복귀 때는 지금 페이지를 그대로 다시 읽으므로, 주소(경로·쿼리)에 담기는 필터나 이동한 페이지는 새로고침 뒤에도 유지된다. 연결이 끊겼다 돌아와도, 모니터 구성이 바뀌거나 탐색기·일시 정지로 배경화면을 다시 만들어도 마지막으로 보던 주소로 돌아간다. 로그인 페이지에 있을 때만 설정한 URL 로 돌아간다. 처음 페이지로 되돌리려면 설정 창에서 저장한다.
조작 모드에서 링크를 눌러 다른 사이트로 옮기면 그 사이트를 대시보드로 보고 거기서 새로고침한다. 세션이 만료돼 SSO 로그인 페이지로 넘어간 것(리다이렉트, 페이지 스크립트의 이동)은 옮긴 것으로 보지 않는다.

다시 배경화면으로 돌아가는 경우:
- `Esc` 또는 `Ctrl+Alt+D` 를 한 번 더
- 다른 창을 클릭
- 입력 없이 일정 시간(기본 60초, 설정에서 변경)

세션이 만료돼 SSO 페이지로 넘어가면 트레이 알림이 뜨고, 알림을 클릭하면 로그인 창이 열린다.

### 갱신 시각

배경화면 오른쪽 아래(작업 표시줄 위)에 마지막으로 페이지를 불러온 시각이 작게 보인다 (`오후 2:30 갱신`). 설정의 `갱신 시각 표시`로 끌 수 있고, 새로고침 주기가 0 이면 보이지 않는다.

### 페이지를 열지 못할 때

배경화면에 브라우저 오류 화면("이 페이지에 연결할 수 없음")을 띄우지 않는다.

- 새로고침 전에 서버에 닿는지 먼저 확인한다. 네트워크·VPN 이 끊겨 닿지 않으면 새로고침하지 않고 지금 화면을 그대로 둔다.
- 그래도 열지 못하면(부팅 직후 VPN 이 붙기 전, 서버 오류 등) 마지막으로 정상이던 화면을 캡처해 둔 것으로 대신 보여 준다. 다시 시작한 뒤에도 보여 줄 수 있도록 캡처는 `%LOCALAPPDATA%\DashWall\offline` 에 남긴다 (모니터마다 하나, 10분에 한 번까지). 캡처가 없으면 `대시보드에 연결하는 중…` 을 띄운다.
- 어느 쪽이든 오른쪽 아래에 빨간 표시로 `오후 2:30 이후 갱신 안 됨 — 주소를 찾을 수 없음` 처럼 언제 화면인지와 이유를 보여 준다 (갱신 시각 표시를 꺼도 보인다).

서버에 닿지 않는 동안은 30초마다 확인하다가 닿으면 바로 다시 불러온다. 서버에는 닿는데 페이지를 열지 못하면(HTTP 503, 인증서 오류 등) 30초부터 두 배씩 최대 5분 간격으로 다시 열어 본다.
3분 넘게 계속 실패하면 이유와 함께 트레이 알림을 한 번 띄운다 (30분에 한 번까지). 부팅 직후 VPN 이 붙기 전처럼 잠깐 실패하는 것은 알리지 않는다.

### 가려져 있을 때 멈추기

그 모니터를 통째로 덮는 창(최대화·전체 화면)이 있어 배경화면이 보이지 않거나 (앞에 있는 창이 아니어도), 화면이 잠기거나 디스플레이가 꺼지면 대시보드를 멈춰 CPU·GPU·배터리를 아낀다.
페이지 상태는 그대로 남아 있어 다시 보이면 바로 이어지고, 멈춘 사이에 새로고침 주기가 지났으면 그때 한 번 새로고침한다.
절전에서 깨어나면 10초 뒤 한 번 새로고침한다. 설정의 `가려져 있을 때 멈추기`로 끌 수 있다.

### 자동 업데이트

시작 1분 뒤와 그 뒤 6시간마다 GitHub 의 최신 Release 를 확인한다. 새 버전이 있으면 `DashWall.exe` 를 받아 실행 파일을 바꿔 두고 트레이 알림을 띄운다.
알림을 클릭하면(또는 트레이 메뉴 `다시 시작하여 vX 적용`) 바로 다시 시작하고, 그냥 두면 다음 실행 때(재부팅 등) 새 버전이 뜬다.
트레이 메뉴 `업데이트 확인`으로 직접 확인할 수 있고, 설정의 `새 버전 자동 업데이트`로 끌 수 있다.

- 네트워크는 WinINet 을 써서 Windows 프록시 설정(PAC, 사내 프록시 인증 포함)을 따른다.
- 설치 폴더(`%LOCALAPPDATA%\Programs\DashWall`)의 실행 파일을 바꾼다. 업데이트 뒤에도 `설치된 앱`의 버전이 맞게 고쳐진다.
- 받은 exe 는 같은 Release 의 `DashWall.exe.sha256` 과 비교해 다르면 설치하지 않는다.
- 교체 전 실행 파일은 `DashWall.exe.old-…` 로 남겨 둔다. 새 버전이 2분 동안 문제없이 돌면 지운다.
- 그 2분 안에 새 버전이 오류로 멈추거나, 2분을 못 넘기고 세 번 넘게 다시 시작되면 이전 버전으로 되돌려 실행하고, 그 버전은 다시 받지 않는다 (`DashWall.exe.skip`). 더 새 버전이 나오면 다시 업데이트한다.

## 설정 (`%LOCALAPPDATA%\DashWall\settings.json`)

| 항목 | 기본값 | 설명 |
|---|---|---|
| Url | | 기본 URL (모니터별 URL 이 없으면 이 주소) |
| ReloadMinutes | 30 | 이 주기마다 새로고침 (0 = 안 함). 대시보드에 있으면 지금 페이지를, 로그인·오류 페이지에 있으면 Url 을 다시 연다 |
| ZoomPercent | 100 | 대시보드를 화면에 맞추기 위한 확대 비율 |
| Monitors | | 모니터별 설정: `Id`(`\\.\DISPLAY1` 등), `Enabled`, `Url`(비우면 기본 URL) |
| AllMonitors | false | 설정에 없는 (새로 연결된) 모니터에도 기본 URL 표시. 꺼져 있으면 주 모니터만 |
| HideScrollbars | true | 스크롤바 숨김 |
| PersistSessionCookies | true | 대시보드 사이트(설정한 URL 들과 조작 모드에서 옮긴 사이트)에 보내지는 세션 쿠키에 만료일(PersistDays)을 붙여 재부팅 후에도 로그인 유지. 로그인 완료 때, 대시보드를 불러올 때(10분에 한 번까지), 1시간마다 — SSO 가 나중에 갱신한 세션 쿠키도 남도록. SSO(IdP) 등 다른 사이트의 세션 쿠키는 바꾸지 않는다 |
| AutoUpdate | true | 새 버전 자동 업데이트 |
| ShowUpdatedTime | true | 오른쪽 아래에 마지막으로 불러온 시각 표시. 페이지를 열지 못하고 있을 때의 표시는 끌 수 없다 |
| PauseWhenHidden | true | 배경화면이 가려져 있으면(전체 화면·최대화 창, 화면 잠금, 디스플레이 꺼짐) 대시보드를 멈춤 |
| InteractiveTimeoutSeconds | 60 | 조작 모드에서 입력이 없으면 배경화면으로 돌아가는 시간(초) |
| Language | | 화면 언어 (`en`, `ko`). 비우면 Windows 표시 언어를 따르고, 지원하지 않는 언어면 영어 |
| BrowserArguments | | WebView2 추가 인자. 사내 Windows 통합 인증(NTLM/Kerberos)이 자동으로 안 되면 `--auth-server-allowlist=*.corp.example.com` |

브라우저 프로필(쿠키 등)은 `%LOCALAPPDATA%\DashWall\WebView2` 에 저장된다.

## 문제 해결

동작 기록은 `%LOCALAPPDATA%\DashWall\dashwall.log` 에 남는다 (1MB 를 넘으면 `dashwall.log.1` 로 돌림). 트레이 메뉴 `로그 폴더 열기`로 바로 열 수 있다.
시작·종료, 모니터 구성과 모니터별 URL, 페이지를 열지 못한 경우, WebView2 비정상 종료와 복구, 화면 잠금·절전, 업데이트 결과가 기록된다.

설정 파일이 손상돼 읽지 못하면 기본값으로 시작하고 원래 파일은 `settings.json.bak` 으로 남긴다.

## 빌드

Rust (stable, MSVC 툴체인) 가 설치된 Windows 에서:

```
cargo build --release
```

결과물은 `target/release/DashWall.exe` 하나다. WebView2 로더와 C 런타임을 정적 링크하므로 다른 DLL 이 필요 없다.

GitHub 에 push 하면 `.github/workflows/build.yml` 이 `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test` 를 거쳐 exe 를 빌드해 Artifact 로 올리고, `v*` 태그를 push 하면 GitHub Release 를 **프리릴리스로** 만든다.
자동 업데이트는 `releases/latest`(프리릴리스 제외)만 보므로 프리릴리스는 사용자에게 가지 않는다. Release 페이지에서 exe 를 직접 받아 확인한 뒤 내보낸다.

```
git tag -a v0.0.3 -m "..." && git push origin v0.0.3
# 프리릴리스 exe 를 받아 확인한 뒤
gh release edit v0.0.3 --prerelease=false --latest
```

업데이트 후 되돌리기(위의 자동 업데이트)는 시작하자마자 죽는 경우만 잡는다. 동작 문제는 내보내기 전에 확인해야 한다.

태그는 `Cargo.toml` 의 `version` 과 같아야 한다 (다르면 CI 가 실패한다). 자동 업데이트가 이 둘을 비교하기 때문이다.
자동 업데이트는 인증 없이 Release 를 받으므로 저장소가 public 이어야 한다.

실행에는 WebView2 런타임이 필요하다 (Windows 10 최신 업데이트 / Windows 11 에는 기본 포함).

## 번역

화면 문구는 `src/locales/<언어 코드>.json` 에 키별로 있다 (`{이름}` 은 실행 중에 값으로 바뀌는 자리). Rust 코드는 `t!("키")`·`t!("키", 이름 = 값)`, 설정 창·로그인 툴바 HTML 은 `data-t="키"` 로 쓴다.

언어를 더하려면 `en.json` 을 복사해 번역하고 `src/i18n.rs` 의 `LOCALES` 에 한 줄 넣는다. 빠진 키는 영어로 보이고, `cargo test` 가 키 이름과 자리 표시자가 영어와 맞는지 확인한다. 확인용으로 환경 변수 `DASHWALL_LANG=en` 처럼 언어를 강제할 수 있다 (설정의 Language 가 비어 있을 때).

## 아이콘

`assets/dashwall.ico` 는 `python3 assets/make_icon.py` 로 만든다 (표준 라이브러리만 사용). `resources.rc` 를 통해 exe 에 들어간다.

## 동작 원리

- `Progman` 에 `0x052C` 메시지를 보내면 Explorer 가 아이콘 레이어(`SHELLDLL_DefView`)와 배경 이미지 사이에 `WorkerW` 창을 만든다. 배경화면 창을 이 `WorkerW` 의 자식으로 붙인다.
  - Windows 11 24H2 부터는 `WorkerW` 가 `Progman` 의 자식이라 그쪽을 먼저 찾는다.
- 입력 차단: 배경화면 창을 `WS_DISABLED` 로 만들어(자식인 WebView2 도 함께 비활성) 입력을 받지 않고, `WS_EX_TRANSPARENT | WS_EX_NOACTIVATE` 도 지정. 위에 아이콘 레이어가 있어서 클릭은 바탕화면이 받는다.
- 로그인 창과 배경화면은 하나의 WebView2 환경(같은 프로필)을 공유하므로 로그인 상태가 그대로 넘어간다.
- 설정 창과 로그인 창의 툴바는 HTML 로 만들어 WebView2 로 띄운다 (UI 프레임워크 없이 Win32 + WebView2 만 사용).
- Explorer 재시작(`TaskbarCreated`)이나 모니터 구성 변경 시 배경화면 창을 다시 만든다. 종료할 때는 원래 배경을 다시 그리게 한다.
