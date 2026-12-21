//! What programs ask of the brain by hand, under the path the old core had for agents. Agents themselves register over the
//! network, not here

use feagi_basis::feagi_basis_proc_common::define_request_message_category;
use std::collections::HashMap;

define_request_message_category! {
    category_name: "Agent",
    base_path: "v1/agent",
    category_description: "Stimulating the brain by hand",
    create: {
        "ManualStimulation": {
            path: "manual_stimulation",
            description: "Stimulate chosen voxels of cortical areas by hand. What exists is stimulated, also if other voxels or areas don't exist",
            alloc_only: true,
            payload: {
                stimulation_payload: HashMap<String, Vec<Vec<i32>>>, "Cortical area IDs to lists of [x, y, z] voxels",
                mode: Option<String>, "\"force_fire\" (if left out): every voxel fires in the next burst, or in the first one after a pause. \"candidate\": strong input, and the neurons decide if they fire. It is lost while bursts are paused",
                potential: Option<f32>, "What the neurons fire with, or how much input they get. Above 0. 100 if left out",
            },
            response: {
                success: bool, "If all voxels of all areas were stimulated",
                total_coordinates: u64, "Voxels that were stimulated",
                requested_coordinates: u64, "Voxels that were asked for",
                matched_coordinates: u64, "Voxels asked for that exist. One asked for twice counts twice",
                unique_neuron_ids: u64, "Neurons that were stimulated",
                coordinates_not_found: u64, "Voxels asked for that don't exist, in areas that do",
                mode: String, "What was done: force_fire or candidate",
                applied_potential: f32,
                successful_areas: u64, "Areas of which at least one voxel was stimulated",
                failed_areas: Vec<String>, "IDs of areas that don't exist or can't be stimulated. error says why",
                error: Option<String>, "What was not stimulated, and why",
            },
            error: {
                InvalidMode: "mode must be force_fire or candidate, or left out for force_fire",
                InvalidPotential: "potential must be a number above 0, or left out for 100",
                NotHandedOver: "The burst engine is too busy to take the stimulation, so nothing was stimulated. Try again",
            },
        },
    },
}
