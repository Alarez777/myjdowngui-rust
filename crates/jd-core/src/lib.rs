//! Domain model, JDownloader API bindings, state cache and synchronization
//! runtime for myjdowngui-rust. Nothing here depends on a GUI toolkit.

pub mod api;
pub mod cache;
pub mod cnl;
pub mod config;
pub mod model;
pub mod runtime;
pub mod state;

pub use cache::SnapshotStore;
pub use config::Config;
pub use runtime::{AddOrigin, Command, CoreHandle, LoginRequest};
pub use state::{ConnectionStatus, CoreState, Notice, Overlay, QueryResult, SnapshotIssues};
