
mod connectome;
mod allocator;
#[cfg(feature = "allow-reshape-edits")]
mod mapping_allocator;

use burst_basis::burst_engine::BurstEngine;
use burst_basis::connectome_editing::{ConnectomeEditHandler, ConnectomeEditStep};
use burst_basis::multi_engine::BurstEngineIndex;
use burst_basis::visualization::{BurstEngineVisualizationSupport, BurstEngineVisualizationWriter};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_basis::BurstIndex;
use crate::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::parallel_burst_engines::rayon_engine::connectome::RayonConnectome;


pub struct CPURayonBurstEngine<FIQ: FeagiIndexQuantization, VIS: BurstEngineVisualizationSupport> {
    visualizer_transmitter: VIS::VisualizationTransmitter,
    rayon_data: RayonConnectome<FIQ>,
    connectome_allocator: RayonConnectomeAllocator<FIQ>,
    burst_engine_index: BurstEngineIndex,
    burst_index: BurstIndex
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
           connectome_allocator: RayonConnectomeAllocator::default(),
           burst_engine_index: engine_index,
           burst_index: BurstIndex::default()
       })
    }

    fn get_connectome_allocator_and_connectome_data(&mut self) -> (&mut Self::ConnectomeAllocator, &mut Self::ConnectomeData) {
        (&mut self.connectome_allocator, &mut self.rayon_data)
    }

    async fn run_burst(&mut self, send_visualization: bool) {

        // TODO cortical dynamics
        self.rayon_data.burst_phase_2_neuron_dynamics(&self.burst_index);

        if send_visualization {
            VIS::try_write_visualization(&self.visualizer_transmitter, |visualization| {
                self.rayon_data.burst_phase_3_visualization(visualization);
            });
        }

        // TODO axon bundle dynamics
        self.rayon_data.burst_phase_5_synapse_dynamics(&self.burst_index);
        self.rayon_data.burst_phase_6_synapse_consolidation();

        // Increment burst at the end after we send everything, because rollovers take a while to manage
        let rolled_over = self.burst_index.increment_with_rollover();
        if rolled_over {
            // TODO manage rollover
        }
    }
}


// TODO put some thread allocation in here or something
pub struct CPURayonBurstEngineInitParameters;


#[derive(Debug, thiserror::Error)]
pub enum CPURayonBurstEngineInitError {
    #[error("Failure trying to allocate requested threads")]
    FailedToAllocateThreads
}