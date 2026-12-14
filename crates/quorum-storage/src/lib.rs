//! Local storage for the development server. Snapshots are authoritative.
//! SQLite is an incremental mirror and a bounded SSE journal.
#![forbid(unsafe_code)]

mod auth;
#[cfg(not(test))]
mod bridge;
mod checkpoint;
use quorum_files as files;
mod records;
mod snapshots;
mod sqlite;
