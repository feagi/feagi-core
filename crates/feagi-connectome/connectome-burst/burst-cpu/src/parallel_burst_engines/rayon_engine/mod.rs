
mod data;
mod allocator;

use burst_basis::burst_engine::BurstEngine;
use burst_basis::connectome_editing::{ConnectomeEditCorticalAreaProperties, ConnectomeEditError, ConnectomeEditHandler, ConnectomeEditNothing, ConnectomeEditStep};
use burst_basis::multi_engine::BurstEngineIndex;
use burst_basis::visualization::BurstEngineVisualizationSupport;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::parallel_burst_engines::rayon_engine::data::RayonData;



pub struct CPURayonBurstEngine<FIQ: FeagiIndexQuantization, VIS: BurstEngineVisualizationSupport> {
    visualizer_transmitter: VIS::VisualizationTransmitter,
    rayon_data: RayonData<FIQ>,
    connectome_allocator: RayonConnectomeAllocator<FIQ>,
    burst_engine_index: BurstEngineIndex,
}

impl<FIQ: FeagiIndexQuantization, VIS: BurstEngineVisualizationSupport> BurstEngine<FIQ, VIS> for CPURayonBurstEngine<FIQ, VIS> {
    type InitParameters = CPURayonBurstEngineInitParameters;
    type InitError = CPURayonBurstEngineInitError;
    type ConnectomeData = RayonData<FIQ>;
    type ConnectomeAllocator = RayonConnectomeAllocator<FIQ>;

    async fn init_burst_engine(parameters: Self::InitParameters, engine_index: BurstEngineIndex, visualizer_transmitter: VIS::VisualizationTransmitter) -> Result<Self, Self::InitError> {
        
       Ok(Self {
           visualizer_transmitter,
           rayon_data: Default::default(),
           connectome_allocator: RayonConnectomeAllocator::default(),
           burst_engine_index: engine_index,
       })
    }

    fn get_connectome_allocator_and_connectome_data(&mut self) -> (&mut Self::ConnectomeAllocator, &mut Self::ConnectomeData) {
        todo!()
    }

    async fn run_burst(&mut self, send_visualization: bool) {
        todo!()
    }
}


// TODO put some thread allocation in here or something
pub struct CPURayonBurstEngineInitParameters;


#[derive(Debug, thiserror::Error)]
pub enum CPURayonBurstEngineInitError {
    #[error("Failure trying to allocate requested threads")]
    FailedToAllocateThreads
}