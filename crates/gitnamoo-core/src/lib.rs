//! gitnamoo core: repository reading (gitoxide) and write operations (git CLI).

pub mod cli;
pub mod date;
pub mod graph;
pub mod guide;
pub mod history;
pub mod lru;
pub mod rebase_plan;
pub mod repo;
pub mod undo;

pub use gix::ObjectId;
pub use repo::{CommitDetail, CommitSummary, History, RefKind, RefLabel, Repo};
