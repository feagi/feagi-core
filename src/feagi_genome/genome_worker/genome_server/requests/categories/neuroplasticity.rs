//! The old interface's neuroplasticity calls that a program still makes. Both are answered as not implemented

use crate::basis::feagi_basis_proc_common::define_request_message_category;

define_request_message_category! {
    category_name: "Neuroplasticity",
    base_path: "v1/neuroplasticity",
    category_description: "Neuroplasticity calls of the old interface",
    read: {
        "QueueDepth": {
            path: "plasticity_queue_depth",
            description: "Get the plasticity queue depth",
            alloc_only: true,
            response: {
                depth: i32,
            },
        },
    },
    edit: {
        "QueueDepth": {
            path: "plasticity_queue_depth",
            description: "Set the plasticity queue depth",
            alloc_only: true,
            payload: {
                depth: i32, "The depth",
            },
            response: {
                message: String,
            },
        },
    },
}
