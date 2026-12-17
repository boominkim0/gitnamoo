# AGENTS.md — AI 코딩 도구용 작업 안내

Claude Code·Codex·Gemini CLI·Cursor 같은 AI 도구가 이 저장소에서 작업할 때 먼저 읽는 파일입니다. 사람에게도 같은 내용이 쓸모 있습니다. `CLAUDE.md`와 `GEMINI.md`는 이 파일을 가리키기만 합니다.

## 한 줄 요약
gitnamoo는 Rust + gpui 0.3으로 만든 한국어 Git 클라이언트입니다(macOS·Windows). 읽기는 gitoxide(`gix`), 쓰기는 시스템 `git` 명령으로 합니다.

## 명령
```sh
cargo test --workspace                 # 반드시 통과해야 함(CI와 같음)
cargo clippy --workspace --all-targets # 새 경고를 만들지 말 것
cargo run --release -p gitnamoo-app -- /path/to/repo
scripts/bundle-macos.sh                # target/release/gitnamoo.app
```
- 여러 worktree에서 같은 `CARGO_TARGET_DIR`을 함께 쓰면 `gitnamoo-core` 산출물이 서로 덮어써져 "could not find `x` in `gitnamoo_core`" 같은 엉뚱한 오류가 납니다. 그때는 `touch crates/gitnamoo-core/src/lib.rs` 후 다시 빌드합니다.
- 앱을 띄워 확인할 때 사용자의 설정을 건드리지 않으려면 `HOME`을 임시 폴더로 바꿔 실행합니다(설정 위치는 `crates/gitnamoo-app/src/dirs.rs`).

## 구조
`crates/gitnamoo-core` — 화면이 없는 로직. 테스트는 여기에 둡니다.
| 파일 | 하는 일 |
|---|---|
| `cli.rs` | git 명령 실행 공통부(`git()`, `run()`)와 기본 쓰기 작업 |
| `repo.rs`, `graph.rs` | gix로 커밋·참조 읽기, 그래프 줄 배치 |
| `guide.rs` | git 오류 → 한국어 안내와 해결 버튼(`Fix`) |
| `stage_parts.rs`, `conflict.rs` | 변경 구간·줄 단위 준비, amend, 충돌 해결 |
| `remote.rs`, `progress.rs`, `askpass.rs` | 원격 고르기, 진행률·취소가 있는 네트워크 작업, 로그인 입력창 |
| `worktree.rs`, `watch.rs`, `scan.rs` | worktree 목록, 바깥 변화 감지, 저장소 찾기 |
| `history.rs`, `undo.rs`, `rebase_plan.rs` | 커밋 검색·파일 이력·blame·태그·서명·서브모듈, 실행 취소·reflog, 커밋 정리(rebase -i) 계획 |

`crates/gitnamoo-app` — gpui 화면.
| 파일 | 하는 일 |
|---|---|
| `main.rs` | 시작점, 키 바인딩, 메뉴, `--askpass` 모드 분기 |
| `workspace.rs` | 창 전체: 탭 막대, 설정 창, 도움말·튜토리얼 겹침 |
| `view.rs` | 저장소 탭 본체: 도구 막대, 사이드바, 커밋 목록, 정보 칸. 크므로 새 기능은 아래처럼 자식 모듈로 |
| `remote_view.rs`, `agents_view.rs` | `view.rs`의 자식 모듈(`#[path]`)로 `RepoView`를 확장 |
| `history_*.rs` | `view.rs`의 자식 모듈: 커밋 검색(`history_search`), 파일 이력·blame·작업 기록 창(`history_panels`), 실행 취소 알림·태그·서명·서브모듈(`history_extras`), 커밋 정리(`history_rebase`) |
| `changes.rs` + `changes_*.rs` | 작업사항 화면과 그 자식 모듈(줄 준비, amend, 충돌) |
| `code_view.rs` | 코드 보기(변경·비교·수정 전·후) |
| `file_tools.rs`, `commit_tab.rs` | 파일 이력·줄마다 작성자(코드 탭·작업사항·코드 탭 공용), 커밋 하나를 여는 탭 |
| `changes_tools.rs` | `changes.rs`의 자식 모듈: 작업사항 diff 머리줄(보기 선택·파일 이력·줄마다 작성자·새 탭) |
| `picker.rs` + `bulk_register.rs` | 새 탭 화면, 저장소 일괄 등록 |
| `help_content.rs`, `help_view.rs`, `tour_*.rs` | 설명서 데이터·창, 첫 실행 튜토리얼 |
| `recent.rs`, `dirs.rs` | 설정·세션 저장(`layout.txt` 키=값) |
| `theme.rs`, `icons.rs`, `input.rs` | 색, 아이콘, 한글 IME 입력칸 |

## 규칙
- **새 기능은 새 파일에.** `view.rs`·`changes.rs`·`workspace.rs`에는 연결하는 몇 줄만 넣고, 본문은 `#[path]` 자식 모듈이나 새 모듈에 둡니다. 여러 사람(과 AI)이 동시에 고쳐도 충돌이 적습니다.
- **git 쓰기는 core에서.** 새 git 작업은 core에 함수로 만들고 임시 저장소 통합 테스트(`crates/gitnamoo-core/tests/*.rs` 방식)를 붙입니다. 화면에서는 `cx.background_executor().spawn`으로 부릅니다.
- **오래 걸리는 네트워크 작업**은 `progress.rs`를 거쳐 진행률·취소·무응답 멈춤을 지원합니다.
- **문구**: 버튼은 "~하기" 또는 명사형, 안내는 합니다체. Git 용어는 README 표의 우리말(준비·올리기·받기·최신화·임시저장…)을 씁니다. 이모지는 쓰지 않습니다.
- **설명서**: 사용자가 보는 기능을 더하거나 바꾸면 `help_content.rs` 항목도 고칩니다. 단축키 표는 키 바인딩에서 자동으로 만들어집니다.
- **설정 저장**은 `recent::save_layout`(키=값)을 씁니다. 새 설정 파일을 만들지 않습니다.
- **외부 요청**: gravatar·GitHub 업데이트 확인은 모두 끌 수 있어야 합니다. 새 네트워크 요청을 더하면 설정에 끄는 스위치를 둡니다.
- 커밋 메시지는 영어 한 줄 요약 + 필요하면 본문.

## 확인 순서
1. `cargo test --workspace`
2. `cargo clippy --workspace --all-targets`에서 새 경고 없음
3. 화면을 바꿨다면 임시 `HOME`으로 앱을 띄워 직접 눌러 보고 스크린샷으로 확인
