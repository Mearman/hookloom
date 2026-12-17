//! Registry schema parsing, contract checking, and native memoized loading.

pub mod check;
#[cfg(feature = "native")]
pub mod load;
pub mod schema;
