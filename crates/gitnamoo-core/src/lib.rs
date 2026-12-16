//! gitnamoo core: repository reading (gitoxide) and write operations (git CLI).

pub mod ai;
pub mod ai_prompt;
pub mod askpass;
pub mod cli;
pub mod conflict;
pub mod date;
pub mod graph;
pub mod guide;
pub mod history;
pub mod lru;
pub mod progress;
pub mod rebase_plan;
pub mod remote;
pub mod repo;
pub mod scan;
pub mod stage_parts;
pub mod undo;
pub mod watch;
pub mod worktree;

pub use gix::ObjectId;
pub use repo::{CommitDetail, CommitSummary, History, RefKind, RefLabel, Repo};
