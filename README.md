<p align="center">
  <img src="crates/gitnamoo-app/assets/appicon/logo.png" width="96" alt="gitnamoo 로고">
</p>

<h1 align="center">gitnamoo</h1>

<p align="center">
  <b>한국어로 쓰는 가볍고 빠른 Git 클라이언트</b><br>
  macOS · Windows
</p>

<p align="center">
  <a href="https://github.com/boominkim0/gitnamoo/releases/latest/download/gitnamoo-macos.dmg"><b>macOS용 내려받기</b></a>
  &nbsp;·&nbsp;
  <a href="https://github.com/boominkim0/gitnamoo/releases/latest/download/gitnamoo-windows-x64.zip"><b>Windows용 내려받기</b></a>
  &nbsp;·&nbsp;
  <a href="https://github.com/boominkim0/gitnamoo/releases">모든 버전</a>
</p>

![커밋 그래프 화면](docs/screenshots/commits.png)

## 왜 gitnamoo인가요?

- **처음부터 한국어로 만든 Git 클라이언트예요.** 번역 티가 나는 메뉴 대신 "준비", "받기", "올리기", "임시저장"처럼 하는 일이 바로 보이는 말을 씁니다. 오류가 나면 Git 메시지를 그대로 던지지 않고, 무슨 일이 생겼고 어떻게 고치면 되는지 한국어로 알려 줍니다.
- **가볍고 빨라요.** Electron이 아닌 Rust와 GPU로 그리는 네이티브 앱입니다. 커밋 8만 7천 개짜리 저장소(git/git)를 1.5초 안에 열고, 메모리는 100MB 안쪽으로 씁니다.
- **한글 입력이 자연스러워요.** 커밋 메시지, 브랜치 이름, 검색칸 어디서든 한글 조합이 끊기지 않습니다.
- **나무처럼 읽히는 커밋 그래프.** 지금 브랜치는 먹색 줄기로, 다른 가지는 차분한 숲 색으로 그려서 어디서 갈라지고 어디로 합쳐졌는지 한눈에 보입니다.
- **필요한 것만, 손 닿는 곳에.** 작업사항·커밋·코드 보기·터미널을 탭 하나에 담았습니다. 저장소마다 탭을 열어 오갈 수 있어요.
- **라이트·다크 테마.** 시스템 설정을 따라가거나 직접 고를 수 있습니다.
- **줄 단위 준비와 충돌 해결.** 바뀐 구간이나 줄만 골라 준비하고, 충돌은 작업사항 화면에서 구간마다 남길 쪽을 눌러 해결합니다.
- **기록을 찾고 되돌리기 쉬워요.** ⌘F로 커밋을 찾고, 파일이 어떻게 바뀌어 왔는지와 줄마다 누가 고쳤는지 볼 수 있어요. 커밋·리셋·병합 뒤에는 "실행 취소"가 잠깐 나오고, 작업 기록(reflog)에서 예전 시점으로 돌아갈 수도 있어요.
- **AI 에이전트와 함께 쓰기 좋아요.** 터미널의 에이전트가 만든 커밋·브랜치를 저절로 반영하고, 워크트리(worktree)를 탭으로 열고, `claude/`·`feat/` 브랜치를 폴더로 묶어 보여 줍니다.
- **설명서와 튜토리얼이 들어 있어요.** 처음 열면 화면을 짚어 가며 안내하고, ⌘/ 또는 F1로 언제든 한국어 설명서를 찾아볼 수 있습니다.

## 화면 둘러보기

### 커밋 그래프
브랜치와 병합이 나무 모양으로 그려집니다. 커밋을 고르면 아래에 정보와 바뀐 파일, 코드가 나옵니다. 브랜치를 클릭하면 그 커밋으로 이동하고, 더블클릭하면 체크아웃합니다. (맨 위 화면)

### 작업사항 — 준비하고 커밋하기
커밋 목록 맨 위의 작업사항 줄을 누르면 아래에 열립니다. 바뀐 파일을 "준비 안 됨"과 "준비됨"으로 나눠 보여 줍니다. 파일이나 폴더 단위로 준비하고, 오른쪽에서 바뀐 줄을 확인한 뒤 바로 커밋하세요.

![작업사항](docs/screenshots/changes.png)

### 작업사항 — 줄 단위 준비, 충돌 해결
바뀐 구간 머리줄의 "구간 준비"나 줄 왼쪽 칸을 눌러 일부만 준비할 수 있어요. 충돌이 나면 맨 위에 "충돌 N개" 띠가 나오고, 파일이나 구간마다 남길 쪽을 고른 뒤 "계속하기"를 누르면 됩니다.

### 커밋 검색과 기록 살펴보기
⌘F로 메시지·작성자·해시나 `path:파일경로`로 커밋을 찾습니다. 코드 보기 위쪽의 "파일 이력"과 "줄마다 작성자"(작업사항에서도), 터미널 옆 "작업 기록" 아이콘으로 무엇이 언제 바뀌었는지 따라갈 수 있어요. 커밋을 오른쪽 클릭하면 태그 만들기와 커밋 정리(rebase -i)도 있습니다.

### AI 에이전트와 함께 쓰기
Claude Code나 Codex가 터미널에서 커밋하고 브랜치를 만들어도 몇 초 안에 화면에 반영됩니다(설정의 "자동 새로고침"). 다른 워크트리는 사이드바에서 눌러 새 탭으로 열고, 브랜치가 많으면 이름 앞부분으로 묶인 폴더와 사이드바 맨 위의 검색 아이콘으로 찾습니다.

### 코드 보기
커밋에서 바뀐 파일을 변경·비교(양옆)·수정 전·수정 후·현재 파일로 볼 수 있습니다. 코드는 마우스로 골라 복사할 수 있고, 새 탭에서 크게 열 수도 있어요.

![코드 보기](docs/screenshots/code.png)

### 다크 테마
![다크 테마](docs/screenshots/dark.png)

### 새 탭과 설정
새 탭에서는 최근 저장소와 작업 폴더의 저장소를 찾아 바로 엽니다. "저장소 등록…"을 누르면 작업 폴더 아래 저장소를 한꺼번에 찾아 등록하거나 "저장소 폴더 선택…"으로 직접 골라 등록하고, 여러 개를 골라 탭으로 열 수 있어요. 오른쪽 위 톱니 버튼에서 테마, 새 버전 알림을 고르고 버전을 확인할 수 있습니다.

### 설명서와 튜토리얼
처음 저장소를 열면 화면의 각 부분을 차례로 비추며 설명하는 튜토리얼이 나옵니다. 설정의 도움말(또는 ⌘/ · F1)에서 설명서를 검색하고, 튜토리얼을 다시 볼 수 있어요.

<p>
  <img src="docs/screenshots/new-tab.png" width="49%" alt="새 탭">
  <img src="docs/screenshots/settings.png" width="49%" alt="설정">
</p>

## Git 용어와 gitnamoo의 말

Git 명령을 몰라도 쓸 수 있도록, 화면에는 하는 일을 그대로 나타내는 우리말을 씁니다. 메뉴에는 익숙한 영어 이름을 괄호로 함께 적어 두었습니다.

| Git | gitnamoo | 하는 일 |
|---|---|---|
| stage / unstage | **준비** / 취소 | 다음 커밋에 넣을 변경을 고릅니다 |
| staged / unstaged | **준비됨** / 준비 안 됨 | |
| commit | **커밋** | 준비된 변경을 기록합니다 |
| fetch | **최신화** | 원격 저장소의 새 소식을 가져옵니다(내 파일은 그대로) |
| pull | **받기** | 원격의 새 커밋을 받아 내 브랜치에 합칩니다 |
| push | **올리기** | 내 커밋을 원격 저장소에 올립니다 |
| stash | **임시저장** | 하던 작업을 잠시 치워 둡니다 |
| stash apply / pop / drop | 적용 / **꺼내기** / 삭제 | 임시저장한 작업을 되살리거나 지웁니다 |
| checkout / switch | **체크아웃** | 다른 브랜치나 커밋으로 옮겨 갑니다 |
| merge | **병합** | 다른 브랜치를 지금 브랜치에 합칩니다 |
| rebase | **리베이스** | 내 커밋을 다른 브랜치 위로 옮겨 다시 씁니다 |
| cherry-pick | **체리픽** | 다른 곳의 커밋 하나를 지금 브랜치로 가져옵니다 |
| revert | **되돌리기** | 커밋을 취소하는 새 커밋을 만듭니다 |
| reset | **리셋** | 브랜치를 다른 커밋으로 옮깁니다(변경 유지 / 모두 버림) |
| working tree changes | **작업사항** | 아직 커밋하지 않은 변경 |
| hunk | **변경 구간** | 파일에서 바뀐 줄이 모인 한 부분 |
| worktree | **워크트리** | 같은 저장소의 다른 브랜치를 따로 꺼내 둔 폴더 |
| remote | **원격** | GitHub 등 다른 곳에 있는 저장소 |

## 설치

컴퓨터에 [Git](https://git-scm.com/downloads)이 설치되어 있어야 합니다. 인증(로그인)과 설정은 평소 쓰는 Git 설정을 그대로 씁니다.

### macOS (Apple Silicon · Intel, macOS 11 이상)

1. [**gitnamoo-macos.dmg**](https://github.com/boominkim0/gitnamoo/releases/latest/download/gitnamoo-macos.dmg)를 내려받아 엽니다.
2. `gitnamoo`를 `Applications` 폴더로 끌어 놓습니다.
3. 처음 열 때 "확인되지 않은 개발자" 경고가 나오면 Finder에서 앱을 **오른쪽 클릭 → 열기**를 누르세요. 그래도 열리지 않으면 터미널에서 한 번만 실행합니다.

   ```sh
   xattr -dr com.apple.quarantine /Applications/gitnamoo.app
   ```

> 아직 Apple 공증을 받지 않은 앱이라 처음 한 번은 위 단계가 필요합니다.

### Windows (10 · 11, 64비트)

1. [**gitnamoo-windows-x64.zip**](https://github.com/boominkim0/gitnamoo/releases/latest/download/gitnamoo-windows-x64.zip)을 내려받아 원하는 폴더에 풉니다.
2. `gitnamoo.exe`를 실행합니다.
3. "Windows의 PC 보호" 창이 나오면 **추가 정보 → 실행**을 누르세요.

### 업데이트

앱의 설정(톱니 버튼, macOS ⌘, · Windows Ctrl+,)에서 지금 버전을 확인하고 **GitHub에서 새 버전 받기**를 누르세요. 새로 받은 앱으로 바꿔 넣으면 됩니다. 설정과 최근 저장소 목록은 그대로 남습니다.

## 단축키

macOS는 ⌘, Windows는 Ctrl을 씁니다.

| 동작 | macOS | Windows |
|---|---|---|
| 작업사항 열기 | ⌘⇧C | Ctrl+Shift+C |
| 1~8번째 탭 / 마지막 탭 | ⌘1~⌘8 / ⌘9 | Ctrl+1~8 / Ctrl+9 |
| 커밋 (메시지 칸에서) | ↩ | Enter |
| 새 탭 / 탭 닫기 | ⌘T / ⌘W | Ctrl+T / Ctrl+W |
| 다음·이전 탭 | ⌃Tab · ⌘⇧] / ⌘⇧[ | Ctrl+Tab / Ctrl+Shift+Tab |
| 폴더 열기 | ⌘O | Ctrl+O |
| 새로고침 | ⌘R | Ctrl+R |
| 최신화 / 받기 / 올리기 / 임시저장 | ⌘⇧F / ⌘⇧L / ⌘⇧P / ⌘⇧S | Ctrl+Shift+F / L / P / S |
| 터미널 열기·닫기 | ⌘J | Ctrl+J |
| 커밋 검색 / 검색·이력 창 닫기 | ⌘F / Esc | Ctrl+F / Esc |
| 설정 | ⌘, | Ctrl+, |
| 도움말(설명서) | ⌘/ · F1 | Ctrl+/ · F1 |
| 커밋 이동 | ↑ ↓ | ↑ ↓ |

## 개발

[Rust](https://rustup.rs)(stable)가 필요합니다.

```sh
cargo run --release -p gitnamoo-app -- /path/to/repo   # 인자를 생략하면 지난번에 열어 둔 탭을 복원
cargo test --workspace
```

### 앱으로 묶기

```sh
scripts/bundle-macos.sh               # target/release/gitnamoo.app (앱 아이콘 포함, ad-hoc 서명)
scripts/bundle-macos.sh --universal   # Apple Silicon + Intel 을 한 앱에 (배포용)
scripts/bundle-macos.sh --install     # /Applications 에도 복사
cargo build --release -p gitnamoo-app # Windows 에서는 target\release\gitnamoo.exe (아이콘 포함)
```

앱 아이콘 원본은 `crates/gitnamoo-app/assets/appicon/`에 있습니다. `icon.svg`는 512px 이상, `icon-small.svg`는 256px 이하, `logo.svg`는 앱 화면 안의 로고에 씁니다. SVG를 고쳤다면 `scripts/make-icns.sh`(macOS)와 `scripts/make-ico.sh`(Windows)로 아이콘 파일을 다시 만드세요(`brew install librsvg` 필요).

### 자동 빌드와 배포

`main` 브랜치에 올리면 GitHub Actions(`.github/workflows/release.yml`)가 다음을 합니다.

1. macOS에서 테스트를 돌리고 Apple Silicon + Intel 앱을 만들어 `gitnamoo-macos.dmg`, `gitnamoo-macos.zip`으로 묶습니다.
2. Windows에서 `gitnamoo.exe`를 만들어 `gitnamoo-windows-x64.zip`으로 묶습니다.
3. `Cargo.toml`의 버전으로 GitHub Releases에 `v<버전>` 릴리스를 만들고 파일을 올립니다. 위의 내려받기 링크는 항상 가장 최근 릴리스를 가리킵니다.

새 버전을 내려면 `Cargo.toml`의 `[workspace.package] version`을 올려서 `main`에 올리세요. 버전을 그대로 두고 올리면 같은 버전의 릴리스를 최신 커밋으로 다시 만듭니다.

### 구조

- `crates/gitnamoo-core`: 화면이 없는 Git 계층. 읽기는 gitoxide, 쓰기는 시스템 `git`을 호출합니다(hook, 인증, 설정 호환). 테스트는 여기에 둡니다.
- `crates/gitnamoo-app`: gpui로 그리는 화면.

파일마다 하는 일과 작업 규칙은 [AGENTS.md](AGENTS.md)에 정리해 두었습니다.

### 측정 (git/git, 커밋 86,678개, macOS)

- 히스토리 로딩: 약 1.5초
- 앱 메모리(physical footprint): 약 96MB
- 보이는 행 그래프 재계산: 60행에 약 23µs

벤치마크: `cargo run --release -p gitnamoo-core --example load -- <repo>`

## 라이선스

이 프로젝트는 [MIT License](./LICENSE)로 배포합니다. Copyright (c) 2026 Boomin Kim (boominkim0) and gitnamoo contributors.

- 전문: [LICENSE](./LICENSE)
- `crates/gitnamoo-app/src/input.rs`는 Zed Industries의 gpui 예제(`examples/input.rs`, Apache-2.0)를 바탕으로 수정한 파일입니다.
