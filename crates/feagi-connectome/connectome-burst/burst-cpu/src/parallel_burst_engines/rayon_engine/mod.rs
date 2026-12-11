use burst_basis::BurstEngine;
use burst_basis::connectome_editing::{ConnectomeEditEnumHandler, ConnectomeEditError, ConnectomeEditHandler, ConnectomeEditNothing};
use burst_basis::connectome_reshaping::ConnectomeReshapeStepEnum;
use burst_basis::multi_engine::BurstEngineIndex;
use burst_basis::visualization::BurstEngineVisualizationSupport;
use connectome_basis::quantization_levels::FeagiIndexQuantization;

pub mod burst_engine_cpu_rayon;
pub mod errors;
pub mod neuron_model_store;
pub mod neuron_data;

pub struct CPURayonBurstEngine<FIQ: FeagiIndexQuantization, VIS: BurstEngineVisualizationSupport> {
    visualizer_transmitter: VIS,
    
}


impl<FIQ: FeagiIndexQuantization, VIS: BurstEngineVisualizationSupport> BurstEngine<FIQ, VIS> for CPURayonBurstEngine<FIQ, VIS> {
    type InitParameters = CPURayonBurstEngineConstructor<FIQ>;
    type InitError = ();

    async fn init_burst_engine(parameters: Self::InitParameters, engine_index: BurstEngineIndex, visualization_transmitter: VIS::VisualizationTransmitter) -> Result<Self, Self::InitError> {
        
       Ok(Self {
           visualizer_transmitter: visualization_transmitter
       })
    }

    async fn run_burst(&mut self, send_visualization: bool) {
        todo!()
    }
}



impl<FIQ: FeagiIndexQuantization, VIS: BurstEngineVisualizationSupport> ConnectomeEditEnumHandler<FIQ> for CPURayonBurstEngine<FIQ, VIS> {}


impl<FIQ: FeagiIndexQuantization, VIS: BurstEngineVisualizationSupport> ConnectomeEditHandler<FIQ, ConnectomeEditNothing<FIQ>> for CPURayonBurstEngine<FIQ, VIS> {
    async fn handle_edit(&mut self, _edit: ConnectomeEditNothing<FIQ>) -> Result<ConnectomeEditNothing<FIQ>::Resultant, ConnectomeEditError<FIQ>> {
        Ok(ConnectomeEditNothing::new())
    }
}

impl<FIQ: FeagiIndexQuantization, VIS: BurstEngineVisualizationSupport> ConnectomeEditHandler<FIQ, ConnectomeReshapeStepEnum<FIQ>> for CPURayonBurstEngine<FIQ, VIS> {
    async fn handle_edit(&mut self, edit: ConnectomeReshapeStepEnum<FIQ>) -> Result<ConnectomeReshapeStepEnum<FIQ>::Resultant, ConnectomeEditError<FIQ>> {
        todo!()
    }
}


pub struct CPURayonBurstEngineConstructor<FIQ: FeagiIndexQuantization> {

}

