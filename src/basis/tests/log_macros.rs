//! The logging macros: with `log-tracing` they reach a `tracing` subscriber, without it they
//! check their arguments and never evaluate them.

use crate::basis::observability::component;
use crate::basis::{feagi_debug, feagi_error, feagi_info, feagi_trace, feagi_warn};

#[cfg(feature = "log-tracing")]
mod with_tracing {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tracing::field::{Field, Visit};
    use tracing::span::{Attributes, Id, Record};
    use tracing::{Event, Level, Metadata, Subscriber};

    type Seen = Arc<Mutex<Vec<(Level, String, String)>>>;

    struct Capture(Seen);

    struct Text(String);

    impl Visit for Text {
        fn record_debug(&mut self, field: &Field, value: &dyn core::fmt::Debug) {
            if field.name() == "message" {
                self.0 = format!("{value:?}");
            }
        }
    }

    impl Subscriber for Capture {
        fn enabled(&self, _: &Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, _: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }
        fn record(&self, _: &Id, _: &Record<'_>) {}
        fn record_follows_from(&self, _: &Id, _: &Id) {}
        fn event(&self, event: &Event<'_>) {
            let mut text = Text(String::new());
            event.record(&mut text);
            let meta = event.metadata();
            self.0.lock().unwrap().push((*meta.level(), meta.target().to_string(), text.0));
        }
        fn enter(&self, _: &Id) {}
        fn exit(&self, _: &Id) {}
    }

    fn capture(run: impl FnOnce()) -> Vec<(Level, String, String)> {
        let seen: Seen = Arc::default();
        tracing::subscriber::with_default(Capture(seen.clone()), run);
        let out = seen.lock().unwrap().clone();
        out
    }

    #[test]
    fn all_levels_reach_the_subscriber() {
        let seen = capture(|| {
            feagi_error!(component::BURST, "error {}", 1);
            feagi_warn!(component::BURST, "warn {:?}", "two");
            feagi_info!(component::GENOME, "info {:08x}", 255u32);
            feagi_debug!(component::GENOME, "debug {} {}", 4, 5);
            feagi_trace!(component::BURST, "trace");
        });
        let expected = [
            (Level::ERROR, component::BURST, "error 1"),
            (Level::WARN, component::BURST, "warn \"two\""),
            (Level::INFO, component::GENOME, "info 000000ff"),
            (Level::DEBUG, component::GENOME, "debug 4 5"),
            (Level::TRACE, component::BURST, "trace"),
        ];
        assert_eq!(seen.len(), expected.len());
        for (got, want) in seen.iter().zip(expected) {
            assert_eq!((got.0, got.1.as_str(), got.2.as_str()), want);
        }
    }

    #[test]
    fn trailing_comma_and_no_arguments_compile() {
        let seen = capture(|| {
            feagi_info!(component::BURST, "value {}", 7,);
            feagi_info!(component::BURST, "plain");
        });
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0].2, "value 7");
        assert_eq!(seen[1].2, "plain");
    }
}

#[cfg(not(feature = "log-tracing"))]
mod without_logger {
    use super::*;
    use core::sync::atomic::{AtomicUsize, Ordering};

    static CALLS: AtomicUsize = AtomicUsize::new(0);

    fn counted() -> u32 {
        CALLS.fetch_add(1, Ordering::Relaxed);
        1
    }

    #[test]
    fn arguments_are_not_evaluated() {
        feagi_error!(component::BURST, "error {}", counted());
        feagi_warn!(component::BURST, "warn {:?}", counted());
        feagi_info!(component::GENOME, "info {:08x}", counted());
        feagi_debug!(component::GENOME, "debug {} {}", counted(), counted());
        feagi_trace!(component::BURST, "trace {}", counted());
        assert_eq!(CALLS.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn trailing_comma_and_no_arguments_compile() {
        feagi_info!(component::BURST, "value {}", counted(),);
        feagi_info!(component::BURST, "plain");
        assert_eq!(CALLS.load(Ordering::Relaxed), 0);
    }
}
