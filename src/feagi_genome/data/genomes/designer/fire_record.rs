//! Asks the engine for the fires of past bursts and the state of neurons. Changes nothing a burst reads, so bursting does not pause

use super::{GenomeConnectomeEditError, GenomeDesigner};
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use core::num::NonZeroU32;
use core::ops::Range;
use crate::basis::parallelism::feagi_channel::request_response_channel::feagi_request_response_error::FeagiRequestResponseError;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use crate::feagi_connectome::connectome_burst::burst_basis::fire_record::{
    ConnectomeEditHoldFireRecords, ConnectomeEditQueryFireRecord, ConnectomeEditResultantHoldFireRecords, ConnectomeEditResultantQueryFireRecord,
    ConnectomeEditSetFireRecording, FireRecordingChange,
};
use crate::feagi_connectome::connectome_burst::burst_basis::neuron_inspection::{ConnectomeEditQueryNeuronState, NMNeuronStateTag};

pub(in crate::feagi_genome) type EngineArea<FIQ> = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Where the engine holds an area. None if there is no such area
    pub(in crate::feagi_genome) fn engine_cortical_index(&self, id: &CorticalIdentifier) -> Option<EngineArea<FIQ>> {
        self.cortical_areas.get(id).map(|(_, context)| context.cortical_area_index)
    }

    /// The voxel of a neuron of an area that is shown as voxels
    pub(in crate::feagi_genome) fn voxels_of_area(&self, id: &CorticalIdentifier) -> impl Fn(u32) -> Option<[u32; 3]> + use<FIQ> {
        let layout = self.voxel_layout_of(id);
        move |neuron| super::memory_inspection::voxel_in(layout.as_ref(), neuron)
    }

    /// How many bursts the record of the area holds now. None without a record
    pub(in crate::feagi_genome) async fn set_fire_recording(
        &mut self,
        area: EngineArea<FIQ>,
        change: FireRecordingChange,
    ) -> Result<Option<u32>, GenomeConnectomeEditError<FIQ>> {
        match self.request_edit(ConnectomeEditSetFireRecording { area, change }.into()).await? {
            ConnectomeEditResultantEnum::SetFireRecording(answer) => Ok(answer.0),
            _ => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
        }
    }

    /// Gives each area a record of at least `bursts`, sent ahead, so that they take few bursts however many areas there are. The bursts each
    /// record holds room for, in the order of the areas
    pub(in crate::feagi_genome) async fn grow_fire_records(
        &mut self,
        areas: &[EngineArea<FIQ>],
        bursts: NonZeroU32,
    ) -> Result<Vec<Option<u32>>, GenomeConnectomeEditError<FIQ>> {
        let change = FireRecordingChange::Grow(bursts);
        self.request_edits_ahead(areas.len(), |place| ConnectomeEditSetFireRecording { area: areas[place], change }.into())
            .await
            .into_iter()
            .map(|answer| match answer? {
                ConnectomeEditResultantEnum::SetFireRecording(answer) => Ok(answer.0),
                _ => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
            })
            .collect()
    }

    pub(in crate::feagi_genome) async fn hold_fire_records(
        &mut self,
        step: ConnectomeEditHoldFireRecords,
    ) -> Result<ConnectomeEditResultantHoldFireRecords, GenomeConnectomeEditError<FIQ>> {
        match self.request_edit(step.into()).await? {
            ConnectomeEditResultantEnum::HoldFireRecords(answer) => Ok(answer),
            _ => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
        }
    }

    /// The answers to the queries, in order, sent ahead
    pub(in crate::feagi_genome) async fn query_fire_records_ahead(
        &mut self,
        queries: &[ConnectomeEditQueryFireRecord<FIQ>],
    ) -> Result<Vec<ConnectomeEditResultantQueryFireRecord<FIQ>>, GenomeConnectomeEditError<FIQ>> {
        self.request_edits_ahead(queries.len(), |place| queries[place].clone().into())
            .await
            .into_iter()
            .map(|answer| match answer? {
                ConnectomeEditResultantEnum::QueryFireRecord(answer) => Ok(answer),
                _ => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
            })
            .collect()
    }

    pub(in crate::feagi_genome) async fn query_fire_record(
        &mut self,
        query: ConnectomeEditQueryFireRecord<FIQ>,
    ) -> Result<ConnectomeEditResultantQueryFireRecord<FIQ>, GenomeConnectomeEditError<FIQ>> {
        match self.request_edit(query.into()).await? {
            ConnectomeEditResultantEnum::QueryFireRecord(answer) => Ok(answer),
            _ => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
        }
    }

    pub(in crate::feagi_genome) async fn query_neuron_state(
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
