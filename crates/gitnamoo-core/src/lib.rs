//! gitnamoo core: repository reading (gitoxide) and write operations (git CLI).

pub mod cli;
pub mod date;
pub mod graph;
pub mod guide;
pub mod lru;
pub mod repo;
pub mod scan;
pub mod watch;
pub mod worktree;

pub use gix::ObjectId;
pub use repo::{CommitDetail, CommitSummary, History, RefKind, RefLabel, Repo};
