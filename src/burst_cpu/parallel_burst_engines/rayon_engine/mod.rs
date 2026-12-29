
mod measurements;
mod connectome;
mod allocator;
mod memory;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod memory_quantization_tests;
mod memory_edits;
mod memory_inspection;
mod learning_edits;
mod area_reset;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod area_reset_tests;
mod learned_links;
mod learned_pieces;
#[cfg(feature = "allow-reshape-edits")]
mod learned_link_allocator;
#[cfg(feature = "allow-reshape-edits")]
mod learned_mapping_edits;
#[cfg(feature = "allow-reshape-edits")]
mod learned_links_saved;
#[cfg(feature = "allow-reshape-edits")]
mod memory_allocator;
mod modulation;
#[cfg(feature = "allow-reshape-edits")]
mod mapping_allocator;
#[cfg(feature = "allow-reshape-edits")]
mod learned_slots;
#[cfg(feature = "allow-reshape-edits")]
mod area_removal;
#[cfg(feature = "allow-reshape-edits")]
mod area_resize;
#[cfg(feature = "allow-reshape-edits")]
mod memory_clear;
#[cfg(feature = "allow-reshape-edits")]
mod memory_depth;
#[cfg(feature = "allow-reshape-edits")]
mod bundle_removal;
#[cfg(feature = "allow-reshape-edits")]
mod bundle_plasticity;
mod memory_limit;
mod delayed_inputs;
mod neuron_io;
mod kept_charges;
mod firing;
mod fire_record;
mod neuron_inspection;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod fire_record_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod plastic_synapses_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod chance_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod combined_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod kept_charges_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod twin_charge_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod delayed_inputs_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod area_removal_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod memory_input_removal_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod learning_edits_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod memory_inspection_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod firing_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod leak_equality_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod leak_regulation_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod area_resize_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod area_edit_fingerprint_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod memory_clear_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod memory_depth_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod bundle_removal_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod bundle_plasticity_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod fire_limit_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod learned_slots_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod learned_links_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod learned_links_recordings_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod learned_mapping_edits_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod learned_pieces_tests;

use crate::burst_basis::burst_engine::BurstEngine;
use crate::burst_basis::connectome_editing::{ConnectomeEditHandler, ConnectomeEditStep};
use crate::burst_basis::multi_engine::BurstEngineIndex;
use crate::burst_basis::visualization::{BurstEngineVisualizationSupport, BurstEngineVisualizationWriter};
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::parallelism::feagi_channel::base_channels::base_errors::FeagiChannelTransmitError;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::connectome::RayonConnectome;
use crate::burst_cpu::shared_structs::SeededRandom;


pub struct CPURayonBurstEngine<FIQ: FeagiIndexQuantization, VIS: BurstEngineVisualizationSupport> {
    visualizer_transmitter: VIS::VisualizationTransmitter,
    rayon_data: RayonConnectome<FIQ>,
    connectome_allocator: RayonConnectomeAllocator<FIQ>,
    burst_engine_index: BurstEngineIndex,
    /// What everything that neurons leave to chance starts from
    run_random: SeededRandom,
}

impl<FIQ: FeagiIndexQuantization, VIS: BurstEngineVisualizationWriter<FIQ>> BurstEngine<FIQ, VIS> for CPURayonBurstEngine<FIQ, VIS> {
    type InitParameters = CPURayonBurstEngineInitParameters;
    type InitError = CPURayonBurstEngineInitError;
    type ConnectomeData = RayonConnectome<FIQ>;
    type ConnectomeAllocator = RayonConnectomeAllocator<FIQ>;

    async fn init_burst_engine(parameters: Self::InitParameters, engine_index: BurstEngineIndex, visualizer_transmitter: VIS::VisualizationTransmitter) -> Result<Self, Self::InitError> {
        
       Ok(Self {
           visualizer_transmitter,
           rayon_data: Default::default(),
           connectome_allocator: RayonConnectomeAllocator::with_most_bytes(parameters.most_bytes).with_most_fire_record_bytes(parameters.most_fire_record_bytes),
           burst_engine_index: engine_index,
           // Engines number their neurons alike, so without its own index two of them would be in step
           run_random: SeededRandom::from_seed(parameters.run_seed).with(CHANCE_OF_NEURONS).with(u32::from(engine_index.0)),
       })
    }

    fn get_connectome_allocator_and_connectome_data(&mut self) -> (&mut Self::ConnectomeAllocator, &mut Self::ConnectomeData) {
        (&mut self.connectome_allocator, &mut self.rayon_data)
    }

    async fn run_burst(&mut self, send_visualization: bool) {
        let started = std::time::Instant::now();

        // Everything reads the signals the modulators had at the end of the burst before. Their phase comes last
        self.rayon_data.burst_phase_1_cortical_dynamics();
        self.rayon_data.burst_phase_1b_kept_charges();
        self.rayon_data.burst_phase_1c_graded_drivers();
        self.rayon_data.burst_phase_1d_area_dynamics();
        let current_burst = self.rayon_data.burst_index;
        // Chance goes round with the burst index: after 2^31 + 1 bursts it is that of the first burst again
        let burst_random = self.run_random.with(self.rayon_data.burst_index_from_start());
        self.rayon_data.burst_phase_2_neuron_dynamics(&current_burst, burst_random);
        self.rayon_data.burst_phase_2c_memory_sources();

        let mut is_firing_done = false;
        if send_visualization {
            let written = VIS::try_write_visualization(&self.visualizer_transmitter, |visualization| {
                self.rayon_data.burst_phase_3_firing(Some(visualization));
                is_firing_done = true;
            });
            // Closed means nobody is watching, which is not a skip
            if matches!(written, Err(FeagiChannelTransmitError::ChannelFull)) {
                self.rayon_data.measurements.count_visualization_skipped();
            }
        }
        if !is_firing_done {
            self.rayon_data.burst_phase_3_firing(None);
        }

        self.rayon_data.burst_phase_4_axon_bundle_dynamics(&current_burst);
        self.rayon_data.burst_phase_5_synapse_dynamics(&current_burst);
        self.rayon_data.burst_phase_5b_learned_links(&current_burst);
        self.rayon_data.burst_phase_5c_learned_links(&current_burst);
        self.rayon_data.burst_phase_5d_learned_links();
        self.rayon_data.burst_phase_6_synapse_consolidation();
        self.rayon_data.burst_phase_modulators();

        self.rayon_data.finish_burst(started);
    }
}


/// Keeps the chance of neurons apart from anything else worked out from the same seed. Any number will do that
/// nothing else is likely to add to a seed, such as a position
const CHANCE_OF_NEURONS: u32 = 0x6E65_7572;

// TODO put some thread allocation in here or something
/// What the arrays of the engine may hold in all, unless the init parameters say otherwise
pub const DEFAULT_MOST_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// What the records of past fires may hold together, unless the init parameters say otherwise
pub const DEFAULT_MOST_FIRE_RECORD_BYTES: u64 = 64 * 1024 * 1024;

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CPURayonBurstEngineInitParameters {
    /// Decides everything that is left to chance while running, such as if an excitable neuron fires. With the
    /// same one, the same neurons of a genome fire by chance from its first burst on
    pub run_seed: u64,
    /// The most bytes the arrays of the engine may hold. Adding an area, adding a mapping and resizing an area are refused before the
    /// first change when they would need more. This is where a device with little memory is given less than the default
    pub most_bytes: u64,
    /// The most bytes the records of past fires may hold together, apart from `most_bytes`. A record that would pass it is shorter than asked
    pub most_fire_record_bytes: u64,
}

impl Default for CPURayonBurstEngineInitParameters {
    fn default() -> Self {
        Self { run_seed: 0, most_bytes: DEFAULT_MOST_BYTES, most_fire_record_bytes: DEFAULT_MOST_FIRE_RECORD_BYTES }
    }
}


#[derive(Debug, thiserror::Error)]
pub enum CPURayonBurstEngineInitError {
    #[error("Failure trying to allocate requested threads")]
    FailedToAllocateThreads
}