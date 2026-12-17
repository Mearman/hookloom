//! Pure-Rust core for `Mearman/hookloom`: one cross-harness hook registry, matcher,
//! permission-rule engine, dispatcher, and canonical `agent-session` synchronization worker.

#![forbid(unsafe_code)]

pub mod dispatch;
pub mod error;
pub mod events;
#[cfg(feature = "native")]
pub mod files;
#[cfg(feature = "native")]
pub mod lock;
pub mod matcher;
#[cfg(feature = "native")]
pub mod paths;
#[cfg(feature = "native")]
pub mod process_tree;
pub mod registry;

pub use error::HookloomError;
pub use events::{EventContract, GENERAL_TIMEOUT_SECONDS, Harness, event_contract, event_names};
pub use matcher::{matches_everything, matches_matcher};
pub use registry::check::{Problem, check_registry};
pub use registry::schema::{
    CacheConfig, CommandHandler, CommonHandlerFields, Group, Handler, HttpHandler, OnFailure,
    Registry, RepeatConfig, ShellKind, WhenFilter, handlers_of, parse_registry,
};

#[cfg(feature = "native")]
pub use dispatch::run::{dispatch, dispatch_with};
#[cfg(feature = "native")]
pub use dispatch::sync::{
    SYNC_TRIGGER_EVENTS, SyncWorkerPayload, is_sync_trigger_event, run_sync_worker,
    spawn_detached_sync_worker, trigger_response,
};
