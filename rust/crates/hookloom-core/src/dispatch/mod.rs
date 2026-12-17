//! Hook payload dispatch, selection, combination, repeat suppression, caching, and sync core.

#[cfg(feature = "native")]
pub mod cache;
pub mod combine;
#[cfg(feature = "native")]
pub mod command_line;
#[cfg(feature = "native")]
pub mod execute;
pub mod ext_state;
pub mod payload;
pub mod permission_rule;
#[cfg(feature = "native")]
pub mod placeholders;
pub mod prompt_text;
#[cfg(feature = "native")]
pub mod repeat;
pub mod result;
#[cfg(feature = "native")]
pub mod run;
pub mod select;
pub mod shell;
#[cfg(feature = "native")]
pub mod state;
#[cfg(feature = "native")]
pub mod sync;
#[cfg(feature = "native")]
pub mod transcript;
