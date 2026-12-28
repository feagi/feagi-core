//! Answers what the neurons of an area hold now, between bursts. Changes nothing

use crate::burst_cpu::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::connectome::{with_neuron_model, RayonConnectome, RayonNeuronModel};
use crate::burst_basis::connectome_editing::{ConnectomeEditError, ConnectomeEditHandler, ConnectomeEditStep};
use crate::burst_basis::neuron_inspection::{
    ConnectomeEditQueryNeuronState, ConnectomeEditResultantQueryNeuronState, NMNeuronStateTag, NeuronStatePiece, MOST_NEURONS_PER_ANSWER,
};
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::NeuronModelNeuronQuantIndex;
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
use crate::connectome_basis::neuron_models::neuron_models::{NMEnum, NMKind};
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

/// The values of the neurons at `places` of the model's lists
fn neuron_piece<FIQ: FeagiIndexQuantization, NM: RayonNeuronModel>(
    data: &mut RayonConnectome<FIQ>,
    places: core::ops::Range<usize>,
) -> Option<NeuronStatePiece<NM>> {
    let collections = NM::collections_mut(data);
    let mut piece = NeuronStatePiece::<NM> {
        potentials: heapless::Vec::new(),
        internal: heapless::Vec::new(),
        scratch: heapless::Vec::new(),
        variance: heapless::Vec::new(),
    };
    for place in places {
        let index = NeuronModelNeuronQuantIndex::<FIQ::NeuronIndexCountQuant>::quant_from_usize_unchecked(place);
        let neuron = collections.neurons.get(index)?;
        piece.potentials.push(*collections.potentials.get(index)?).ok()?;
        piece.internal.push(neuron.internal.clone()).ok()?;
        piece.scratch.push(neuron.scratch.clone()).ok()?;
        piece.variance.push(neuron.variance.clone()).ok()?;
    }
    Some(piece)
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditQueryNeuronState<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditQueryNeuronState<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeEditQueryNeuronState<FIQ> as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        let exists = self.cortical_areas.get(edit.area.quant_to_usize()).is_some_and(Option::is_some);
        let Some(element) = data.table_cortical.cortical_lookups.get(edit.area).filter(|_| exists) else {
            return Ok(ConnectomeEditResultantQueryNeuronState(None));
        };
        let kind = element.neuron_model_quant_identifier;
        let total = if matches!(kind, NMKind::FeagiLegacyMemory(_)) {
            0
        } else {
            element.number_neurons()
        };
        let first = edit.neurons.start.quant_to_usize().min(total);
        let end = edit.neurons.end.quant_to_usize().clamp(first, total.min(first + MOST_NEURONS_PER_ANSWER));
        let start = element.model_neuron_quant_start.quant_to_usize();
        let places = start + first..start + end;
        let answer: Option<NMEnum<NMNeuronStateTag>> = with_neuron_model!(
            kind,
            NM => neuron_piece::<FIQ, NM>(data, places).map(|piece| <NM as NeuronModel>::wrap::<NMNeuronStateTag>(piece).into()),
            _ => None
        );
        Ok(ConnectomeEditResultantQueryNeuronState(answer))
    }
}
