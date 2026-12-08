//! This burst engine does nothing. It simply follows edit commands, and returns plausible responses.
//! No neuron or synapse dynamics are run on here

use burst_basis::BurstEngine;
use burst_basis::connectome_editing::{ConnectomeEditEnumHandler, ConnectomeEditError, ConnectomeEditHandler, ConnectomeEditNothing, ConnectomeEditStep};
use burst_basis::connectome_reshaping::ConnectomeReshapeStepEnum;
use burst_basis::multi_engine::BurstEngineIndex;
use burst_basis::visualization::BurstEngineVisualizationSupport;
use connectome_basis::neuron_model::wrapped_indexing::CorticalAreaEngineIndex;
use connectome_basis::quantization_levels::FeagiIndexQuantization;


pub struct BurstEngineCPUPlacebo<FIQ, VIS>
where
    FIQ: FeagiIndexQuantization,
    VIS: BurstEngineVisualizationSupport
{
    cortical_indexes: Vec<CorticalAreaEngineIndex<FIQ::CorticalAreaIndexCountQuant>>,
    next_cortical_index: CorticalAreaEngineIndex<FIQ::CorticalAreaIndexCountQuant>,
    _t: VIS::VisualizationTransmitter,
    _p: core::marker::PhantomData<VIS>
}

impl<FIQ, VIS> ConnectomeEditHandler<FIQ, ConnectomeReshapeStepEnum<FIQ>> for BurstEngineCPUPlacebo<FIQ, VIS>
where
    FIQ: FeagiIndexQuantization,
    VIS: BurstEngineVisualizationSupport,
{
    async fn handle_edit(&mut self, edit: ConnectomeReshapeStepEnum<FIQ>) -> Result<<ConnectomeReshapeStepEnum<FIQ> as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        todo!()
    }
}

impl<FIQ, VIS> ConnectomeEditEnumHandler<FIQ> for BurstEngineCPUPlacebo<FIQ, VIS> where FIQ: FeagiIndexQuantization, VIS: BurstEngineVisualizationSupport, {}


impl<FIQ, VIS> BurstEngine<FIQ, VIS> for BurstEngineCPUPlacebo<FIQ, VIS>
where
    FIQ: FeagiIndexQuantization,
    VIS: BurstEngineVisualizationSupport
{
    type InitParameters = ();
    type InitError = PlaceboEngineInitError;

    async fn init_burst_engine(parameters: Self::InitParameters, engine_index: BurstEngineIndex, visualization_transmitter: VIS::VisualizationTransmitter) -> Result<Self, Self::InitError> {
        todo!()
    }

    async fn run_burst(&mut self, send_visualization: bool) {
        todo!()
    }

    

}



impl<FIQ, VIS> ConnectomeEditHandler<FIQ, ConnectomeEditNothing<FIQ>> for BurstEngineCPUPlacebo<FIQ, VIS>
where
    FIQ: FeagiIndexQuantization,
    VIS: BurstEngineVisualizationSupport
{
    async fn handle_edit(&mut self, edit: ConnectomeEditNothing<FIQ>) -> Result<<burst_basis::connectome_editing::ConnectomeEditNothing<FIQ> as burst_basis::connectome_editing::ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        todo!()
    }
}







#[derive(Debug, thiserror::Error)]
pub enum PlaceboEngineInitError {
    #[error("Unknown")]
    Unknown
}

