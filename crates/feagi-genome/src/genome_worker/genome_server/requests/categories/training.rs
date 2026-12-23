//! The old interface's training calls. It did nothing with them, and neither does this

use crate::genome_worker::genome_server::requests::unread::Unread;
use crate::genome_worker::genome_server::requests::categories::stub_errors::LegacyStubError;
use feagi_basis::feagi_basis_proc_common::define_request_message_category;
use std::collections::HashMap;

define_request_message_category! {
    category_name: "Training",
    base_path: "v1/training",
    category_description: "Training calls of the old interface",
    read: {
        "ShockOptions": {
            path: "shock/options",
            description: "Get the shock options",
            alloc_only: true,
            response: {
                options: Vec<String>,
            },
        },
        "ShockStatus": {
            path: "shock/status",
            description: "Get the shock status",
            alloc_only: true,
            response: {
                active: bool,
                scenarios: Vec<String>,
            },
        },
        "BrainFitness": {
            path: "brain_fitness",
            description: "Get the fitness of the brain",
            alloc_only: true,
            response: {
                fitness: f64,
            },
        },
        "FitnessCriteria": {
            path: "fitness_criteria",
            description: "Get the fitness criteria",
            alloc_only: true,
            response: {
                criteria: HashMap<String, String>,
            },
        },
        "FitnessStats": {
            path: "fitness_stats",
            description: "Get the fitness statistics",
            alloc_only: true,
            response: {
                stats: HashMap<String, String>,
            },
        },
        "TrainingReport": {
            path: "training_report",
            description: "Get the training report",
            alloc_only: true,
            response: {
                report: HashMap<String, String>,
            },
        },
        "Status": {
            path: "status",
            description: "Get the training status",
            alloc_only: true,
            response: {
                active: bool,
                mode: String,
            },
        },
        "Stats": {
            path: "stats",
            description: "Get the training statistics",
            alloc_only: true,
            response: {
                total_episodes: u64,
                total_rewards: f64,
            },
        },
    },
    create: {
        "ShockActivate": {
            path: "shock/activate",
            description: "Activate a shock",
            alloc_only: true,
            response: {
                message: String,
            },
        },
        "Gameover": {
            path: "gameover",
            description: "Signal the end of a game",
            alloc_only: true,
            response: {
                message: String,
            },
        },
        "FitnessCriteria": {
            path: "fitness_criteria",
            description: "Set the fitness criteria",
            alloc_only: true,
            response: {
                message: String,
            },
        },
        "Config": {
            path: "config",
            description: "Configure training",
            alloc_only: true,
            response: {
                message: String,
            },
        },
        "Shock": {
            path: "shock",
            description: "Configure a shock",
            alloc_only: true,
            payload: {
                shock: Option<Unread>, "What to configure",
            },
            response: {
                message: String,
            },
            error: LegacyStubError,
        },
        "RewardIntensity": {
            path: "reward/intensity",
            description: "Retired",
            alloc_only: true,
            response: {
                message: String,
            },
            error: LegacyStubError,
        },
        "PunishmentIntensity": {
            path: "punishment/intensity",
            description: "Retired",
            alloc_only: true,
            response: {
                message: String,
            },
            error: LegacyStubError,
        },
    },
    edit: {
        "FitnessCriteria": {
            path: "fitness_criteria",
            description: "Update the fitness criteria",
            alloc_only: true,
            response: {
                message: String,
            },
        },
        "FitnessStats": {
            path: "fitness_stats",
            description: "Update the fitness statistics",
            alloc_only: true,
            response: {
                message: String,
            },
        },
    },
    delete: {
        "FitnessStats": {
            path: "fitness_stats",
            description: "Delete the fitness statistics",
            alloc_only: true,
            response: {
                message: String,
            },
        },
        "ResetFitnessStats": {
            path: "reset_fitness_stats",
            description: "Reset the fitness statistics",
            alloc_only: true,
            response: {
                message: String,
            },
        },
    },
}
