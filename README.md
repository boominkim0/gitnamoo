# gitnamoo

메모리를 적게 쓰는 macOS용 네이티브 Git 클라이언트 (Rust + gpui). Fork의 화면 구성을 참고했습니다.

## 실행

```sh
cargo run --release -p gitnamoo-app -- /path/to/repo   # 인자를 생략하면 지난번에 열어둔 탭을 복원
```

## 맥 앱 빌드

```sh
scripts/bundle-macos.sh            # target/release/gitnamoo.app (앱 아이콘 포함, ad-hoc 서명)
scripts/bundle-macos.sh --install  # 위와 같고 /Applications 에도 복사
```

앱 아이콘 원본은 `crates/gitnamoo-app/assets/appicon/`에 있습니다. `icon.svg`는 512px 이상, `icon-small.svg`는 256px 이하에 씁니다. SVG를 고쳤다면 `scripts/make-icns.sh`로 `AppIcon.icns`를 다시 만드세요(`brew install librsvg` 필요).

## 구조

- `crates/gitnamoo-core`: Git 계층
  - `repo.rs`: gitoxide로 ref 목록과 커밋 히스토리를 읽습니다(`--all --date-order`). 커밋 텍스트는 화면에 보이는 행만 읽고 LRU 캐시에 둡니다.
  - `graph.rs`: 레인 레이아웃. 512행마다 체크포인트만 저장하고, 보이는 행은 그때그때 다시 계산합니다.
  - `cli.rs`: diff, 브랜치 전환, fetch/pull/push는 시스템 `git`을 호출합니다(hook, 인증, 설정 호환).
- `crates/gitnamoo-app`: gpui UI
  - `workspace.rs`: 타이틀바 자리의 탭 바. 탭 하나가 저장소 하나를 담당합니다.
  - `picker.rs`: 새 탭 화면(최근 저장소, `~/workspace`·`~/src`에서 찾은 저장소, 폴더 선택)
  - `view.rs`: 저장소 화면(툴바 / 사이드바 / 커밋 그래프 / 상세 정보·diff / stash 상세)
  - `changes.rs`: 작업사항 화면(준비 안 됨·준비됨 목록, 작업 폴더 diff, 커밋)
  - `input.rs`: 한글 입력기를 지원하는 한 줄 입력(gpui 예제 기반, Apache-2.0)
  - `recent.rs`: 최근 저장소와 열린 탭 목록을 `~/Library/Application Support/gitnamoo/`에 저장

## 단축키

⌘1 작업사항 · ⌘2 커밋들 · ⌘↩ 커밋 · ⌘T 새 탭 · ⌘W 탭 닫기 · ⌃Tab / ⌘⇧] 다음 탭 · ⌘O 폴더 열기 · ⌘R 새로고침 · ↑↓ 커밋 이동 · ⌘⇧F Fetch · ⌘⇧L Pull · ⌘⇧P Push
사이드바의 브랜치를 클릭하면 해당 커밋으로 이동하고, 더블클릭하면 체크아웃합니다.

## 측정 (git/git, 커밋 86,678개)

- 히스토리 로딩: 약 1.5초
- 앱 메모리(physical footprint): 약 96MB
- 보이는 행 그래프 재계산: 60행에 약 23µs

벤치마크: `cargo run --release -p gitnamoo-core --example load -- <repo>`
