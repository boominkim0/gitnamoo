//! Turn git's error output into a calm explanation: what happened, why, what
//! to do next, and which one-click fixes make sense.

/// A fix the app can run for the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fix {
    /// Run the same operation again.
    Retry,
    /// `git pull --rebase`
    PullRebase,
    /// `git pull --no-rebase` (merge commit)
    PullMerge,
    /// Stash local changes, pull, and restore them.
    StashAndPull,
    /// Stash local changes (then the user can retry).
    StashOnly,
    /// `git push -u origin <branch>`
    PushSetUpstream,
    /// Pull first, then push again.
    PullThenPush,
    /// `git push --force-with-lease` (asks for confirmation first).
    ForcePush,
    MergeAbort,
    RebaseAbort,
    SequencerAbort,
    /// Remove a stale `.git/index.lock`.
    RemoveLock,
    /// Show the 작업사항 screen (conflicts / changes).
    ShowChanges,
    OpenTerminal,
}

impl Fix {
    pub fn label(self) -> &'static str {
        match self {
            Fix::Retry => "다시 시도",
            Fix::PullRebase => "리베이스로 받기",
            Fix::PullMerge => "병합으로 받기",
            Fix::StashAndPull => "임시저장 후 받기",
            Fix::StashOnly => "변경 사항 임시저장",
            Fix::PushSetUpstream => "원격 브랜치 만들고 올리기",
            Fix::PullThenPush => "받은 뒤 다시 올리기",
            Fix::ForcePush => "강제로 올리기(안전)",
            Fix::MergeAbort => "병합 취소",
            Fix::RebaseAbort => "리베이스 취소",
            Fix::SequencerAbort => "체리픽/되돌리기 취소",
            Fix::RemoveLock => "잠금 파일 지우기",
            Fix::ShowChanges => "작업사항 보기",
            Fix::OpenTerminal => "터미널 열기",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Guide {
    /// Short, neutral headline.
    pub title: String,
    /// Plain-language cause.
    pub cause: String,
    /// What to do, in order.
    pub steps: Vec<String>,
    /// Buttons to offer, most useful first.
    pub fixes: Vec<Fix>,
    /// Purely informational (nothing actually went wrong).
    pub info: bool,
}

/// `op` is the user-facing operation name (e.g. "받기"); `log` is git's output.
pub fn explain(op: &str, log: &str) -> Guide {
    let l = log.to_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|n| l.contains(n));
    let g = |title: &str, cause: &str, steps: &[&str], fixes: &[Fix]| Guide {
        title: title.to_string(),
        cause: cause.to_string(),
        steps: steps.iter().map(|s| s.to_string()).collect(),
        fixes: fixes.to_vec(),
        info: false,
    };

    if has(&["no local changes to save", "임시저장할 변경 사항이 없습니다"]) {
        return Guide { info: true, ..g("임시저장할 내용이 없어요", "작업 폴더에 바뀐 파일이 없습니다.", &[], &[]) };
    }
    if has(&[crate::progress::STALLED.to_lowercase().as_str()]) {
        return g(
            "원격 저장소가 응답하지 않아요",
            "오랫동안 아무 응답이 없어 작업을 멈췄습니다. 네트워크가 느리거나 서버에 문제가 있을 수 있습니다.",
            &["인터넷·VPN 연결을 확인한 뒤 다시 시도하세요.", "로그인 창이 떠 있었다면 입력한 뒤 다시 시도하세요."],
            &[Fix::Retry],
        );
    }
    if has(&["index.lock", "another git process seems to be running"]) {
        return g(
            "다른 Git 작업이 끝나지 않았어요",
            "다른 프로그램(터미널, 에디터 등)이 Git 작업 중이거나, 이전 작업이 비정상 종료되며 잠금 파일(.git/index.lock)이 남았습니다.",
            &[
                "다른 곳에서 Git 명령이 실행 중이면 끝날 때까지 기다린 뒤 다시 시도하세요.",
                "실행 중인 작업이 없는데도 계속 이 안내가 뜨면 잠금 파일을 지우면 됩니다.",
            ],
            &[Fix::Retry, Fix::RemoveLock],
        );
    }
    if has(&[
        "authentication failed",
        "could not read username",
        "could not read password",
        "terminal prompts disabled",
        "permission denied (publickey)",
        "invalid username or password",
        "error: 403",
        "returned error: 403",
        "access denied",
        "repository not found",
    ]) {
        return g(
            "원격 저장소에 로그인하지 못했어요",
            "저장된 로그인 정보가 없거나 만료되었습니다. 비공개 저장소라면 권한이 없을 수도 있습니다.",
            &[
                "로그인 창에서 취소했거나 잘못 입력했다면 다시 시도해 사용자 이름과 비밀번호(GitHub 는 토큰)를 입력하세요.",
                "터미널에서 같은 명령(예: git pull)을 한 번 실행해 로그인하면, 이후에는 앱에서도 동작합니다.",
                "SSH 주소를 쓰고 있다면 SSH 키가 등록되어 있는지 확인하세요 (ssh -T git@github.com).",
                "저장소 접근 권한이 있는지 관리자에게 확인하세요.",
            ],
            &[Fix::OpenTerminal, Fix::Retry],
        );
    }
    if has(&[
        "could not resolve host",
        "connection timed out",
        "operation timed out",
        "network is unreachable",
        "failed to connect",
        "connection refused",
        "could not connect",
        "ssl certificate",
        "ssl_error",
        "tls handshake",
        "the remote end hung up unexpectedly",
    ]) {
        return g(
            "원격 저장소에 연결하지 못했어요",
            "인터넷 연결이나 VPN, 회사 네트워크 설정 때문에 원격 서버에 닿지 않았습니다.",
            &["인터넷·VPN 연결을 확인한 뒤 다시 시도하세요.", "계속 안 되면 잠시 후 다시 시도해 보세요."],
            &[Fix::Retry],
        );
    }
    if has(&["would be overwritten by merge", "would be overwritten by checkout", "your local changes to the following files would be overwritten", "please commit your changes or stash them"]) {
        let pulling = op.contains("받기");
        return g(
            "작업 중인 변경 사항과 겹쳐요",
            "아직 커밋하지 않은 파일이 이번 작업으로 덮어써질 수 있어 Git이 멈췄습니다. 변경 내용은 그대로 안전합니다.",
            &[
                "변경 사항을 임시저장한 뒤 다시 시도하고, 끝나면 임시저장을 다시 적용하세요.",
                "또는 변경 사항을 먼저 커밋해도 됩니다.",
            ],
            if pulling { &[Fix::StashAndPull, Fix::ShowChanges] } else { &[Fix::StashOnly, Fix::ShowChanges] },
        );
    }
    if has(&["not possible to fast-forward", "diverging branches", "have diverged", "need to specify how to reconcile"]) {
        return g(
            "내 커밋과 원격의 새 커밋이 갈라져 있어요",
            "원격에도 새 커밋이 있고 내 브랜치에도 아직 올리지 않은 커밋이 있어서, 그대로 받을 수 없습니다.",
            &[
                "리베이스로 받기: 원격 커밋 뒤에 내 커밋을 다시 쌓습니다. 기록이 깔끔합니다.",
                "병합으로 받기: 두 흐름을 합치는 병합 커밋을 만듭니다.",
                "어느 쪽이든 충돌이 나면 작업사항에서 해결할 수 있습니다.",
            ],
            &[Fix::PullRebase, Fix::PullMerge],
        );
    }
    if has(&["no tracking information", "has no upstream branch", "no upstream configured", "set-upstream"]) {
        if op.contains("올리기") {
            return g(
                "원격에 아직 이 브랜치가 없어요",
                "새로 만든 브랜치라 원격(origin)에 연결된 브랜치가 없습니다.",
                &["원격에 같은 이름의 브랜치를 만들면서 올리면 이후로는 바로 올리기·받기를 쓸 수 있습니다."],
                &[Fix::PushSetUpstream],
            );
        }
        return g(
            "연결된 원격 브랜치가 없어요",
            "이 브랜치는 원격 브랜치와 연결되어 있지 않아서 어디서 받을지 알 수 없습니다.",
            &["먼저 '올리기'로 원격에 브랜치를 만들면 자동으로 연결됩니다."],
            &[Fix::PushSetUpstream],
        );
    }
    if has(&["stale info"]) {
        return g(
            "원격 브랜치가 그사이 바뀌었어요",
            "마지막으로 최신화한 뒤 다른 사람이 원격 브랜치에 커밋을 올려서, 안전한 강제 올리기가 멈췄습니다. 그 커밋을 덮어쓰지 않았습니다.",
            &["최신화나 받기로 원격 커밋을 확인한 뒤, 그래도 덮어써야 할 때만 다시 강제로 올리세요."],
            &[Fix::PullRebase],
        );
    }
    if has(&["[rejected]", "non-fast-forward", "fetch first", "updates were rejected", "tip of your current branch is behind"]) {
        return g(
            "원격에 내가 받지 않은 커밋이 있어요",
            "다른 사람이 먼저 올린 커밋이 있어서 그대로 올리면 그 커밋이 사라질 수 있습니다.",
            &[
                "먼저 받기로 원격 커밋을 가져온 뒤 다시 올리세요.",
                "리베이스 등으로 내 기록을 일부러 고친 경우에만 강제로 올리기(안전)를 쓰세요. 원격이 마지막 최신화 뒤 바뀌었으면 Git이 멈춥니다.",
            ],
            &if op.contains("올리기") {
                vec![Fix::PullThenPush, Fix::PullRebase, Fix::ForcePush]
            } else {
                vec![Fix::PullThenPush, Fix::PullRebase]
            },
        );
    }
    if has(&["you are not currently on a branch", "detached head"]) {
        return g(
            "브랜치가 아닌 커밋에 있어요",
            "특정 커밋으로 체크아웃한 상태(detached HEAD)라 올리거나 받을 브랜치가 없습니다.",
            &["사이드바에서 브랜치를 더블클릭해 브랜치로 돌아가거나, 이 커밋에서 새 브랜치를 만드세요."],
            &[],
        );
    }
    if has(&["conflict", "could not apply", "fix conflicts", "merge conflict", "unmerged files", "needs merge"]) {
        let mut fixes = vec![Fix::ShowChanges];
        if has(&["rebase"]) {
            fixes.push(Fix::RebaseAbort);
        } else if has(&["cherry-pick", "revert"]) {
            fixes.push(Fix::SequencerAbort);
        } else {
            fixes.push(Fix::MergeAbort);
        }
        fixes.push(Fix::OpenTerminal);
        return g(
            "충돌을 해결해야 해요",
            "같은 부분이 양쪽에서 바뀌어 Git이 자동으로 합치지 못했습니다. 지금까지의 작업은 그대로 남아 있습니다.",
            &[
                "작업사항에서 충돌 표시(U)가 있는 파일을 열어 <<<<<<< ======= >>>>>>> 부분을 정리하세요.",
                "정리한 파일을 준비한 뒤, 터미널에서 계속하세요 (예: git rebase --continue, git merge --continue).",
                "처음 상태로 돌아가고 싶다면 취소 버튼을 누르세요.",
            ],
            &fixes,
        );
    }
    if has(&["not fully merged"]) {
        return g(
            "아직 병합되지 않은 브랜치예요",
            "이 브랜치에만 있는 커밋이 있어서, 지우면 그 커밋을 잃을 수 있습니다.",
            &["필요 없는 커밋이 확실할 때만 강제로 삭제하세요."],
            &[],
        );
    }
    if has(&["hook"]) {
        return g(
            "저장소의 훅(hook)이 작업을 막았어요",
            "이 저장소에 설정된 검사(lint, 테스트 등)가 실패했습니다.",
            &["아래 로그에서 실패한 검사 내용을 확인하고 고친 뒤 다시 시도하세요."],
            &[Fix::Retry, Fix::OpenTerminal],
        );
    }
    if has(&["nothing to commit"]) {
        return Guide { info: true, ..g("커밋할 내용이 없어요", "준비된 변경 사항이 없습니다.", &[], &[Fix::ShowChanges]) };
    }
    if has(&["already exists"]) {
        return g("같은 이름이 이미 있어요", "같은 이름의 브랜치나 태그가 이미 있습니다.", &["다른 이름을 사용하세요."], &[]);
    }
    if has(&["not a git repository"]) {
        return g(
            "Git 저장소를 찾지 못했어요",
            "폴더가 옮겨졌거나 지워졌을 수 있습니다.",
            &["새 탭에서 저장소를 다시 열어 주세요."],
            &[],
        );
    }
    g(
        &format!("{op}을(를) 완료하지 못했어요"),
        "Git이 작업을 끝내지 못했습니다. 저장소 상태는 바뀌지 않았거나, 일부만 진행되었을 수 있습니다.",
        &[
            "아래 로그에 Git이 알려준 원인이 있습니다.",
            "한 번 더 시도해 보고, 같은 문제가 반복되면 터미널에서 같은 명령을 실행해 자세한 내용을 확인하세요.",
        ],
        &[Fix::Retry, Fix::OpenTerminal],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_cases() {
        assert_eq!(explain("받기", "fatal: Not possible to fast-forward, aborting.").fixes, vec![Fix::PullRebase, Fix::PullMerge]);
        let push = explain("올리기", "fatal: The current branch feat has no upstream branch.");
        assert_eq!(push.fixes, vec![Fix::PushSetUpstream]);
        assert_eq!(
            explain("올리기", " ! [rejected]        main -> main (fetch first)").fixes[0],
            Fix::PullThenPush
        );
        assert!(explain("올리기", " ! [rejected]        main -> main (non-fast-forward)").fixes.contains(&Fix::ForcePush));
        assert!(!explain("받기", " ! [rejected] main (non-fast-forward)").fixes.contains(&Fix::ForcePush));
        assert_eq!(explain("올리기", " ! [rejected]        main -> main (stale info)").fixes, vec![Fix::PullRebase]);
        let stalled = format!("{} (180초 동안 응답 없음)", crate::progress::STALLED);
        assert_eq!(explain("최신화", &stalled).fixes, vec![Fix::Retry]);
        assert_eq!(
            explain("받기", "error: Your local changes to the following files would be overwritten by merge:").fixes[0],
            Fix::StashAndPull
        );
        assert!(explain("임시저장", "임시저장할 변경 사항이 없습니다").info);
        assert_eq!(explain("최신화", "fatal: Could not resolve host: github.com").fixes, vec![Fix::Retry]);
        assert_eq!(explain("받기", "fatal: could not read Username for 'https://github.com'").fixes[0], Fix::OpenTerminal);
        let conflict = explain("리베이스", "error: could not apply 1a2b3c... msg\nCONFLICT (content): Merge conflict in a.rs\nrebase");
        assert!(conflict.fixes.contains(&Fix::RebaseAbort));
        assert!(explain("받기", "fatal: Unable to create '/x/.git/index.lock': File exists.").fixes.contains(&Fix::RemoveLock));
        let unknown = explain("올리기", "something odd");
        assert!(unknown.title.contains("올리기"));
        assert_eq!(unknown.fixes, vec![Fix::Retry, Fix::OpenTerminal]);
    }
}
