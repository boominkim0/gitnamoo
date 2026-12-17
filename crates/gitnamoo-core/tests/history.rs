//! End-to-end checks of the commits-screen operations against real git repositories.

use std::path::{Path, PathBuf};
use std::process::Command;

use gitnamoo_core::rebase_plan::{self, PlanItem, Step};
use gitnamoo_core::{ObjectId, history, undo};

fn sh(dir: &Path, args: &[&str]) {
    let out = Command::new("git").current_dir(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

fn text(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").current_dir(dir).args(args).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn rev(dir: &Path, r: &str) -> ObjectId {
    ObjectId::from_hex(text(dir, &["rev-parse", r]).as_bytes()).unwrap()
}

fn temp_repo(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gitnamoo-hist-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    sh(&dir, &["init", "-q", "-b", "main"]);
    sh(&dir, &["config", "user.name", "T"]);
    sh(&dir, &["config", "user.email", "t@example.com"]);
    sh(&dir, &["config", "commit.gpgsign", "false"]);
    sh(&dir, &["config", "tag.gpgsign", "false"]);
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    sh(&dir, &["add", "-A"]);
    sh(&dir, &["commit", "-qm", "init"]);
    dir
}

fn commit(dir: &Path, file: &str, content: &str, msg: &str) {
    std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
    std::fs::write(dir.join(file), content).unwrap();
    sh(dir, &["add", "-A"]);
    sh(dir, &["commit", "-qm", msg]);
}

fn subjects(dir: &Path) -> Vec<String> {
    text(dir, &["log", "--format=%s"]).lines().map(str::to_string).collect()
}

#[test]
fn search_index_and_path_filter() {
    let dir = temp_repo("search");
    commit(&dir, "src/login.rs", "x", "로그인 화면 추가");
    commit(&dir, "b.txt", "b", "Fix typo");
    let ix = history::CommitIndex::load(&dir).unwrap();
    assert_eq!(ix.len(), 3);
    let history::Query::Text(t) = history::parse_query("로그인") else { panic!() };
    assert_eq!(ix.search(&t), vec![rev(&dir, "HEAD~1")]);
    let short = rev(&dir, "HEAD").to_hex_with_len(7).to_string();
    let history::Query::Text(t) = history::parse_query(&short) else { panic!() };
    assert_eq!(ix.search(&t), vec![rev(&dir, "HEAD")]);
    assert_eq!(history::commits_touching(&dir, "src/login.rs").unwrap(), vec![rev(&dir, "HEAD~1")]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn file_history_follows_renames_and_blame() {
    let dir = temp_repo("filelog");
    commit(&dir, "a.txt", "one\ntwo\n", "second line");
    sh(&dir, &["mv", "a.txt", "b.txt"]);
    sh(&dir, &["commit", "-qm", "rename"]);
    let log = history::file_log(&dir, "b.txt", 100).unwrap();
    let names: Vec<&str> = log.iter().map(|e| e.summary.as_str()).collect();
    assert_eq!(names, vec!["rename", "second line", "init"]);
    assert_eq!(log[0].file.old_path.as_deref(), Some("a.txt"));
    assert_eq!(log[1].file.path, "a.txt");
    assert!(log[2].parent.is_none());

    let b = history::blame(&dir, rev(&dir, "HEAD"), "b.txt").unwrap();
    assert_eq!(b.lines.len(), 2);
    assert_eq!(b.commit_of(0).unwrap().summary, "init");
    assert_eq!(b.commit_of(1).unwrap().summary, "second line");
    assert!(b.starts_group(1));

    // The working folder's version: an edited line is not committed yet.
    std::fs::write(dir.join("b.txt"), "one\nTWO\nthree\n").unwrap();
    let w = history::blame_worktree(&dir, "b.txt").unwrap();
    assert_eq!(w.lines.len(), 3);
    assert_eq!(w.commit_of(0).unwrap().summary, "init");
    assert!(!w.commit_of(0).unwrap().is_uncommitted());
    assert!(w.commit_of(1).unwrap().is_uncommitted());
    assert!(w.commit_of(2).unwrap().is_uncommitted());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tags_create_and_push() {
    let dir = temp_repo("tags");
    let remote = dir.with_extension("remote.git");
    let _ = std::fs::remove_dir_all(&remote);
    sh(&dir, &["init", "-q", "--bare", remote.to_str().unwrap()]);
    sh(&dir, &["remote", "add", "origin", remote.to_str().unwrap()]);

    history::create_tag(&dir, "v1", "HEAD", None).unwrap();
    history::create_tag(&dir, "v2", "HEAD", Some("릴리스 2")).unwrap();
    assert!(history::create_tag(&dir, " ", "HEAD", None).is_err());
    assert_eq!(text(&dir, &["cat-file", "-t", "v1"]), "commit", "lightweight");
    assert_eq!(text(&dir, &["cat-file", "-t", "v2"]), "tag", "annotated");

    assert_eq!(history::tag_remote(&dir).unwrap(), "origin");
    assert_eq!(history::push_tag(&dir, "v2").unwrap(), "origin");
    assert_eq!(text(&remote, &["tag"]), "v2");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&remote);
}

#[test]
fn undo_commit_reset_and_branch_delete() {
    let dir = temp_repo("undo");
    let before = undo::head_state(&dir).unwrap();
    commit(&dir, "a.txt", "two\n", "second");
    let after = undo::head_state(&dir).unwrap();
    // Undo a commit: the change stays staged.
    let u = undo::Undo::for_head_change(before.clone(), after, undo::Mode::Soft).unwrap();
    undo::apply(&dir, &u).unwrap();
    assert_eq!(undo::head_state(&dir).unwrap(), before);
    assert_eq!(text(&dir, &["diff", "--cached", "--name-only"]), "a.txt");
    sh(&dir, &["commit", "-qm", "second again"]);
    // The same undo, worked out after the fact (commit made elsewhere).
    let u = undo::last_commit_undo(&dir).unwrap();
    assert!(matches!(&u, undo::Undo::Reset { before: b, mode: undo::Mode::Soft, .. } if b.head == before.head));

    // Undo a hard reset with --keep.
    let before = undo::head_state(&dir).unwrap();
    sh(&dir, &["reset", "-q", "--hard", "HEAD~1"]);
    let after = undo::head_state(&dir).unwrap();
    let u = undo::Undo::for_head_change(before.clone(), after, undo::Mode::Keep).unwrap();
    // Uncommitted, unrelated change is kept.
    std::fs::write(dir.join("other.txt"), "wip").unwrap();
    undo::apply(&dir, &u).unwrap();
    assert_eq!(undo::head_state(&dir).unwrap(), before);
    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "two\n");
    assert!(dir.join("other.txt").exists());
    // Applying again: the repository has moved on, so it is refused.
    assert!(undo::apply(&dir, &u).is_err());

    // Branch delete → recreate.
    sh(&dir, &["branch", "gone"]);
    let id = rev(&dir, "gone");
    sh(&dir, &["branch", "-D", "gone"]);
    undo::apply(&dir, &undo::Undo::RestoreBranch { name: "gone".into(), id }).unwrap();
    assert_eq!(rev(&dir, "gone"), id);

    // Reflog lists recent HEAD moves; reset --keep goes back to one.
    let log = undo::reflog(&dir, 30).unwrap();
    assert!(log.len() >= 4);
    assert!(log[0].message.starts_with("reset") || log[0].message.starts_with("commit"));
    let target = log.iter().find(|e| e.message.contains("commit (initial)")).unwrap().id;
    std::fs::remove_file(dir.join("other.txt")).unwrap();
    undo::reset_keep(&dir, &target.to_string()).unwrap();
    assert_eq!(rev(&dir, "HEAD"), target);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn interactive_rebase_plan() {
    let dir = temp_repo("rebase");
    commit(&dir, "b.txt", "b\n", "add b");
    commit(&dir, "b.txt", "b2\n", "fix b");
    commit(&dir, "c.txt", "c\n", "add c");
    commit(&dir, "d.txt", "d\n", "add d\n\nwith body");
    commit(&dir, "e.txt", "e\n", "add e");

    let (base, commits) = rebase_plan::plan_commits(&dir, rev(&dir, "HEAD~4")).unwrap();
    assert_eq!(base, Some(rev(&dir, "HEAD~5")));
    let names: Vec<&str> = commits.iter().map(|c| c.subject()).collect();
    assert_eq!(names, vec!["add b", "fix b", "add c", "add d", "add e"]);

    let step = |i: usize, step: Step, subject: Option<&str>| PlanItem { commit: commits[i].clone(), step, subject: subject.map(str::to_string) };
    // add b + fix b (fixup) renamed; drop add c; add e moved before add d, which is reworded.
    let plan = vec![
        step(0, Step::Pick, Some("add b (정리됨)")),
        step(1, Step::Fixup, None),
        step(2, Step::Drop, None),
        step(4, Step::Pick, None),
        step(3, Step::Reword, Some("add d, reworded")),
    ];
    rebase_plan::run_plan(&dir, base, &plan).unwrap();
    assert_eq!(subjects(&dir), vec!["add d, reworded", "add e", "add b (정리됨)", "init"]);
    assert_eq!(text(&dir, &["log", "-1", "--format=%b"]), "with body", "body kept on reword");
    assert_eq!(std::fs::read_to_string(dir.join("b.txt")).unwrap(), "b2\n");
    assert!(!dir.join("c.txt").exists());

    // Squash keeps both messages.
    let (base, commits) = rebase_plan::plan_commits(&dir, rev(&dir, "HEAD~1")).unwrap();
    let plan = vec![
        PlanItem { commit: commits[0].clone(), step: Step::Pick, subject: None },
        PlanItem { commit: commits[1].clone(), step: Step::Squash, subject: None },
    ];
    rebase_plan::run_plan(&dir, base, &plan).unwrap();
    assert_eq!(subjects(&dir), vec!["add e", "add b (정리됨)", "init"]);
    assert!(text(&dir, &["log", "-1", "--format=%B"]).contains("add d, reworded"));

    // From the root commit.
    let (base, commits) = rebase_plan::plan_commits(&dir, rev(&dir, "HEAD~2")).unwrap();
    assert!(base.is_none());
    let mut plan: Vec<PlanItem> = commits.into_iter().map(|c| PlanItem { commit: c, step: Step::Pick, subject: None }).collect();
    plan[0].step = Step::Reword;
    plan[0].subject = Some("시작".into());
    rebase_plan::run_plan(&dir, base, &plan).unwrap();
    assert_eq!(subjects(&dir).last().map(String::as_str), Some("시작"));

    // Uncommitted changes: refused before touching anything.
    std::fs::write(dir.join("a.txt"), "dirty\n").unwrap();
    let (base, commits) = rebase_plan::plan_commits(&dir, rev(&dir, "HEAD")).unwrap();
    let plan: Vec<PlanItem> = commits.into_iter().map(|c| PlanItem { commit: c, step: Step::Drop, subject: None }).collect();
    assert!(rebase_plan::run_plan(&dir, base, &plan).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rebase_plan_refuses_merges() {
    let dir = temp_repo("rebase-merge");
    sh(&dir, &["switch", "-q", "-c", "side"]);
    commit(&dir, "s.txt", "s\n", "side work");
    sh(&dir, &["switch", "-q", "main"]);
    commit(&dir, "m.txt", "m\n", "main work");
    sh(&dir, &["merge", "-q", "--no-edit", "--no-ff", "side"]);
    commit(&dir, "after.txt", "x\n", "after merge");
    let err = rebase_plan::plan_commits(&dir, rev(&dir, "HEAD~2")).unwrap_err();
    assert!(format!("{err}").contains("병합 커밋"), "{err}");
    // Starting after the merge is fine.
    let (_, commits) = rebase_plan::plan_commits(&dir, rev(&dir, "HEAD")).unwrap();
    assert_eq!(commits.len(), 1);
    // A commit not on the current branch.
    sh(&dir, &["switch", "-q", "-c", "other", "HEAD~2"]);
    commit(&dir, "o.txt", "o\n", "other");
    sh(&dir, &["switch", "-q", "main"]);
    assert!(rebase_plan::plan_commits(&dir, rev(&dir, "other")).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn submodules_and_signature() {
    let lib = temp_repo("sub-lib");
    let dir = temp_repo("sub-main");
    assert!(history::submodules(&dir).unwrap().is_empty());
    sh(&dir, &["-c", "protocol.file.allow=always", "submodule", "add", "-q", lib.to_str().unwrap(), "libs/lib"]);
    sh(&dir, &["commit", "-qm", "add submodule"]);
    let subs = history::submodules(&dir).unwrap();
    assert_eq!(subs.len(), 1);
    assert_eq!(subs[0].path, "libs/lib");
    assert_eq!(subs[0].state, history::SubmoduleState::UpToDate);
    assert_eq!(subs[0].commit, rev(&lib, "HEAD").to_string());
    history::update_submodules(&dir).unwrap();

    // Unsigned commit: nothing to show.
    assert_eq!(history::signature(&dir, rev(&dir, "HEAD")).unwrap(), None);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&lib);
}
