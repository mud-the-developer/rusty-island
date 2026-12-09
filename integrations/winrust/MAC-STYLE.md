# WinRust Mac style (patch)

[Lemxy/WinRust](https://github.com/Lemxy/WinRust) v0.8.0에 macOS 느낌의 **Mac** 스타일을 더하는 패치입니다(`mac-style.patch`).
예전에는 별도 포크 저장소였고, 지금은 rusty-island 안에서 관리합니다. rusty-island의 노치는 이 메뉴바 가운데에 맞춰져 있습니다.
모든 코드는 새로 작성했고, RAM을 적게 쓰는 것을 목표로 했습니다(topbar 약 11 MB).

*A patch for WinRust v0.8.0 that adds a macOS-like "Mac" style: a frosted top menu bar and an apps-only dock with
magnification, labels and a launch bounce. Written from scratch, kept light on memory.*

## 무엇이 바뀌었나

- **Mac 스타일** (`common/src/style.rs`): 팔레트, SF Pro / Segoe UI Variable 글꼴, DWM 아크릴 유리 효과.
  이 스타일은 항상 화면 아래쪽에 독을 둡니다.
- **상단 메뉴바** (`plugins/topbar/src/mb.rs`): 화면 맨 위의 얇은 유리 막대입니다.
  - 왼쪽: 스타일 메뉴(톱니바퀴), 지금 앞에 있는 앱 이름
  - 오른쪽: 트레이 아이콘, 입력 언어, 와이파이·볼륨·배터리, 한 줄 시계
  - 기존 바의 그리기·클릭 코드를 그대로 재사용해서, 메뉴바를 위한 별도 구현이 없습니다.
  - 팝업(달력, 빠른 설정, 트레이)은 메뉴바 바로 아래에 열립니다.
- **앱 전용 독** (`plugins/topbar/src/main.rs`):
  - 런처, 고정 앱, 실행 중인 앱, 구분선, 휴지통(rust-explorer의 휴지통 창을 엽니다)만 둡니다.
  - 독은 모서리가 둥근 사각형입니다. DWM 유리는 창 영역(region)을 무시하기 때문에, DWM의 둥근 모서리 기능으로 잘라 냅니다.
- **독 효과** (`plugins/topbar/src/dockfx.rs`):
  - 마우스를 올린 아이콘이 커지고, 양옆 아이콘은 살짝만 커집니다. 커지는 중심은 마우스를 미끄러지듯 따라갑니다.
  - 아이콘 위에 앱 이름 라벨이 뜹니다.
  - 고정 앱을 실행하면 창이 뜰 때까지 아이콘이 독 위로 튀어 오릅니다.
  - 아이콘은 크게 불러온 뒤 GDI+ bicubic으로 부드럽게 축소해서 그립니다.
  - 애니메이션 프레임은 `DwmFlush`로 화면 갱신에 맞춥니다(75 Hz → 75 fps).
- **작업 영역**: 최대화한 창은 메뉴바와 독 사이 공간만 씁니다.
  rust-explorer 바탕화면도 같은 영역을 따릅니다(`plugins/rust-explorer/src/main.rs`).

## 설치

1. 원본 WinRust를 설치합니다([원본 README](https://github.com/Lemxy/WinRust#readme) 참고).
2. 빌드 도구를 준비합니다: Rust (stable, MSVC), Visual Studio 2022 Build Tools와 Windows 11 SDK, git.
3. 원본을 받아 패치를 적용하고, 패치한 플러그인을 빌드해 설치합니다. 설치할 때 UAC 창이 뜹니다.

   ```powershell
   powershell -File integrations\winrust\install.ps1 -Dir C:\src\WinRust
   ```

   스크립트가 하는 일: `Lemxy/WinRust`를 패치 기준 커밋(`6522451`)으로 받고, `mac-style.patch`를 적용하고,
   `cargo build --release` 후 `scripts\update-plugin.ps1`로 topbar와 rust-explorer를 설치합니다.
   이미 받은 폴더면 패치가 들어가 있는지만 확인합니다.

   **버전 고정**: WinRust는 v0.8.0(`6522451`)에 고정됩니다. 원본 WinRust는 SYSTEM 예약 작업 `WinRust-update`로
   새 릴리스를 매일 받아 오는데, 그러면 패치한 topbar와 rust-explorer가 원본으로 바뀝니다. 그래서 패치한 런처는 이 작업을
   만들지 않고(남아 있으면 지웁니다) `autoupdate`도 아무것도 하지 않습니다. 원본 설치 프로그램이 남긴 작업은 `install.ps1`이
   마지막에 지웁니다(UAC). 새 버전으로 올리려면 패치를 새 기준 커밋에 맞춰 다시 만든 뒤 `$base`를 바꿉니다.

4. 바의 톱니바퀴를 누르고 **Theme → Mac**을 고릅니다.
5. 큰 화면에서 바와 독이 작아 보이면 톱니바퀴 → **Size → Scale**에서 110~150 %를 고릅니다. rusty-island의 노치도 같은 값(`%ProgramData%\WinRust\ui-scale.txt`)을 따라 커집니다.

## 라이선스

원본과 같이 MIT 또는 Apache-2.0입니다(원본 저장소의 LICENSE-MIT, LICENSE-APACHE).
원본 저작권은 Lemxy에게 있고, 패치에 들어 있는 원본 코드의 문맥 줄도 같은 라이선스를 따릅니다.
