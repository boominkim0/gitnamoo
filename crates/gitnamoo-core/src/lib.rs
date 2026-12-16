//! gitnamoo core: repository reading (gitoxide) and write operations (git CLI).

pub mod ai;
pub mod ai_prompt;
pub mod askpass;
pub mod cli;
pub mod date;
pub mod graph;
pub mod guide;
pub mod lru;
pub mod progress;
pub mod remote;
pub mod repo;

pub use gix::ObjectId;
pub use repo::{CommitDetail, CommitSummary, History, RefKind, RefLabel, Repo};
