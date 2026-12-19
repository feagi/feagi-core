//! Logging for the core, written once and compiled to the logger of the build.
//!
//! The macros `feagi_error!`, `feagi_warn!`, `feagi_info!`, `feagi_debug!` and `feagi_trace!` take a
//! component (see [`component`]), a text and its values. They create no types. What they become
//! depends on how `feagi-basis` is built:
//! - `log-tracing`: a `tracing` event at that level, with the component as its target.
//! - `log-defmt` on a bare metal target (and not `log-tracing`): a `defmt` frame. The component is
//!   checked but not sent. On a target with an operating system, ESP-IDF included, this feature
//!   does nothing.
//! - neither: nothing. The text and values are still checked, and never evaluated.
//!
//! Rules for a call:
//! - Never inside a burst.
//! - The component must be a constant.
//! - Values must be plain: no `?`, `return` or `.await`.
//! - Use only `{}`, `{:?}` and `{:08x}`-style forms, with the values listed after the text.
//!   `defmt` refuses `"{x}"`, `{:.2}` and `format_args!`.

pub mod component;
mod log_macros;

#[cfg(all(feature = "log-tracing", feature = "log-defmt", target_os = "none"))]
compile_error!("feagi-basis: choose one of `log-tracing` and `log-defmt` on a bare metal target");

/// Reached by the expanded log macros, so crates using them need no logging dependency of their own
#[doc(hidden)]
pub mod __log_backend {
    #[cfg(all(feature = "log-defmt", target_os = "none"))]
    pub use defmt;
    #[cfg(feature = "log-tracing")]
    pub use tracing;
}
