//! Asks the engine for the fires of past bursts and the state of neurons. Changes nothing a burst reads, so bursting does not pause

use super::{GenomeConnectomeEditError, GenomeDesigner};
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use core::ops::Range;
use feagi_basis::parallelism::feagi_channel::request_response_channel::feagi_request_response_error::FeagiRequestResponseError;
use feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::NMEnum;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use feagi_connectome::connectome_burst::burst_basis::fire_record::{
    ConnectomeEditQueryFireRecord, ConnectomeEditResultantQueryFireRecord, ConnectomeEditSetFireRecording, FireRecordingChange,
};
use feagi_connectome::connectome_burst::burst_basis::neuron_inspection::{ConnectomeEditQueryNeuronState, NMNeuronStateTag};

pub(crate) type EngineArea<FIQ> = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Where the engine holds an area. None if there is no such area
    pub(crate) fn engine_cortical_index(&self, id: &CorticalIdentifier) -> Option<EngineArea<FIQ>> {
        self.cortical_areas.get(id).map(|(_, context)| context.cortical_area_index)
    }

    /// The voxel of a neuron of an area that is shown as voxels
    pub(crate) fn voxels_of_area(&self, id: &CorticalIdentifier) -> impl Fn(u32) -> Option<[u32; 3]> + use<FIQ> {
        let layout = self.voxel_layout_of(id);
        move |neuron| super::memory_inspection::voxel_in(layout.as_ref(), neuron)
    }

    /// How many bursts the record of the area holds now. None without a record
    pub(crate) async fn set_fire_recording(
        &mut self,
        area: EngineArea<FIQ>,
        change: FireRecordingChange,
    ) -> Result<Option<u32>, GenomeConnectomeEditError<FIQ>> {
        match self.request_edit(ConnectomeEditSetFireRecording { area, change }.into()).await? {
            ConnectomeEditResultantEnum::SetFireRecording(answer) => Ok(answer.0),
            _ => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
        }
    }

    pub(crate) async fn query_fire_record(
        &mut self,
        query: ConnectomeEditQueryFireRecord<FIQ>,
    ) -> Result<ConnectomeEditResultantQueryFireRecord<FIQ>, GenomeConnectomeEditError<FIQ>> {
        match self.request_edit(query.into()).await? {
            ConnectomeEditResultantEnum::QueryFireRecord(answer) => Ok(answer),
            _ => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
        }
    }

    pub(crate) async fn query_neuron_state(
        &mut self,
        area: EngineArea<FIQ>,
        neurons: Range<FIQ::NeuronIndexCountQuant>,
    ) -> Result<Option<NMEnum<NMNeuronStateTag>>, GenomeConnectomeEditError<FIQ>> {
        match self.request_edit(ConnectomeEditQueryNeuronState { area, neurons }.into()).await? {
            ConnectomeEditResultantEnum::QueryNeuronState(answer) => Ok(answer.0),
            _ => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
        }
    }
}
