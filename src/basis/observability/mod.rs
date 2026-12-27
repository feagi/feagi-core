//! Core logging macros. Features `log-tracing` or `log-defmt` (bare metal only), not both; neither logs nothing and evaluates nothing.
//! Never log in a burst. Constant component, plain values (no `?`, `return`, `.await`), only `{}`, `{:?}`, `{:08x}` forms, args after the text.

pub mod component;
mod log_macros;

#[cfg(all(feature = "log-tracing", feature = "log-defmt"))]
compile_error!("feagi-basis: choose one of `log-tracing` and `log-defmt`");

/// Reached by the expanded log macros, so crates using them need no logging dependency of their own
#[doc(hidden)]
pub mod __log_backend {
    #[cfg(all(feature = "log-defmt", target_os = "none"))]
    pub use defmt;
    #[cfg(feature = "log-tracing")]
    pub use tracing;
}

pub(crate) use log_macros::__feagi_log_off;
pub(crate) use log_macros::feagi_debug;
pub(crate) use log_macros::feagi_error;
pub(crate) use log_macros::feagi_info;
pub(crate) use log_macros::feagi_trace;
pub(crate) use log_macros::feagi_warn;
