//! The logging macros. Each level is written out by hand on purpose: a `#[macro_export]` macro
//! made by another macro cannot be called by path inside its own crate.

/// Used by the logging macros when no logger is built in. Checks the text and the arguments, and
/// never evaluates them.
#[doc(hidden)]
#[macro_export]
macro_rules! __feagi_log_off {
    ($component:expr, $format:literal $(, $argument:expr)* $(,)?) => {{
        const _: &str = $component;
        let _ = || {
            let _ = ::core::format_args!($format $(, $argument)*);
        };
    }};
}

/// Logs an error for a component. See [`observability`](crate::observability) for what it becomes and the rules for a call.
#[cfg(feature = "log-tracing")]
#[macro_export]
macro_rules! feagi_error {
    ($component:expr, $format:literal $(, $argument:expr)* $(,)?) => {
        $crate::observability::__log_backend::tracing::error!(target: $component, $format $(, $argument)*)
    };
}

/// Logs an error for a component. See [`observability`](crate::observability) for what it becomes and the rules for a call.
#[cfg(all(feature = "log-defmt", target_os = "none", not(feature = "log-tracing")))]
#[macro_export]
macro_rules! feagi_error {
    ($component:expr, $format:literal $(, $argument:expr)* $(,)?) => {{
        const _: &str = $component;
        #[allow(unused_imports)]
        use $crate::observability::__log_backend::defmt;
        defmt::error!($format $(, $argument)*)
    }};
}

/// Logs an error for a component. See [`observability`](crate::observability) for what it becomes and the rules for a call.
#[cfg(not(any(feature = "log-tracing", all(feature = "log-defmt", target_os = "none"))))]
#[macro_export]
macro_rules! feagi_error {
    ($component:expr, $format:literal $(, $argument:expr)* $(,)?) => {
        $crate::__feagi_log_off!($component, $format $(, $argument)*)
    };
}

/// Logs a warning for a component. See [`observability`](crate::observability) for what it becomes and the rules for a call.
#[cfg(feature = "log-tracing")]
#[macro_export]
macro_rules! feagi_warn {
    ($component:expr, $format:literal $(, $argument:expr)* $(,)?) => {
        $crate::observability::__log_backend::tracing::warn!(target: $component, $format $(, $argument)*)
    };
}

/// Logs a warning for a component. See [`observability`](crate::observability) for what it becomes and the rules for a call.
#[cfg(all(feature = "log-defmt", target_os = "none", not(feature = "log-tracing")))]
#[macro_export]
macro_rules! feagi_warn {
    ($component:expr, $format:literal $(, $argument:expr)* $(,)?) => {{
        const _: &str = $component;
        #[allow(unused_imports)]
        use $crate::observability::__log_backend::defmt;
        defmt::warn!($format $(, $argument)*)
    }};
}

/// Logs a warning for a component. See [`observability`](crate::observability) for what it becomes and the rules for a call.
#[cfg(not(any(feature = "log-tracing", all(feature = "log-defmt", target_os = "none"))))]
#[macro_export]
macro_rules! feagi_warn {
    ($component:expr, $format:literal $(, $argument:expr)* $(,)?) => {
        $crate::__feagi_log_off!($component, $format $(, $argument)*)
    };
}

/// Logs an info message for a component. See [`observability`](crate::observability) for what it becomes and the rules for a call.
#[cfg(feature = "log-tracing")]
#[macro_export]
macro_rules! feagi_info {
    ($component:expr, $format:literal $(, $argument:expr)* $(,)?) => {
        $crate::observability::__log_backend::tracing::info!(target: $component, $format $(, $argument)*)
    };
}

/// Logs an info message for a component. See [`observability`](crate::observability) for what it becomes and the rules for a call.
#[cfg(all(feature = "log-defmt", target_os = "none", not(feature = "log-tracing")))]
#[macro_export]
macro_rules! feagi_info {
    ($component:expr, $format:literal $(, $argument:expr)* $(,)?) => {{
        const _: &str = $component;
        #[allow(unused_imports)]
        use $crate::observability::__log_backend::defmt;
        defmt::info!($format $(, $argument)*)
    }};
}

/// Logs an info message for a component. See [`observability`](crate::observability) for what it becomes and the rules for a call.
#[cfg(not(any(feature = "log-tracing", all(feature = "log-defmt", target_os = "none"))))]
#[macro_export]
macro_rules! feagi_info {
    ($component:expr, $format:literal $(, $argument:expr)* $(,)?) => {
        $crate::__feagi_log_off!($component, $format $(, $argument)*)
    };
}

/// Logs a debug message for a component. See [`observability`](crate::observability) for what it becomes and the rules for a call.
#[cfg(feature = "log-tracing")]
#[macro_export]
macro_rules! feagi_debug {
    ($component:expr, $format:literal $(, $argument:expr)* $(,)?) => {
        $crate::observability::__log_backend::tracing::debug!(target: $component, $format $(, $argument)*)
    };
}

/// Logs a debug message for a component. See [`observability`](crate::observability) for what it becomes and the rules for a call.
#[cfg(all(feature = "log-defmt", target_os = "none", not(feature = "log-tracing")))]
#[macro_export]
macro_rules! feagi_debug {
    ($component:expr, $format:literal $(, $argument:expr)* $(,)?) => {{
        const _: &str = $component;
        #[allow(unused_imports)]
        use $crate::observability::__log_backend::defmt;
        defmt::debug!($format $(, $argument)*)
    }};
}

/// Logs a debug message for a component. See [`observability`](crate::observability) for what it becomes and the rules for a call.
#[cfg(not(any(feature = "log-tracing", all(feature = "log-defmt", target_os = "none"))))]
#[macro_export]
macro_rules! feagi_debug {
    ($component:expr, $format:literal $(, $argument:expr)* $(,)?) => {
        $crate::__feagi_log_off!($component, $format $(, $argument)*)
    };
}

/// Logs a trace message for a component. See [`observability`](crate::observability) for what it becomes and the rules for a call.
#[cfg(feature = "log-tracing")]
#[macro_export]
macro_rules! feagi_trace {
    ($component:expr, $format:literal $(, $argument:expr)* $(,)?) => {
        $crate::observability::__log_backend::tracing::trace!(target: $component, $format $(, $argument)*)
    };
}

/// Logs a trace message for a component. See [`observability`](crate::observability) for what it becomes and the rules for a call.
#[cfg(all(feature = "log-defmt", target_os = "none", not(feature = "log-tracing")))]
#[macro_export]
macro_rules! feagi_trace {
    ($component:expr, $format:literal $(, $argument:expr)* $(,)?) => {{
        const _: &str = $component;
        #[allow(unused_imports)]
        use $crate::observability::__log_backend::defmt;
        defmt::trace!($format $(, $argument)*)
    }};
}

/// Logs a trace message for a component. See [`observability`](crate::observability) for what it becomes and the rules for a call.
#[cfg(not(any(feature = "log-tracing", all(feature = "log-defmt", target_os = "none"))))]
#[macro_export]
macro_rules! feagi_trace {
    ($component:expr, $format:literal $(, $argument:expr)* $(,)?) => {
        $crate::__feagi_log_off!($component, $format $(, $argument)*)
    };
}
