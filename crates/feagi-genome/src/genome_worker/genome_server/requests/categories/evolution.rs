//! The old interface's evolution calls. It did nothing with them, and neither does this

use crate::genome_worker::genome_server::requests::unread::Unread;
use crate::genome_worker::genome_server::requests::categories::stub_errors::LegacyStubError;
use feagi_basis::feagi_basis_proc_common::define_request_message_category;

define_request_message_category! {
    category_name: "Evolution",
    base_path: "v1/evolution",
    category_description: "Evolution calls of the old interface",
    read: {
        "Status": {
            path: "status",
            description: "Get the evolution status",
            alloc_only: true,
            response: {
                active: bool,
                generation: u64,
                population_size: u64,
            },
        },
    },
    create: {
        "Config": {
            path: "config",
            description: "Configure evolution",
            alloc_only: true,
            payload: {
                config: Option<Unread>, "The configuration",
            },
            response: {
                message: String,
            },
            error: LegacyStubError,
        },
    },
}
