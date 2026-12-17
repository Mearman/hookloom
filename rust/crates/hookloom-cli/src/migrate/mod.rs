//! Native hook migration planner and crash-safe transactional applicator/rollback.

pub mod apply;
pub mod plan;

pub use apply::{
    EMPTY_REGISTRY, Locations, Migration, REGISTRY_SCHEMA_URL, RestoreKind, Restored, apply, plan,
    rollback,
};
pub use plan::{
    ANTIGRAVITY_GROUP_EVENTS, HarnessPlan, Moved, Staying, describe_handler, plan_import,
};
