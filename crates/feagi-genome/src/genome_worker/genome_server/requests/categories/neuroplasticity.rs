//! The old interface's neuroplasticity calls. It did nothing with them, and neither does this

use feagi_basis::feagi_basis_proc_common::define_request_message_category;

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
        "Status": {
            path: "status",
            description: "Get the plasticity status",
            alloc_only: true,
            response: {
                global_plasticity_enabled: bool,
                transforming_areas: Vec<String>,
                queue_depth: i32,
            },
        },
        "Transforming": {
            path: "transforming",
            description: "Get the areas that are transforming",
            alloc_only: true,
            response: {
                areas: Vec<String>,
            },
        },
    },
    create: {
        "Configure": {
            path: "configure",
            description: "Configure neuroplasticity",
            alloc_only: true,
            response: {
                message: String,
            },
        },
        "Enable": {
            path: "enable/:area_id<String>",
            path_item_descriptions: {
                area_id: "Cortical area ID",
            },
            description: "Enable plasticity of an area",
            alloc_only: true,
            response: {
                message: String,
            },
        },
        "Disable": {
            path: "disable/:area_id<String>",
            path_item_descriptions: {
                area_id: "Cortical area ID",
            },
            description: "Disable plasticity of an area",
            alloc_only: true,
            response: {
                message: String,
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
