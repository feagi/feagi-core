//! Puts the neurons of one area to rest: charges, model state, one-burst marks and what is on its way to them. Weights, spike trains and
//! whatever a neuron or its area measured stay. Everything between bursts

use crate::burst_cpu::neuron_model_dynamics::{CPUParallelNeuronDynamics, NeuronCPUParallelDynamics};
use crate::burst_cpu::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::connectome::{with_neuron_model, RayonConnectome, RayonInputSlotQuant, RayonNeuronModel};
use crate::burst_basis::connectome_editing::{
    ConnectomeEditAreaReset, ConnectomeEditError, ConnectomeEditHandler, ConnectomeEditResultantAreaReset, ConnectomeEditStep,
};
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::neuron_models::neuron_models::NMKind;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::neurons::CorticalAreaNeuronPotential;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditAreaReset<FIQ>, RayonConnectome<FIQ>> for RayonConnectomeAllocator<FIQ> {
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditAreaReset<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeEditAreaReset<FIQ> as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        let area = edit.area;
        let details = self
            .cortical_areas
            .get(area.quant_to_usize())
            .and_then(Option::as_ref)
            .ok_or(ConnectomeEditError::InvalidCorticalAreaIndex(area))?;
        if matches!(details.neuron_model, NMKind::FeagiLegacyMemory(_)) {
            return Err(ConnectomeEditError::MismatchedNeuronModel(area));
        }
        let (first, end) = details.occupied_model_neuron_slots;
        let neurons = first.quant_to_usize()..end.quant_to_usize();
        with_neuron_model!(
            details.neuron_model,
            NM => data.rest_area::<NM>(area, neurons.clone()),
            _ => Err(ConnectomeEditError::MismatchedNeuronModel(area))
        )?;
        Ok(ConnectomeEditResultantAreaReset {
            neurons: FIQ::NeuronIndexCountQuant::quant_from_usize_unchecked(neurons.len()),
        })
    }
}

impl<FIQ: FeagiIndexQuantization> RayonConnectome<FIQ> {
    /// `neurons` are those of the area within its neuron model
    fn rest_area<NM>(
        &mut self,
        area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        neurons: core::ops::Range<usize>,
    ) -> Result<(), ConnectomeEditError<FIQ>>
    where
        NM: RayonNeuronModel,
        NM::MembranePotentialQuant: RayonInputSlotQuant,
        CPUParallelNeuronDynamics<FIQ, NM::QuantKind>: NeuronCPUParallelDynamics<FIQ, NM>,
    {
        // Everything is looked up before the first change. The area is known, so anything missing means the engine's tables disagree
        let missing = || ConnectomeEditError::GeneralEngineFailure("Data of an existing cortical area is missing!", true);
        let table = self.table_cortical.cortical_lookups.get(area).ok_or_else(missing)?;
        let (engine_start, rings) = (table.engine_neuron_start.quant_to_usize(), table.delayed_inputs);
        let count = neurons.len();
        let marked = engine_start..engine_start + count;
        if marked.end > self.phase_2_neuron_dynamics.neuron_flags.len() {
            return Err(missing());
        }

        let collections = NM::collections_mut(self);
        let potentials = collections.potentials.store_mut().get_mut(neurons.clone()).ok_or_else(missing)?;
        let internals = collections.neurons.store_mut().get_mut(neurons).ok_or_else(missing)?;
        potentials.fill(CorticalAreaNeuronPotential::QUANT_ZERO);
        for neuron in internals {
            <CPUParallelNeuronDynamics<FIQ, NM::QuantKind> as NeuronCPUParallelDynamics<FIQ, NM>>::rest_neuron(&mut neuron.internal);
        }
        let flags = self
            .phase_2_neuron_dynamics
            .neuron_flags
            .store_mut()
            .get_mut(marked)
            .ok_or_else(missing)?;
        // Only the marks of one burst. The other bits of the byte are settings
        for flags in flags {
            flags.set_scratch_is_firing(false);
            flags.set_scratch_is_getting_incoming_fire(false);
            flags.set_scratch_is_forced_to_fire(false);
            flags.set_scratch_is_held_silent(false);
        }

        if let Some(rings) = rings {
            for neuron in 0..count {
                // SAFETY: between bursts, so nothing takes input, and each neuron is touched once
                unsafe { self.delayed_inputs.forget_neuron::<NM::MembranePotentialQuant>(rings, neuron) };
            }
        }
        Ok(())
    }
}
