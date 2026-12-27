// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

// The REST server's router type nests deeply (one level per route and layer), and the compiler needs
// more than the default depth to lay out its async body
#![recursion_limit = "256"]
#![cfg_attr(not(feature = "std"), no_std)]

#[cfg(feature = "runtime_feagi_design_server")]
pub mod runtimes;

/// What a program takes of `feagi-basis`: to start a brain server and to name a node
pub mod feagi_basis {
    pub mod parallelism {
        #[cfg(feature = "std")]
        pub use ::feagi_basis::parallelism::block_on_thread;

        pub mod feagi_worker {
            pub mod feagi_worker_builder {
                pub use ::feagi_basis::parallelism::feagi_worker::feagi_worker_builder::{FeagiWorkerBuilder, WorkerStartError};
            }

            #[cfg(feature = "std")]
            pub mod worker_internals {
                pub mod worker_spawner_implementation {
                    pub mod impl_std {
                        pub use ::feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
                    }
                }
            }
        }
    }

    pub mod target_frequency {
        pub use ::feagi_basis::target_frequency::TargetFrequency;
    }

    pub mod feagi_id {
        pub mod feagi_id {
            pub use ::feagi_basis::feagi_id::feagi_id::FeagiID;
        }
    }
}

// What programs outside this repository use of the inner crates. A module has the name of its crate without
// `feagi_`, keeps the paths of that crate, and holds only what a program uses today. `io_units` and
// `connectome::neuron_layout` are also for a planned program: the input and output firmware of a chip
// `pns` is the exception: it hands out `feagi_agent_loop`, the agent that stands beside `feagi_pns`

/// The number types a brain is indexed with, its neuron models, and what a burst engine takes and gives
#[cfg(any(feature = "alloc", feature = "burst-esp32", feature = "feagi-io-units"))]
pub mod connectome {
    #[cfg(any(feature = "alloc", feature = "burst-esp32"))]
    pub use feagi_connectome::connectome_basis::neuron_models;
    #[cfg(any(feature = "alloc", feature = "burst-esp32"))]
    pub use feagi_connectome::connectome_basis::quantization_levels;
    /// The index size of a chip, for its neuron layouts
    #[cfg(not(any(feature = "alloc", feature = "burst-esp32")))]
    pub mod quantization_levels {
        pub use feagi_connectome::connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationLow};
    }

    /// Where the neurons of an area sit, to get from a voxel to a neuron and back
    pub mod neuron_layout {
        pub use feagi_connectome::connectome_basis::neuron_layout::{NeuronLayoutError, NeuronLayoutParameters};
        pub mod voxel {
            pub use feagi_connectome::connectome_basis::neuron_layout::voxel::{NeuronLayoutRestrictionVoxelError, NeuronLayoutVoxel};
        }
    }

    #[cfg(any(feature = "alloc", feature = "burst-esp32"))]
    pub mod burst_basis {
        pub use feagi_connectome::connectome_burst::burst_basis::{burst_engine, connectome_editing, multi_engine, neuron_io};
        /// The steps that a brain is loaded with
        #[cfg(feature = "std")]
        pub mod connectome_reshaping {
            pub use feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{
                ConnectomeReshapeStepEnum, ConnectomeReshapeStepResultantEnum,
            };
        }
    }

    #[cfg(feature = "std")]
    pub mod burst_cpu {
        pub mod parallel_burst_engines {
            pub mod rayon_engine {
                pub use feagi_connectome::connectome_burst::burst_cpu::parallel_burst_engines::rayon_engine::{
                    CPURayonBurstEngine, CPURayonBurstEngineInitParameters,
                };
            }
        }
    }

    #[cfg(feature = "burst-esp32")]
    pub use feagi_connectome::connectome_burst::burst_esp32;

    /// What the genome manager asks whoever runs the brain
    #[cfg(feature = "std")]
    pub mod worker_commands {
        pub use feagi_connectome::connectome_burst::worker_commands::{
            ConnectomeResponder, NeuralProcessingUnitRequest, NeuralProcessingUnitResultant,
        };
    }
}

/// Genome files, their storage and how to build one. Without `std` only the ids of cortical areas
#[cfg(feature = "genome")]
pub mod genome {
    pub mod basis {
        pub mod cortical_area {
            pub mod cortical_identifiers {
                pub use feagi_genome::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierBase64};
            }
        }
    }

    #[cfg(feature = "std")]
    pub mod genome_worker {
        /// The genomes a brain server has ready to load
        pub mod genome_load {
            pub use feagi_genome::genome_worker::genome_load::BuiltInGenomes;
        }

        pub mod genome_server {
            pub mod brain_summary {
                pub use feagi_genome::genome_worker::genome_server::brain_summary::{
                    create_brain_summary_channels, BrainSummary, BrainSummaryQuestion, BrainSummaryRequester,
                };
            }
            pub mod worker_builder {
                pub use feagi_genome::genome_worker::genome_server::worker_builder::GenomeManagerWorkerBuilder;
            }
            pub mod requests {
                pub mod categories {
                    pub mod cortical_area {
                        pub use feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::{
                            CorticalAreaIdList, CorticalAreaRequestCategory, CreateMultiCorticalAreaPropertiesFeagiRequestMessage,
                        };
                    }
                }
            }
        }
    }

    #[cfg(feature = "std")]
    pub mod data {
        pub mod genomes {
            pub use feagi_genome::data::genomes::{file, genome_builder, storage};
        }
    }
}

/// What a program needs to be a node on a FEAGI network and to reach the others
#[cfg(feature = "genome")]
pub mod interop {
    pub mod node {
        pub use feagi_interop::node::{feagi_node_flags, feagi_node_id, feagi_role};
    }

    pub mod transport {
        pub mod zenoh {
            #[cfg(feature = "std")]
            pub use feagi_interop::transport::zenoh::zenoh_worker_builder;
            pub use feagi_interop::transport::zenoh::{zenoh_configuration, zenoh_liveliness_path, zenoh_reached_at, zenoh_visualization_key};
        }

        #[cfg(feature = "rest_server")]
        pub mod rest {
            pub mod server {
                pub use feagi_interop::transport::rest::server::{error, web_page_access};
            }
        }
    }
}

/// What a sensor or motor unit is, to ask for one, and the coders between its values and voxels, for a chip too
#[cfg(feature = "feagi-io-units")]
pub mod io_units {
    pub use feagi_io_units::{
        AreaCoder, AreaCoding, BooleanLayout, CheckedUnit, CoderError, ColourSpace, Colours, Column, CorticalUnitSpawnRequest, Frames,
        GazeCommands, GazeState, GridLayout, MotorUnit, PercentageLayout, PictureLayout, PictureShape, Placement, RequestError, Segmentation,
        SensorUnit, SinkFull, SlidersState, Unit, UnitArea, UnitAreaError, UnitCoder, ValueCount, Voxel,
    };
}

/// Converts genomes of the old FEAGI
#[cfg(feature = "legacy-genomes")]
pub mod migrator {
    pub use feagi_migrator::{migrate_genome, MigrateError, MigrationReport, SkipReason};
}

/// An agent: the program of a body, connected to a brain
#[cfg(feature = "std")]
pub mod pns {
    pub mod agent {
        pub use feagi_agent_loop::agent::{AgentEvent, BurstReport, FeagiAgent, FeagiAgentError, LostReason, NotConfirmed, ValueShape};
        /// What the calls for sound and poses, and their errors, take and give
        pub use feagi_io_units::{CoderError, Colours, Joint, SpectrumColumn, ValueCount};
    }

    pub mod connection {
        pub use feagi_agent_loop::connection::{Connection, ConnectionError};
    }

    pub mod frames {
        pub use feagi_agent_loop::frames::{
            areas_bytes, is_newer, place_of, read_sensor_frame, BrainHeader, BrainState, FrameError, FrameWriter, SensorHeader, SensorNote,
            SENSOR_HEADER_BYTES,
        };
    }

    /// What an agent can say about its units, for [`agent::FeagiAgent::describe`]
    pub mod description {
        pub use feagi_agent_loop::description::{
            ChannelDescription, CommandStep, DescriptionFault, DescriptionRecord, PhysicalRange, UnitDescription, WriteDescriptionError,
        };
    }

    pub mod registration {
        pub use feagi_agent_loop::registration::{
            check_units, AcceptedRegistration, CorticalIdBytes, FeagiAgentIdentifier, RegisteredArea, RegistrationRefusal, StimulatedAreas,
            MAX_STIMULATED_AREAS_OF_AGENT, MAX_UNITS_OF_AGENT,
        };
    }

    pub mod safe_stop {
        pub use feagi_agent_loop::safe_stop::SafeStop;
    }

    /// Who limits a joint, for [`agent::FeagiAgent::set_speed_limit`], and why a motor call is refused
    pub mod motor_gate {
        pub use feagi_agent_loop::motor_gate::{MotorGateError, SpeedLimit};
    }
}

/*
picoserve should be spawning the right request type
what is causing all this nesting
proper http error codes
json generator should be static / schemas?
default worker spawner effort (nesting?)
a way to group channels a bit easier? (trait shenanigans?)
 */