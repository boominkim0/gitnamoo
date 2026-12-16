//! The manual's content: sections, entries, the shortcut list and the glossary.
//!
//! Everything here is plain data so a new feature only needs a new `Entry`.
//! Entries for features that are still being built carry `available: false`
//! and stay hidden (TOC, search, tour) until someone flips the flag.

use gitnamoo_core::guide::{self, Guide};

/// A place in the app a help entry or tour step can take the user to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    /// 작업사항 (needs an open repository tab).
    Changes,
    /// 커밋들 (needs an open repository tab).
    Commits,
    /// The built-in terminal (needs an open repository tab).
    Terminal,
    Settings,
    NewTab,
    /// Start the first-run tour again.
    Tour,
}

impl Screen {
    /// Whether the screen lives inside a repository tab.
    pub fn needs_repo(self) -> bool {
        matches!(self, Screen::Changes | Screen::Commits | Screen::Terminal)
    }

    /// Label of the "이 화면 열기" button.
    pub fn button_label(self) -> &'static str {
        match self {
            Screen::Changes => "작업사항 열기",
            Screen::Commits => "커밋들 열기",
            Screen::Terminal => "터미널 열기",
            Screen::Settings => "설정 열기",
            Screen::NewTab => "새 탭 열기",
            Screen::Tour => "튜토리얼 다시 보기",
        }
    }
}

/// Text the entry body gets from somewhere else, so it never drifts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extra {
    None,
    /// The Git term table from README.md.
    Glossary,
    /// The shortcut table, read from the registered key bindings.
    Shortcuts,
    /// The explanation `guide::explain(op, log)` gives for this git output.
    Guide { op: &'static str, log: &'static str },
}

#[derive(Clone, Copy, Debug)]
pub struct Section {
    pub id: &'static str,
    pub title: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub id: &'static str,
    /// `Section::id` this entry is listed under.
    pub section: &'static str,
    pub title: &'static str,
    /// Short paragraphs.
    pub paras: &'static [&'static str],
    /// Numbered steps (may be empty).
    pub steps: &'static [&'static str],
    /// Action names (`namespace::Action`) whose key bindings are shown.
    pub shortcuts: &'static [&'static str],
    /// The "이 화면 열기" target, if there is one.
    pub screen: Option<Screen>,
    pub extra: Extra,
    /// `false` hides the entry until the feature ships.
    pub available: bool,
}

const fn entry(id: &'static str, section: &'static str, title: &'static str) -> Entry {
    Entry { id, section, title, paras: &[], steps: &[], shortcuts: &[], screen: None, extra: Extra::None, available: true }
}

pub const SECTIONS: &[Section] = &[
    Section { id: "start", title: "처음 시작하기" },
    Section { id: "tour", title: "화면 둘러보기" },
    Section { id: "commit", title: "준비와 커밋" },
    Section { id: "sync", title: "받기와 올리기" },
    Section { id: "branch", title: "브랜치와 병합" },
    Section { id: "conflict", title: "충돌이 났을 때" },
    Section { id: "stash", title: "임시저장" },
    Section { id: "undo", title: "되돌리기·리셋" },
    Section { id: "history", title: "기록 살펴보기" },
    Section { id: "ai", title: "AI 도우미" },
    Section { id: "repos", title: "저장소 관리" },
    Section { id: "keys", title: "단축키" },
    Section { id: "glossary", title: "Git 용어 사전" },
    Section { id: "trouble", title: "문제 해결" },
];

pub const ENTRIES: &[Entry] = &[
    // ------------------------------------------------------------ 처음 시작하기
    Entry {
        paras: &[
            "gitnamoo는 Git 명령을 몰라도 쓸 수 있는 한국어 Git 클라이언트입니다. 저장소 하나가 탭 하나에 열립니다.",
            "컴퓨터에 Git이 설치되어 있어야 합니다. 로그인과 설정은 평소 쓰는 Git 설정을 그대로 씁니다.",
        ],
        steps: &[
            "새 탭에서 최근 저장소나 작업 폴더의 저장소를 고릅니다.",
            "목록에 없으면 \"다른 폴더 열기…\"로 저장소 폴더를 직접 고릅니다.",
            "저장소가 열리면 왼쪽 사이드바에서 작업사항과 커밋들을 오가며 작업합니다.",
        ],
        shortcuts: &["gitnamoo::NewTab", "gitnamoo::OpenRepo"],
        screen: Some(Screen::NewTab),
        ..entry("open-repo", "start", "저장소 열기")
    },
    Entry {
        paras: &[
            "처음 저장소를 열면 화면의 각 부분을 차례로 비추며 설명하는 튜토리얼이 나옵니다.",
            "언제든 설정이나 이 도움말에서 다시 볼 수 있습니다. 튜토리얼 중에는 ←/→로 이동하고 Esc로 건너뜁니다.",
        ],
        screen: Some(Screen::Tour),
        ..entry("tour-again", "start", "튜토리얼 다시 보기")
    },
    Entry {
        paras: &["저장소마다 탭을 열어 오갈 수 있습니다. 탭을 끌어 순서를 바꿀 수 있고, 다음에 앱을 열면 열어 둔 탭이 그대로 돌아옵니다."],
        shortcuts: &["gitnamoo::NewTab", "gitnamoo::CloseTab", "gitnamoo::NextTab", "gitnamoo::PrevTab"],
        ..entry("tabs", "start", "탭 쓰기")
    },
    Entry {
        paras: &[
            "오른쪽 위 톱니 버튼에서 테마(시스템·라이트·다크), AI 도구, 작성자 사진, 자동 새로고침을 고르고 지금 버전을 확인합니다.",
            "\"새 버전 알림\"을 켜 두면 하루에 한 번 GitHub에서 최신 버전을 확인합니다. 새 버전이 있으면 톱니 버튼에 점이 찍히고, 설정에 \"새 버전 … 받기\" 버튼이 나옵니다.",
            "새 버전은 설정의 \"GitHub에서 새 버전 받기\"로도 받습니다. 받은 앱으로 바꿔 넣어도 설정과 최근 저장소 목록은 그대로 남습니다.",
            "작성자 사진(gravatar.com)과 새 버전 알림, AI 도구는 모두 끌 수 있습니다. 끄면 그 곳에 아무 요청도 보내지 않습니다.",
        ],
        shortcuts: &["gitnamoo::OpenSettings"],
        screen: Some(Screen::Settings),
        ..entry("settings", "start", "설정과 업데이트")
    },
    // ----------------------------------------------------------- 화면 둘러보기
    Entry {
        paras: &[
            "저장소 화면 맨 위에는 지금 브랜치 이름과 도구 막대가 있습니다.",
            "최신화는 원격의 새 소식만 가져오고 내 파일은 건드리지 않습니다. 받기는 원격 커밋을 내 브랜치에 합치고, 올리기는 내 커밋을 원격에 올립니다. 임시저장은 하던 작업을 잠시 치워 둡니다.",
            "받기·올리기 옆 숫자는 받을 커밋과 올릴 커밋의 개수입니다.",
        ],
        shortcuts: &["gitnamoo::Fetch", "gitnamoo::Pull", "gitnamoo::Push", "gitnamoo::Stash"],
        ..entry("toolbar", "tour", "도구 막대")
    },
    Entry {
        paras: &[
            "왼쪽 사이드바 맨 위의 작업사항은 아직 커밋하지 않은 변경을, 커밋들은 커밋 그래프를 보여 줍니다.",
            "그 아래에는 브랜치·원격 브랜치·원격 저장소·태그·임시저장 목록이 있습니다. 제목을 누르면 접고 펼 수 있고, 오른쪽 끝을 끌어 너비를 바꿀 수 있습니다.",
        ],
        shortcuts: &["gitnamoo::ShowChanges", "gitnamoo::ShowCommits", "gitnamoo::ToggleSidebar"],
        screen: Some(Screen::Commits),
        ..entry("sidebar", "tour", "사이드바")
    },
    Entry {
        paras: &[
            "브랜치와 병합이 나무 모양으로 그려집니다. 지금 브랜치는 먹색 줄기로, 다른 가지는 숲 색으로 보입니다.",
            "커밋을 누르면 아래 정보 칸에 메시지, 작성자, 바뀐 파일이 나옵니다. 코드 탭에서는 파일을 변경·양옆 비교·수정 전·수정 후·현재 파일로 볼 수 있습니다.",
            "⌘·Ctrl·⇧을 누른 채 여러 커밋을 고르면 한꺼번에 체리픽하거나 되돌릴 수 있습니다.",
        ],
        shortcuts: &["gitnamoo::SelectPrev", "gitnamoo::SelectNext", "gitnamoo::CopyText"],
        screen: Some(Screen::Commits),
        ..entry("graph", "tour", "커밋 그래프와 정보 칸")
    },
    Entry {
        paras: &[
            "저장소 폴더에서 열리는 터미널입니다. 앱에 없는 Git 명령도 여기서 바로 실행할 수 있습니다.",
            "터미널을 숨겨도 안에서 돌던 작업은 계속됩니다. 왼쪽 가장자리를 끌어 너비를 바꿉니다.",
        ],
        shortcuts: &["gitnamoo::ToggleTerminal"],
        screen: Some(Screen::Terminal),
        ..entry("terminal", "tour", "내장 터미널")
    },
    // ------------------------------------------------------------- 준비와 커밋
    Entry {
        paras: &[
            "작업사항 화면은 바뀐 파일을 \"준비 안 됨\"과 \"준비됨\"으로 나눠 보여 줍니다. 준비됨에 있는 파일만 다음 커밋에 들어갑니다.",
        ],
        steps: &[
            "사이드바에서 작업사항을 누릅니다.",
            "파일을 누르면 오른쪽에 바뀐 줄이 나옵니다. 내용을 확인합니다.",
            "커밋에 넣을 파일이나 폴더의 \"준비\"를 누릅니다. 전부 넣으려면 \"모두 준비\"를 누릅니다.",
            "아래 메시지 칸에 무엇을 바꿨는지 한 줄로 적고, 필요하면 설명 칸에 자세히 적습니다.",
            "\"커밋\" 버튼을 누릅니다.",
        ],
        shortcuts: &["gitnamoo::ShowChanges", "gitnamoo::SelectAllFiles"],
        screen: Some(Screen::Changes),
        ..entry("stage-commit", "commit", "준비하고 커밋하기")
    },
    Entry {
        paras: &["준비됨 목록에서 파일의 \"취소\"를 누르면 준비 안 됨으로 돌아갑니다. 파일 내용은 그대로 남습니다."],
        screen: Some(Screen::Changes),
        ..entry("unstage", "commit", "준비 취소하기")
    },
    Entry {
        paras: &[
            "파일 전체가 아니라 변경 구간(hunk)이나 줄만 골라 준비합니다. 한 파일에 섞인 서로 다른 작업을 나눠 커밋할 때 씁니다.",
            "준비 안 됨 쪽 구간의 \"구간 버리기\"는 그 부분의 변경을 파일에서 지웁니다. 되돌릴 수 없으므로 한 번 더 묻습니다.",
        ],
        steps: &[
            "작업사항에서 파일을 눌러 오른쪽에 바뀐 줄을 엽니다.",
            "구간 머리줄 오른쪽의 \"구간 준비\"를 누르면 그 구간만 준비됩니다. 준비됨 쪽 파일에서는 \"구간 취소\"로 준비를 취소합니다.",
            "줄 단위로 고르려면 바뀐 줄의 왼쪽 끝 칸을 누릅니다. ⇧(Shift)을 누른 채 누르면 그 사이의 바뀐 줄을 한꺼번에 고릅니다.",
            "위쪽의 \"선택한 줄 준비 (n)\"을 누릅니다. 준비됨 쪽 파일에서는 \"선택한 줄 취소\"가 나옵니다.",
        ],
        screen: Some(Screen::Changes),
        ..entry("partial-stage", "commit", "일부 줄만 준비하기")
    },
    Entry {
        paras: &[
            "방금 한 커밋의 메시지를 고치거나 빠뜨린 파일을 더합니다.",
            "이미 올린 커밋을 고치면 원격과 기록이 달라지므로 강제로 올리기(안전)가 필요합니다. 이때는 체크 칸 아래에 경고가 나옵니다.",
        ],
        steps: &[
            "작업사항의 메시지 칸 아래 \"마지막 커밋 고치기 (amend)\"를 켭니다. 마지막 커밋의 메시지가 칸에 채워집니다.",
            "메시지를 고치고, 더할 파일이 있으면 준비합니다.",
            "\"커밋 고치기\" 버튼을 누릅니다. 다시 끄면 적던 메시지가 돌아옵니다.",
        ],
        screen: Some(Screen::Changes),
        ..entry("amend", "commit", "마지막 커밋 고치기 (amend)")
    },
    // ------------------------------------------------------------ 받기와 올리기
    Entry {
        paras: &[
            "최신화는 원격 저장소의 새 커밋과 브랜치 정보만 가져옵니다. 내 파일과 브랜치는 바뀌지 않으므로 언제 눌러도 안전합니다.",
            "최신화한 뒤 받기 옆 숫자를 보면 받을 커밋이 몇 개인지 알 수 있습니다.",
        ],
        shortcuts: &["gitnamoo::Fetch"],
        ..entry("fetch", "sync", "최신화")
    },
    Entry {
        paras: &["받기는 원격의 새 커밋을 가져와 지금 브랜치에 합칩니다."],
        steps: &[
            "커밋하지 않은 변경이 있으면 먼저 커밋하거나 임시저장합니다.",
            "도구 막대의 받기를 누릅니다.",
            "내 커밋과 원격 커밋이 갈라져 있으면 리베이스로 받을지 병합으로 받을지 고르는 안내가 나옵니다.",
        ],
        shortcuts: &["gitnamoo::Pull"],
        ..entry("pull", "sync", "받기")
    },
    Entry {
        paras: &["올리기는 내 커밋을 원격 저장소에 올립니다. 원격에 아직 없는 새 브랜치라면 안내 창에서 \"원격 브랜치 만들고 올리기\"를 누릅니다."],
        steps: &[
            "작업사항에서 커밋을 마칩니다.",
            "도구 막대의 올리기를 누릅니다.",
            "거절되면 안내 창에서 \"받은 뒤 다시 올리기\"처럼 알맞은 버튼을 고릅니다. 리베이스나 amend로 기록을 일부러 고친 경우에만 \"강제로 올리기(안전)\"를 씁니다.",
        ],
        shortcuts: &["gitnamoo::Push"],
        ..entry("push", "sync", "올리기")
    },
    Entry {
        paras: &[
            "리베이스나 amend로 기록을 고친 뒤 원격 브랜치의 기록을 내 기록으로 덮어씁니다.",
            "안전한 방식(--force-with-lease)을 씁니다. 마지막 최신화 뒤 다른 사람이 올린 커밋이 있으면 Git이 멈추므로 그 커밋은 지워지지 않습니다.",
        ],
        steps: &[
            "사이드바에서 브랜치를 오른쪽 클릭하고 \"강제로 올리기(안전)…\"를 고릅니다. 올리기가 거절된 안내 창의 \"강제로 올리기(안전)\" 버튼도 같습니다.",
            "확인 창에서 브랜치와 원격 이름을 확인하고 \"강제로 올리기\"를 누릅니다.",
        ],
        screen: Some(Screen::Commits),
        ..entry("force-push", "sync", "강제로 올리기")
    },
    Entry {
        paras: &[
            "원격이 여러 개이고 브랜치가 아직 원격 브랜치와 연결되지 않았으면, 올리기를 누를 때 \"어느 원격에 올릴까요?\" 창이 나옵니다.",
            "고른 원격에 같은 이름의 브랜치를 만들고 연결합니다. 다음부터는 묻지 않고 그 원격에 올립니다.",
        ],
        shortcuts: &["gitnamoo::Push"],
        ..entry("choose-remote", "sync", "원격 고르기")
    },
    Entry {
        paras: &[
            "사이드바의 원격 저장소 묶음에 원격마다 이름과 주소가 나옵니다.",
            "원격을 오른쪽 클릭하면 주소 복사, 주소 바꾸기, 이름 바꾸기, 원격 삭제를 할 수 있습니다. 묶음 맨 아래 \"원격 추가…\"로 새 원격을 더합니다.",
            "원격 삭제는 이 저장소의 연결만 지웁니다. 원격 서버의 저장소는 그대로 남습니다.",
        ],
        screen: Some(Screen::Commits),
        ..entry("remotes", "sync", "원격 저장소 관리")
    },
    Entry {
        paras: &[
            "원격 저장소가 사용자 이름, 비밀번호나 토큰, SSH 키 암호를 물으면 작은 입력 창이 뜹니다. 입력한 값은 Git에 바로 넘기고 앱에 저장하지 않습니다.",
            "GitHub는 비밀번호 대신 개인 액세스 토큰을 넣습니다. 처음 연결하는 SSH 서버라면 서버 지문을 확인하고 yes를 입력합니다.",
            "창에서 취소하면 작업이 멈추고, 로그인 실패 안내가 나옵니다.",
        ],
        ..entry("auth", "sync", "로그인 입력 창")
    },
    Entry {
        paras: &[
            "최신화·받기·올리기를 하는 동안 도구 막대에 \"올리기 45%\"처럼 진행률과 막대가 나옵니다. 옆의 \"취소\"를 누르면 작업을 멈춥니다.",
            "원격 저장소가 오랫동안 아무 응답이 없으면 작업을 스스로 멈추고 알려 줍니다.",
        ],
        shortcuts: &["gitnamoo::Fetch", "gitnamoo::Pull", "gitnamoo::Push"],
        ..entry("progress", "sync", "진행률 보기와 취소")
    },
    Entry {
        paras: &[
            "GitHub CLI(gh)가 설치되어 있고 원격이 GitHub이면 브랜치 메뉴에서 풀 리퀘스트를 다룰 수 있습니다.",
            "브랜치를 오른쪽 클릭해 \"PR 만들기\"나 \"PR #n 보기\"를 고르면 브라우저에서 GitHub 페이지가 열립니다. 열린 PR이 있는 브랜치 옆에는 \"PR #n\" 표시가 붙습니다.",
        ],
        screen: Some(Screen::Commits),
        ..entry("pull-request", "sync", "풀 리퀘스트(PR) 만들기와 보기")
    },
    // ------------------------------------------------------------ 브랜치와 병합
    Entry {
        paras: &[
            "사이드바의 브랜치를 한 번 누르면 그 브랜치의 커밋으로 이동하고, 두 번 누르면 그 브랜치로 체크아웃합니다.",
            "원격 브랜치를 체크아웃하면 같은 이름의 로컬 브랜치를 만들어 옮겨 갑니다.",
        ],
        screen: Some(Screen::Commits),
        ..entry("checkout", "branch", "브랜치 이동과 체크아웃")
    },
    Entry {
        paras: &["브랜치나 커밋을 오른쪽 클릭하고 \"새 브랜치…\"를 고릅니다. 이름을 적으면 그 지점에서 브랜치를 만들고 옮겨 갑니다."],
        steps: &[
            "사이드바의 브랜치나 그래프의 커밋을 오른쪽 클릭합니다.",
            "\"새 브랜치…\"를 고릅니다.",
            "브랜치 이름을 적고 Enter를 누릅니다.",
        ],
        screen: Some(Screen::Commits),
        ..entry("new-branch", "branch", "새 브랜치 만들기")
    },
    Entry {
        paras: &[
            "병합은 다른 브랜치를 지금 브랜치에 합칩니다. 리베이스는 내 커밋을 다른 브랜치 위로 옮겨 다시 쌓습니다.",
            "브랜치를 오른쪽 클릭하면 \"…에 병합\"과 \"…위로 리베이스\"가 나옵니다. 충돌이 나면 작업사항에서 해결합니다.",
        ],
        screen: Some(Screen::Commits),
        ..entry("merge-rebase", "branch", "병합과 리베이스")
    },
    Entry {
        paras: &["브랜치를 오른쪽 클릭해 이름을 바꾸거나 지웁니다. 아직 병합하지 않은 브랜치를 지우면 그 커밋을 잃을 수 있어 한 번 더 묻습니다."],
        ..entry("rename-delete", "branch", "브랜치 이름 바꾸기와 삭제")
    },
    Entry {
        paras: &[
            "워크트리(worktree)는 같은 저장소의 다른 브랜치를 다른 폴더에 따로 꺼내 둔 것입니다. 하던 작업을 치우지 않고 다른 브랜치를 보거나, AI 에이전트가 따로 일하게 할 때 씁니다.",
            "워크트리가 둘 이상이면 사이드바에 워크트리 묶음이 나옵니다. 항목을 누르면 그 폴더가 새 탭으로 열리고, 탭 제목에 어느 워크트리인지 함께 나옵니다.",
            "항목을 오른쪽 클릭하면 Finder(탐색기)에서 보기, 경로 복사, 워크트리 삭제, 정리(worktree prune) 메뉴가 나옵니다. 삭제해도 브랜치와 커밋은 남습니다.",
            "다른 워크트리에 체크아웃된 브랜치는 여기서 체크아웃할 수 없습니다. 브랜치 목록에서는 \"워크트리\" 표시가 붙습니다.",
        ],
        screen: Some(Screen::Commits),
        ..entry("worktree", "branch", "워크트리 (worktree)")
    },
    Entry {
        paras: &[
            "claude/…, feat/…처럼 / 가 들어간 브랜치는 이름 앞부분으로 묶인 폴더에 접혀 있습니다. 폴더를 누르면 펼쳐집니다. 지금 브랜치가 든 폴더는 표시가 붙습니다.",
            "사이드바 위쪽 \"브랜치 검색\" 칸에 글자를 적으면 그 글자가 든 브랜치·원격 브랜치·태그만 남습니다. 검색하는 동안에는 폴더가 모두 펼쳐집니다.",
        ],
        screen: Some(Screen::Commits),
        ..entry("branch-folders", "branch", "브랜치 폴더와 검색")
    },
    // ------------------------------------------------------------ 충돌이 났을 때
    Entry {
        paras: &[
            "같은 부분이 양쪽에서 바뀌면 Git이 자동으로 합치지 못하고 멈춥니다. 지금까지의 작업은 그대로 남아 있으니 작업사항 화면에서 차분히 정리하면 됩니다.",
            "충돌이 나면 작업사항 맨 위에 \"충돌 N개\" 띠가 나오고, 진행 중인 작업(병합 중, 리베이스 중 3/5 등)과 충돌한 파일 목록이 보입니다.",
        ],
        steps: &[
            "작업사항을 엽니다. 띠 아래에 충돌한 파일이 나옵니다.",
            "파일 하나를 통째로 한쪽으로 정하려면 \"내 것 남기기\"나 \"상대 것 남기기\"를 누릅니다. 리베이스 중에는 \"기준 브랜치 남기기\"와 \"내 커밋 남기기\"로 나옵니다.",
            "구간마다 고르려면 파일을 눌러 엽니다. 정리를 마치면 \"해결됨 표시\"를 누릅니다.",
            "충돌을 모두 해결하면 띠의 \"계속하기\"를 눌러 병합·리베이스를 이어 갑니다.",
            "처음 상태로 돌아가려면 \"그만두기\"를 누릅니다. 지금까지 해결한 내용은 사라집니다.",
        ],
        screen: Some(Screen::Changes),
        ..entry("conflict-basics", "conflict", "충돌 해결하기")
    },
    Entry {
        paras: &[
            "충돌한 파일을 열면 충돌 구간마다 양쪽 내용이 색으로 나뉘어 보입니다. 위쪽 표시가 어느 색이 어느 쪽인지 알려 줍니다.",
            "구간 오른쪽의 \"내 것\", \"상대 것\", \"둘 다\" 버튼으로 그 구간에 남길 내용을 고릅니다. 모든 구간을 고르면 \"해결됨 표시\"를 누릅니다.",
            "한쪽에서 지운 파일이나 텍스트가 아닌 파일은 구간으로 나눌 수 없습니다. 그때는 위 띠에서 남길 쪽을 고릅니다.",
        ],
        screen: Some(Screen::Changes),
        ..entry("conflict-resolve", "conflict", "충돌 구간마다 고르기")
    },
    // ------------------------------------------------------------------ 임시저장
    Entry {
        paras: &[
            "임시저장은 커밋하지 않은 변경을 잠시 치워 두고 작업 폴더를 깨끗하게 만듭니다. 다른 브랜치로 옮기거나 받기를 하기 전에 씁니다.",
        ],
        steps: &[
            "도구 막대의 임시저장을 누릅니다.",
            "사이드바 아래 임시저장 목록에서 항목을 눌러 내용을 확인합니다.",
            "\"적용\"은 변경을 되살리고 목록에 남겨 둡니다. \"꺼내기\"는 되살린 뒤 목록에서 지웁니다.",
        ],
        shortcuts: &["gitnamoo::Stash"],
        ..entry("stash-basics", "stash", "임시저장하고 되살리기")
    },
    // ------------------------------------------------------------ 되돌리기·리셋
    Entry {
        paras: &[
            "되돌리기(revert)는 커밋을 취소하는 새 커밋을 만듭니다. 기록을 지우지 않으므로 이미 올린 커밋에도 안전합니다.",
        ],
        steps: &["그래프에서 커밋을 오른쪽 클릭합니다.", "\"되돌리기 (revert)…\"를 고르고 확인합니다."],
        screen: Some(Screen::Commits),
        ..entry("revert", "undo", "커밋 되돌리기")
    },
    Entry {
        paras: &[
            "리셋은 지금 브랜치를 다른 커밋으로 옮깁니다. \"변경 유지\"는 그 뒤의 변경을 작업사항에 남기고, \"모두 버림\"은 변경까지 지웁니다.",
            "\"모두 버림\"은 되살리기 어렵습니다. 이미 올린 커밋을 리셋하면 다른 사람과 기록이 어긋나므로 되돌리기를 권합니다.",
        ],
        steps: &["그래프에서 돌아갈 커밋을 오른쪽 클릭합니다.", "\"여기로 리셋 (변경 유지)…\" 또는 \"(모두 버림)…\"을 고르고 확인합니다."],
        screen: Some(Screen::Commits),
        ..entry("reset", "undo", "리셋")
    },
    Entry {
        paras: &["다른 브랜치의 커밋을 지금 브랜치로 가져옵니다. 커밋을 오른쪽 클릭하고 \"체리픽\"을 고릅니다. 여러 커밋을 골라 한꺼번에 가져올 수도 있습니다."],
        screen: Some(Screen::Commits),
        ..entry("cherry-pick", "undo", "체리픽")
    },
    Entry {
        paras: &[
            "커밋, 되돌리기, 리셋, 병합, 리베이스, 브랜치 강제 삭제, 커밋 정리를 마치면 10초 동안 \"실행 취소\" 알림이 나옵니다. 누르면 그 작업 전 상태로 돌아갑니다.",
            "커밋을 실행 취소하면 커밋했던 변경은 준비됨으로 돌아갑니다. 작업 중인 변경이 있으면 한 번 더 묻고, 같은 파일이 겹치면 Git이 거부하니 먼저 임시저장합니다.",
        ],
        ..entry("undo-action", "undo", "방금 한 작업 실행 취소")
    },
    Entry {
        paras: &[
            "작업 기록(reflog)은 HEAD가 옮겨 다닌 최근 30개 기록입니다. 리셋이나 리베이스로 커밋을 잃은 것 같을 때 그 전 시점을 찾아 돌아갈 수 있습니다.",
        ],
        steps: &[
            "도구 막대의 \"작업 기록\"을 누르거나 저장소 메뉴의 \"작업 기록 (Reflog)\"을 고릅니다.",
            "돌아갈 시점의 \"이 시점으로\"를 누르고 확인합니다. 작업 중인 변경은 그대로 둡니다.",
            "닫으려면 Esc를 누릅니다.",
        ],
        screen: Some(Screen::Commits),
        ..entry("reflog", "undo", "작업 기록 (reflog)")
    },
    Entry {
        paras: &[
            "여러 커밋을 하나로 합치거나, 순서와 메시지를 고치거나, 커밋을 빼서 기록을 깔끔하게 정리합니다(interactive rebase). 편집기 창 없이 앱 안에서 끝납니다.",
            "기록이 새로 쓰이므로 이미 올린 브랜치라면 강제로 올리기(안전)가 필요할 수 있습니다. 마친 뒤 \"실행 취소\"를 누르면 정리하기 전으로 돌아갑니다.",
        ],
        steps: &[
            "커밋 그래프에서 정리를 시작할 지금 브랜치의 커밋을 오른쪽 클릭하고 \"여기부터 커밋 정리 (rebase -i)…\"를 고릅니다.",
            "커밋마다 그대로·합치기·메시지 없이 합치기·메시지 고치기·빼기 중 하나를 고릅니다. 합치기는 바로 아래(이전) 커밋에 합칩니다.",
            "줄 왼쪽의 위·아래 화살표로 순서를 바꿉니다. 위가 최신 커밋입니다.",
            "\"정리 시작\"을 누릅니다.",
        ],
        screen: Some(Screen::Commits),
        ..entry("commit-cleanup", "undo", "커밋 정리")
    },
    // ------------------------------------------------------------ 기록 살펴보기
    Entry {
        paras: &[
            "메시지, 작성자, 커밋 해시로 커밋을 찾습니다. path:파일경로 를 적으면 그 파일을 바꾼 커밋만 남습니다.",
            "결과를 누르면 그 커밋으로 이동합니다. 닫으려면 Esc나 \"닫기\"를 누릅니다.",
        ],
        steps: &[
            "⌘F(Windows는 Ctrl+F)를 누르거나 저장소 메뉴의 \"커밋 검색\"을 고릅니다. 작업사항에 있었다면 커밋들로 옮겨 갑니다.",
            "검색 칸에 찾을 말을 적습니다. 위에 맞는 커밋 개수가 나옵니다.",
        ],
        shortcuts: &["gitnamoo::FindCommits", "gitnamoo::CloseHistoryPanel"],
        screen: Some(Screen::Commits),
        ..entry("commit-search", "history", "커밋 검색")
    },
    Entry {
        paras: &[
            "파일 하나가 어떤 커밋들에서 어떻게 바뀌어 왔는지, 각 줄을 누가 마지막으로 바꿨는지 봅니다.",
        ],
        steps: &[
            "커밋을 고르고 아래 정보 칸의 코드 탭에서 파일을 고릅니다.",
            "\"파일 이력\"을 누르면 그 파일을 바꾼 커밋 목록이 나옵니다. 이름이 바뀐 경우도 따라갑니다. 항목을 누르면 그 커밋으로 이동합니다.",
            "\"줄마다 작성자\"를 누르면 줄마다 마지막으로 바꾼 커밋과 작성자가 나옵니다(blame). 왼쪽 칸을 누르면 그 커밋으로 이동합니다.",
        ],
        shortcuts: &["gitnamoo::CloseHistoryPanel"],
        screen: Some(Screen::Commits),
        ..entry("file-history", "history", "파일 이력과 줄마다 작성자")
    },
    Entry {
        paras: &[
            "릴리스 같은 중요한 커밋에 이름표(태그)를 붙이고 원격에 올립니다.",
            "설명을 적으면 설명이 담긴 태그(annotated)를, 비우면 이름만 있는 태그(lightweight)를 만듭니다.",
        ],
        steps: &[
            "커밋 그래프에서 커밋을 오른쪽 클릭하고 \"태그 만들기…\"를 고릅니다.",
            "태그 이름(예: v1.2.0)과, 필요하면 설명을 적고 \"만들기\"를 누릅니다.",
            "사이드바 태그 목록에서 태그를 오른쪽 클릭하고 \"태그 '…' 올리기 (push)\"를 고릅니다. 같은 메뉴에서 삭제하거나 그 태그로 체크아웃할 수 있습니다.",
        ],
        screen: Some(Screen::Commits),
        ..entry("tags", "history", "태그 만들기와 올리기")
    },
    Entry {
        paras: &[
            "서명한 커밋을 고르면 정보 탭에 서명 줄이 나옵니다. \"서명 확인됨\", \"서명 있음(확인 못 함)\", \"서명이 올바르지 않음\" 중 하나입니다.",
            "서브모듈이 있는 저장소는 사이드바에 서브모듈 묶음이 나옵니다. 받지 않음·커밋 다름·충돌 상태를 보여 주고, \"서브모듈 갱신\"으로 맞춥니다.",
            "Git LFS로 관리하는 파일은 코드 보기와 작업사항에서 \"LFS 파일\" 표시가 붙습니다. 실제 내용은 LFS 저장소에 있습니다.",
        ],
        screen: Some(Screen::Commits),
        ..entry("signatures-submodules", "history", "서명·서브모듈·LFS 표시")
    },
    // ------------------------------------------------------------------ AI 도우미
    Entry {
        paras: &[
            "컴퓨터에 설치된 AI 코딩 도구(Claude Code, Codex, Gemini CLI)나 직접 적은 명령을 불러 씁니다. API 키는 저장하지 않고, 각 도구에 로그인된 계정을 그대로 씁니다.",
            "처음 쓸 때는 변경 내용이 고른 AI 도구로 전송된다는 안내가 나오고, 동의해야 이어집니다.",
        ],
        steps: &[
            "설정(톱니 버튼)의 \"AI 도구\"에서 쓸 도구를 고릅니다. 설치된 도구를 찾아 자동으로 고르기도 합니다.",
            "필요하면 모델 이름을 적습니다. 비우면 도구의 기본 모델을 씁니다.",
            "\"끄기\"를 고르면 AI 버튼이 모두 숨겨지고 아무것도 보내지 않습니다.",
        ],
        shortcuts: &["gitnamoo::OpenSettings"],
        screen: Some(Screen::Settings),
        ..entry("ai-settings", "ai", "AI 도구 고르기")
    },
    Entry {
        paras: &[
            "준비된 변경을 읽고 커밋 메시지 초안을 만들어 메시지 칸에 채웁니다. 확인하고 고친 뒤 커밋합니다.",
        ],
        steps: &[
            "작업사항에서 커밋할 파일을 준비합니다.",
            "메시지 칸 아래 \"AI로 메시지 쓰기\"를 누릅니다. 쓰는 동안 다시 누르면 취소합니다.",
            "채워진 메시지를 확인하고 \"커밋\"을 누릅니다.",
        ],
        screen: Some(Screen::Changes),
        ..entry("ai-commit-message", "ai", "AI로 커밋 메시지 쓰기")
    },
    Entry {
        paras: &[
            "작업사항에서 \"지금 변경 요약\"을 누르면 아직 커밋하지 않은 변경(준비 안 됨 + 준비됨)을 AI가 짧게 정리합니다.",
            "커밋을 고르고 정보 탭의 \"AI 요약\"을 누르면 그 커밋의 변경을 3~6줄로 요약합니다.",
        ],
        screen: Some(Screen::Changes),
        ..entry("ai-summary", "ai", "변경 내용 요약")
    },
    Entry {
        paras: &[
            "안내가 준비되지 않은 낯선 Git 오류가 나면 오류 창에 \"AI에게 물어보기\"가 나옵니다. 누르면 오류와 저장소 상태를 AI가 읽고 원인과 해결 방법을 설명합니다.",
            "설명에 나온 명령은 자동으로 실행하지 않습니다. 내용을 확인하고 터미널에서 직접 실행합니다.",
        ],
        screen: Some(Screen::Terminal),
        ..entry("ai-explain", "ai", "AI로 오류 설명 듣기")
    },
    // ------------------------------------------------------------------ 저장소 관리
    Entry {
        paras: &[
            "작업 폴더 아래에 있는 Git 저장소를 모두 찾아 한 번에 등록합니다. 등록한 저장소는 새 탭 왼쪽 목록과 검색에 나옵니다.",
        ],
        steps: &[
            "새 탭에서 \"모든 저장소 등록…\"을 누릅니다.",
            "찾을 폴더를 확인합니다. \"폴더 추가…\"로 더하고, 찾을 깊이를 정합니다. 숨김 폴더와 node_modules·target 같은 폴더는 건너뜁니다.",
            "\"찾아서 모두 등록\"을 누릅니다. 찾는 동안 \"취소\"로 멈출 수 있습니다.",
            "등록한 저장소 목록에서 여러 개를 골라 \"탭으로 열기\"를 누르면 한꺼번에 탭으로 열립니다.",
        ],
        shortcuts: &["gitnamoo::NewTab"],
        screen: Some(Screen::NewTab),
        ..entry("bulk-add-repos", "repos", "모든 저장소 등록")
    },
    Entry {
        paras: &[
            "터미널이나 편집기, AI 에이전트(Claude Code, Codex 등)가 만든 커밋·브랜치·파일 변경을 몇 초 안에 화면에 반영합니다. 새로고침을 누르지 않아도 됩니다.",
            "설정의 \"자동 새로고침\"에서 켜고 끕니다. 꺼도 ⌘R(Windows는 Ctrl+R)로 직접 새로고침할 수 있습니다.",
        ],
        shortcuts: &["gitnamoo::Refresh", "gitnamoo::OpenSettings"],
        screen: Some(Screen::Settings),
        ..entry("auto-refresh", "repos", "자동 새로고침")
    },
    // ------------------------------------------------------------------ 단축키
    Entry {
        paras: &["macOS는 ⌘, Windows는 Ctrl을 씁니다. 아래 표는 지금 앱에 등록된 단축키에서 바로 만듭니다."],
        extra: Extra::Shortcuts,
        ..entry("shortcuts", "keys", "단축키 모음")
    },
    // ------------------------------------------------------------------ 용어 사전
    Entry {
        paras: &["Git 명령을 몰라도 쓸 수 있도록 화면에는 하는 일을 그대로 나타내는 우리말을 씁니다. 메뉴에는 익숙한 영어 이름을 괄호로 함께 적었습니다."],
        extra: Extra::Glossary,
        ..entry("glossary", "glossary", "Git 용어와 gitnamoo의 말")
    },
    // ------------------------------------------------------------------ 문제 해결
    Entry {
        extra: Extra::Guide { op: "받기", log: "fatal: Authentication failed for 'https://github.com/x/y.git'" },
        screen: Some(Screen::Terminal),
        ..entry("trouble-login", "trouble", "로그인에 실패할 때")
    },
    Entry {
        extra: Extra::Guide { op: "최신화", log: "fatal: unable to access: Could not resolve host: github.com" },
        ..entry("trouble-network", "trouble", "원격 저장소에 연결되지 않을 때")
    },
    Entry {
        extra: Extra::Guide { op: "받기", log: "fatal: Unable to create '/x/.git/index.lock': File exists." },
        ..entry("trouble-lock", "trouble", "잠금 파일(index.lock)이 남았을 때")
    },
    Entry {
        extra: Extra::Guide { op: "올리기", log: " ! [rejected]        main -> main (fetch first)\nerror: failed to push some refs" },
        ..entry("trouble-push-rejected", "trouble", "올리기가 거절될 때")
    },
    Entry {
        extra: Extra::Guide { op: "올리기", log: "fatal: The current branch feat has no upstream branch." },
        ..entry("trouble-upstream", "trouble", "원격에 브랜치가 없을 때")
    },
    Entry {
        extra: Extra::Guide { op: "받기", log: "fatal: Not possible to fast-forward, aborting." },
        ..entry("trouble-diverged", "trouble", "내 커밋과 원격 커밋이 갈라졌을 때")
    },
    Entry {
        extra: Extra::Guide {
            op: "받기",
            log: "error: Your local changes to the following files would be overwritten by merge:",
        },
        screen: Some(Screen::Changes),
        ..entry("trouble-overwrite", "trouble", "작업 중인 변경과 겹칠 때")
    },
    Entry {
        extra: Extra::Guide { op: "올리기", log: "fatal: You are not currently on a branch." },
        ..entry("trouble-detached", "trouble", "브랜치가 아닌 커밋에 있을 때")
    },
    Entry {
        extra: Extra::Guide { op: "커밋", log: "husky - pre-commit hook exited with code 1" },
        screen: Some(Screen::Terminal),
        ..entry("trouble-hook", "trouble", "훅(hook)이 작업을 막을 때")
    },
    Entry {
        extra: Extra::Guide { op: "작업", log: "something unexpected" },
        screen: Some(Screen::Terminal),
        ..entry("trouble-general", "trouble", "그 밖의 오류")
    },
];

/// Shortcut table rows: (what it does, action name). The keys come from the
/// registered bindings at run time, so this list never shows a wrong key.
pub const SHORTCUTS: &[(&str, &str)] = &[
    ("작업사항 보기", "gitnamoo::ShowChanges"),
    ("커밋들 보기", "gitnamoo::ShowCommits"),
    ("커밋 위·아래로 이동", "gitnamoo::SelectPrev"),
    ("", "gitnamoo::SelectNext"),
    ("새로고침", "gitnamoo::Refresh"),
    ("최신화", "gitnamoo::Fetch"),
    ("받기", "gitnamoo::Pull"),
    ("올리기", "gitnamoo::Push"),
    ("임시저장", "gitnamoo::Stash"),
    ("커밋 검색", "gitnamoo::FindCommits"),
    ("검색·이력 창 닫기", "gitnamoo::CloseHistoryPanel"),
    ("새 탭", "gitnamoo::NewTab"),
    ("탭 닫기", "gitnamoo::CloseTab"),
    ("다음 탭", "gitnamoo::NextTab"),
    ("이전 탭", "gitnamoo::PrevTab"),
    ("폴더 열기", "gitnamoo::OpenRepo"),
    ("사이드바 보기/숨기기", "gitnamoo::ToggleSidebar"),
    ("터미널 보기/숨기기", "gitnamoo::ToggleTerminal"),
    ("선택한 글 복사", "gitnamoo::CopyText"),
    ("파일 모두 고르기 (작업사항)", "gitnamoo::SelectAllFiles"),
    ("설정", "gitnamoo::OpenSettings"),
    ("도움말", "gitnamoo::ShowHelp"),
    ("종료", "gitnamoo::Quit"),
];

/// Group consecutive rows whose label is empty with the row before them
/// ("커밋 위·아래로 이동" → ↑ and ↓): (label, action names).
pub fn shortcut_rows() -> Vec<(&'static str, Vec<&'static str>)> {
    let mut rows: Vec<(&'static str, Vec<&'static str>)> = Vec::new();
    for &(label, action) in SHORTCUTS {
        match rows.last_mut() {
            Some(last) if label.is_empty() => last.1.push(action),
            _ => rows.push((label, vec![action])),
        }
    }
    rows
}

/// Display text for a keystroke: `⌘⇧F` on macOS, `Ctrl+Shift+F` elsewhere.
pub fn key_label(k: &gpui::Keystroke, mac: bool) -> String {
    let m = &k.modifiers;
    let key = match k.key.as_str() {
        "escape" => "Esc".to_string(),
        "enter" => if mac { "↩".into() } else { "Enter".into() },
        "up" => "↑".into(),
        "down" => "↓".into(),
        "left" => "←".into(),
        "right" => "→".into(),
        "tab" => "Tab".into(),
        "space" => "Space".into(),
        "backspace" => "Backspace".into(),
        "delete" => "Delete".into(),
        k if k.len() > 1 && k.starts_with('f') && k[1..].chars().all(|c| c.is_ascii_digit()) => k.to_uppercase(),
        k => k.to_uppercase(),
    };
    if mac {
        let mut s = String::new();
        if m.control {
            s.push('⌃');
        }
        if m.alt {
            s.push('⌥');
        }
        if m.shift {
            s.push('⇧');
        }
        if m.platform {
            s.push('⌘');
        }
        s + &key
    } else {
        let mut parts: Vec<&str> = Vec::new();
        if m.control {
            parts.push("Ctrl");
        }
        if m.alt {
            parts.push("Alt");
        }
        if m.shift {
            parts.push("Shift");
        }
        if m.platform {
            parts.push("Win");
        }
        parts.push(&key);
        parts.join("+")
    }
}

/// The Git term table in README.md: (Git, gitnamoo, 하는 일), `**` removed.
pub fn glossary() -> Vec<[String; 3]> {
    parse_glossary(include_str!("../../../README.md"))
}

fn parse_glossary(readme: &str) -> Vec<[String; 3]> {
    let mut lines = readme.lines().skip_while(|l| !l.starts_with("| Git | gitnamoo |")).skip(2);
    let mut out = Vec::new();
    for l in lines.by_ref() {
        let l = l.trim();
        if !l.starts_with('|') {
            break;
        }
        let cells: Vec<String> = l.trim_matches('|').split('|').map(|c| c.trim().replace("**", "")).collect();
        if let [a, b, c] = cells.as_slice() {
            out.push([a.clone(), b.clone(), c.clone()]);
        }
    }
    out
}

pub fn section(id: &str) -> Option<&'static Section> {
    SECTIONS.iter().find(|s| s.id == id)
}

/// An entry that is shown (available) by id.
pub fn find(id: &str) -> Option<&'static Entry> {
    ENTRIES.iter().find(|e| e.id == id && e.available)
}

/// The explanation a troubleshooting entry reuses from `guide.rs`.
pub fn entry_guide(e: &Entry) -> Option<Guide> {
    match e.extra {
        Extra::Guide { op, log } => Some(guide::explain(op, log)),
        _ => None,
    }
}

/// Paragraphs and steps as shown, including text taken from the guide.
pub fn body(e: &Entry) -> (Vec<String>, Vec<String>) {
    let mut paras: Vec<String> = e.paras.iter().map(|s| s.to_string()).collect();
    let mut steps: Vec<String> = e.steps.iter().map(|s| s.to_string()).collect();
    if let Some(g) = entry_guide(e) {
        paras.insert(0, format!("화면에 \"{}\" 안내가 나온 경우입니다.", g.title));
        paras.push(g.cause);
        steps.extend(g.steps);
        if !g.fixes.is_empty() {
            let labels: Vec<&str> = g.fixes.iter().map(|f| f.label()).collect();
            paras.push(format!("안내 창의 버튼({})으로 바로 해결할 수도 있습니다.", labels.join(", ")));
        }
    }
    (paras, steps)
}

/// Table of contents: sections in order with their shown entries.
/// Sections without a shown entry are left out.
pub fn toc() -> Vec<(&'static Section, Vec<&'static Entry>)> {
    SECTIONS
        .iter()
        .map(|s| (s, ENTRIES.iter().filter(|e| e.available && e.section == s.id).collect::<Vec<_>>()))
        .filter(|(_, v)| !v.is_empty())
        .collect()
}

/// The entry shown when the manual opens without a topic.
pub fn first() -> &'static Entry {
    toc()[0].1[0]
}

/// All searchable text of an entry, lowercased.
fn haystack(e: &Entry) -> String {
    let (paras, steps) = body(e);
    let mut s = format!("{}\n{}\n{}", e.title, paras.join("\n"), steps.join("\n"));
    if let Some(sec) = section(e.section) {
        s.push('\n');
        s.push_str(sec.title);
    }
    match e.extra {
        Extra::Glossary => {
            for row in glossary() {
                s.push('\n');
                s.push_str(&row.join(" "));
            }
        }
        Extra::Shortcuts => {
            for (label, _) in SHORTCUTS {
                s.push('\n');
                s.push_str(label);
            }
        }
        _ => {}
    }
    s.to_lowercase()
}

/// Shown entries matching every word of `query`; title matches first.
pub fn search(query: &str) -> Vec<&'static Entry> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(bool, usize, &'static Entry)> = ENTRIES
        .iter()
        .enumerate()
        .filter(|(_, e)| e.available)
        .filter_map(|(i, e)| {
            let hay = haystack(e);
            words.iter().all(|w| hay.contains(w.as_str())).then(|| {
                let title = e.title.to_lowercase();
                (!words.iter().all(|w| title.contains(w.as_str())), i, e)
            })
        })
        .collect();
    hits.sort_by_key(|(not_title, i, _)| (*not_title, *i));
    hits.into_iter().map(|(_, _, e)| e).collect()
}

/// The manual entry that explains an error panel's guide ("자세히 보기").
pub fn topic_for_guide(g: &Guide) -> &'static str {
    let t = g.title.as_str();
    let id = if t.contains("Git 작업이 끝나지") {
        "trouble-lock"
    } else if t.contains("로그인") {
        "trouble-login"
    } else if t.contains("연결하지 못했") {
        "trouble-network"
    } else if t.contains("변경 사항과 겹쳐") {
        "trouble-overwrite"
    } else if t.contains("갈라져") {
        "trouble-diverged"
    } else if t.contains("원격에 아직 이 브랜치가 없") || t.contains("연결된 원격 브랜치가 없") {
        "trouble-upstream"
    } else if t.contains("받지 않은 커밋") {
        "trouble-push-rejected"
    } else if t.contains("브랜치가 아닌 커밋") {
        "trouble-detached"
    } else if t.contains("충돌") {
        "conflict-basics"
    } else if t.contains("병합되지 않은 브랜치") {
        "rename-delete"
    } else if t.contains("훅") {
        "trouble-hook"
    } else if t.contains("임시저장할 내용") {
        "stash-basics"
    } else if t.contains("커밋할 내용") {
        "stage-commit"
    } else {
        "trouble-general"
    };
    if find(id).is_some() { id } else { "trouble-general" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_unique_and_sections_known() {
        let mut ids = HashSet::new();
        for e in ENTRIES {
            assert!(ids.insert(e.id), "duplicate id {}", e.id);
            assert!(section(e.section).is_some(), "unknown section {} in {}", e.section, e.id);
            assert!(!e.title.is_empty());
        }
        let mut secs = HashSet::new();
        for s in SECTIONS {
            assert!(secs.insert(s.id), "duplicate section {}", s.id);
        }
    }

    #[test]
    fn available_entries_have_body() {
        for e in ENTRIES.iter().filter(|e| e.available) {
            let (paras, steps) = body(e);
            assert!(!paras.is_empty() || !steps.is_empty() || e.extra != Extra::None, "{} is empty", e.id);
        }
        // Upcoming features still carry a name and a sentence for whoever enables them.
        for e in ENTRIES.iter().filter(|e| !e.available) {
            assert!(!e.paras.is_empty(), "{} needs a description", e.id);
        }
    }

    #[test]
    fn toc_hides_unavailable_and_empty_sections() {
        let toc = toc();
        let required = [
            "처음 시작하기",
            "화면 둘러보기",
            "준비와 커밋",
            "받기와 올리기",
            "브랜치와 병합",
            "충돌이 났을 때",
            "임시저장",
            "되돌리기·리셋",
            "기록 살펴보기",
            "AI 도우미",
            "저장소 관리",
            "단축키",
            "Git 용어 사전",
            "문제 해결",
        ];
        let titles: Vec<&str> = toc.iter().map(|(s, _)| s.title).collect();
        assert_eq!(titles, required);
        for (_, entries) in &toc {
            assert!(entries.iter().all(|e| e.available));
        }
        assert!(find("ai-commit-message").is_some());
        assert!(ENTRIES.iter().filter(|e| !e.available).all(|e| find(e.id).is_none()), "upcoming entries stay hidden");
        assert_eq!(first().id, "open-repo");
    }

    #[test]
    fn search_finds_title_body_and_extras() {
        // Title match first.
        assert_eq!(search("임시저장")[0].id, "stash-basics");
        // Body text.
        assert!(search("먹색 줄기").iter().any(|e| e.id == "graph"));
        // Several words must all match.
        assert!(search("리셋 모두 버림").iter().any(|e| e.id == "reset"));
        // Glossary rows from README.
        assert!(search("cherry-pick").iter().any(|e| e.id == "glossary"));
        // Text that comes from guide.rs.
        assert!(search("ssh -t").iter().any(|e| e.id == "trouble-login"));
        // Case-insensitive.
        assert!(search("INDEX.LOCK").iter().any(|e| e.id == "trouble-lock"));
        assert!(search("   ").is_empty());
        assert!(search("없는말쀍").is_empty());
        // Hidden entries are never found.
        assert!(search("커밋 메시지 초안").iter().all(|e| e.available));
    }

    #[test]
    fn glossary_comes_from_readme() {
        let g = glossary();
        assert!(g.len() >= 10);
        assert_eq!(g[0][0], "stage / unstage");
        assert_eq!(g[0][1], "준비 / 취소");
        assert!(g.iter().any(|r| r[0] == "push" && r[1] == "올리기"));
        assert!(parse_glossary("no table").is_empty());
    }

    #[test]
    fn guide_entries_reuse_guide_text() {
        let login = find("trouble-login").unwrap();
        let g = entry_guide(login).unwrap();
        let (paras, steps) = body(login);
        assert!(paras.contains(&g.cause));
        assert_eq!(steps, g.steps);
        // Every troubleshooting sample is recognised by guide.rs and maps back to its entry.
        for e in ENTRIES.iter().filter(|e| e.available) {
            if let Some(g) = entry_guide(e) {
                assert_eq!(topic_for_guide(&g), e.id, "{}: {}", e.id, g.title);
            }
        }
    }

    #[test]
    fn errors_map_to_a_shown_entry() {
        let samples = [
            ("받기", "error: could not apply 1a2b3c\nCONFLICT (content): Merge conflict in a.rs", "conflict-basics"),
            ("삭제", "error: The branch 'x' is not fully merged.", "rename-delete"),
            ("임시저장", "No local changes to save", "stash-basics"),
            ("커밋", "nothing to commit, working tree clean", "stage-commit"),
            ("받기", "There is no tracking information for the current branch.", "trouble-upstream"),
        ];
        for (op, log, id) in samples {
            assert_eq!(topic_for_guide(&guide::explain(op, log)), id, "{log}");
        }
        assert!(find(topic_for_guide(&guide::explain("x", "zzz"))).is_some());
    }

    #[test]
    fn shortcut_rows_group_and_name_actions() {
        let rows = shortcut_rows();
        let nav = rows.iter().find(|(l, _)| *l == "커밋 위·아래로 이동").unwrap();
        assert_eq!(nav.1, vec!["gitnamoo::SelectPrev", "gitnamoo::SelectNext"]);
        assert!(rows.iter().all(|(l, _)| !l.is_empty()));
    }

    /// Every action named in the manual exists, so its keys can be looked up.
    #[test]
    fn named_actions_are_registered() {
        let names: HashSet<&str> = gpui::generate_list_of_all_registered_actions().map(|a| a.name).collect();
        let used = SHORTCUTS.iter().map(|(_, a)| *a).chain(ENTRIES.iter().filter(|e| e.available).flat_map(|e| e.shortcuts.iter().copied()));
        for a in used {
            assert!(names.contains(a), "unknown action {a}");
        }
    }

    #[test]
    fn key_labels() {
        let k = |s: &'static str| gpui::Keystroke::parse(s).unwrap();
        assert_eq!(key_label(&k("cmd-shift-f"), true), "⇧⌘F");
        assert_eq!(key_label(&k("ctrl-shift-f"), false), "Ctrl+Shift+F");
        assert_eq!(key_label(&k("ctrl-`"), true), "⌃`");
        assert_eq!(key_label(&k("f1"), false), "F1");
        assert_eq!(key_label(&k("up"), true), "↑");
        assert_eq!(key_label(&k("escape"), false), "Esc");
        assert_eq!(key_label(&k("ctrl-tab"), false), "Ctrl+Tab");
    }
}
