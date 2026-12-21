//! Input from outside of the brain, and the firing of chosen areas back out

use super::connectome::{with_neuron_model, RayonConnectome, RayonNeuronModel, RayonTableCorticalElement};
use super::CPURayonBurstEngine;
use crate::neuron_model_dynamics::{CPUParallelNeuronDynamics, NeuronCPUParallelDynamics};
use burst_basis::neuron_io::{BurstEngineNeuronIo, NeuronIoError, NeuronSignal};
use burst_basis::visualization::BurstEngineVisualizationSupport;
use connectome_basis::neuron_layout::NeuronLayoutParameters;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, EngineNeuronIndex, NeuronModelNeuronQuantIndex};
use connectome_basis::neuron_models::neuron_models::NMKind;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use feagi_basis::prelude::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};

impl<FIQ: FeagiIndexQuantization, VIS: BurstEngineVisualizationSupport> BurstEngineNeuronIo<FIQ> for CPURayonBurstEngine<FIQ, VIS> {
    fn add_neuron_input(
        &mut self,
        area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        input: &[NeuronSignal<FIQ>],
    ) -> Result<(), NeuronIoError> {
        self.check_area_exists(area)?;
        self.rayon_data.add_neuron_input(area, input)
    }

    fn force_neurons_to_fire(
        &mut self,
        area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        neurons: &[NeuronSignal<FIQ>],
    ) -> Result<(), NeuronIoError> {
        self.check_area_exists(area)?;
        self.rayon_data.force_neurons_to_fire(area, neurons)
    }

    fn for_each_fired_neuron(
        &self,
        area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        mut read: impl FnMut(CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>),
    ) -> Result<(), NeuronIoError> {
        let (element, number_neurons) = self.existing_area(area)?;
        let start = element.engine_neuron_start.quant_to_usize();
        // Nothing changes these flags between the neuron dynamics of one burst and the next
        let flags = &self.rayon_data.phase_2_neuron_dynamics.neuron_flags.store()[start..start + number_neurons];
        for (neuron, _) in flags.iter().enumerate().filter(|(_, flags)| flags.scratch_is_firing()) {
            read(CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron));
        }
        Ok(())
    }

    fn keep_charges(&mut self, areas: &[EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>]) {
        // Taken out while the rest of self is looked at
        let mut kept = core::mem::take(&mut self.rayon_data.areas_with_charges);
        kept.choose(areas.iter().filter_map(|area| Some((*area, self.existing_area(*area).ok()?.1))));
        self.rayon_data.areas_with_charges = kept;
    }

    fn for_each_fired_neuron_with_charge(
        &self,
        area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        mut read: impl FnMut(CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>, f32),
    ) -> Result<(), NeuronIoError> {
        let (_, number_neurons) = self.existing_area(area)?;
        let kept = &self.rayon_data.areas_with_charges;
        let start = kept.start_of(area, number_neurons).ok_or(NeuronIoError::ChargesNotKept)?;
        self.for_each_fired_neuron(area, |neuron| {
            let charge = kept.charges.charge(start + neuron.quant_to_usize());
            read(neuron, charge);
        })
    }
}

impl<FIQ: FeagiIndexQuantization, VIS: BurstEngineVisualizationSupport> CPURayonBurstEngine<FIQ, VIS> {
    /// Asks the allocator, as the table keeps what a removed area left in its place, and others may have its neurons now
    fn check_area_exists(&self, area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) -> Result<(), NeuronIoError> {
        let place = self.connectome_allocator.cortical_areas.get(area.quant_to_usize());
        place.and_then(Option::as_ref).map(|_| ()).ok_or(NeuronIoError::UnknownArea)
    }

    /// An area and how many neurons it has
    fn existing_area(
        &self,
        area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    ) -> Result<(&RayonTableCorticalElement<FIQ>, usize), NeuronIoError> {
        self.check_area_exists(area)?;
        let element = self
            .rayon_data
            .table_cortical
            .cortical_lookups
            .get(area)
            .ok_or(NeuronIoError::UnknownArea)?;
        Ok((element, number_neurons(element)?))
    }
}

impl<FIQ: FeagiIndexQuantization> RayonConnectome<FIQ> {
    fn add_neuron_input(
        &mut self,
        area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        input: &[NeuronSignal<FIQ>],
    ) -> Result<(), NeuronIoError> {
        let element = self.table_cortical.cortical_lookups.get(area).ok_or(NeuronIoError::UnknownArea)?;
        let number_neurons = number_neurons(element)?;
        if input.iter().any(|signal| signal.neuron.quant_to_usize() >= number_neurons) {
            return Err(NeuronIoError::UnknownNeuron);
        }
        with_neuron_model!(
            element.neuron_model_quant_identifier,
            NM => self.add_checked_neuron_input::<NM>(area, input),
            _ => return Err(NeuronIoError::UnsupportedNeuronModel)
        );
        Ok(())
    }

    /// Does to a neuron what [`Self::burst_phase_6_synapse_consolidation`] did at the end of the last burst, for
    /// input that came since. Only one case differs from adding up all input first: a neuron that keeps its charge and
    /// gets more negative input from one side than positive from the other
    fn add_checked_neuron_input<NM>(&mut self, area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, input: &[NeuronSignal<FIQ>])
    where
        NM: RayonNeuronModel,
        CPUParallelNeuronDynamics<FIQ, NM::QuantKind>: NeuronCPUParallelDynamics<FIQ, NM>,
    {
        let element = self.table_cortical.cortical_lookups.get(area).expect("checked by the caller");
        let engine_start = element.engine_neuron_start.quant_to_usize();
        let model_start = element.model_neuron_quant_start.quant_to_usize();
        let cortical = NM::cortical_data(&self.cortical_model_data)
            .get(element.model_cortical_quant_start)
            .unwrap();
        let takes_negative =
            <CPUParallelNeuronDynamics<FIQ, NM::QuantKind> as NeuronCPUParallelDynamics<FIQ, NM>>::is_lowered_by_negative_input(&cortical.properties);

        for signal in input.iter().filter(|signal| signal.potential != 0.0) {
            let local = signal.neuron.quant_to_usize();
            // Stays on if a synapse set it, as phase 6 decides it anew after the burst
            let flags = self
                .phase_2_neuron_dynamics
                .neuron_flags
                .get_mut(EngineNeuronIndex::quant_from_usize_unchecked(engine_start + local))
                .unwrap();
            flags.set_scratch_is_getting_incoming_fire(true);
            if signal.potential > 0.0 || takes_negative {
                let potentials = NM::collections_mut(self).potentials;
                let potential = potentials
                    .get_mut(NeuronModelNeuronQuantIndex::quant_from_usize_unchecked(model_start + local))
                    .unwrap();
                *potential += CorticalAreaNeuronPotential::new(NM::MembranePotentialQuant::from_quantization(signal.potential));
            }
        }
    }
}

impl<FIQ: FeagiIndexQuantization> RayonConnectome<FIQ> {
    fn force_neurons_to_fire(
        &mut self,
        area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        neurons: &[NeuronSignal<FIQ>],
    ) -> Result<(), NeuronIoError> {
        let element = self.table_cortical.cortical_lookups.get(area).ok_or(NeuronIoError::UnknownArea)?;
        let number_neurons = number_neurons(element)?;
        if neurons.iter().any(|signal| signal.neuron.quant_to_usize() >= number_neurons) {
            return Err(NeuronIoError::UnknownNeuron);
        }
        let engine_start = element.engine_neuron_start.quant_to_usize();
        let model_start = element.model_neuron_quant_start.quant_to_usize();
        with_neuron_model!(
            element.neuron_model_quant_identifier,
            NM => self.force_checked_neurons::<NM>(engine_start, model_start, neurons),
            _ => return Err(NeuronIoError::UnsupportedNeuronModel)
        );
        Ok(())
    }

    fn force_checked_neurons<NM: RayonNeuronModel>(&mut self, engine_start: usize, model_start: usize, neurons: &[NeuronSignal<FIQ>]) {
        for signal in neurons {
            let local = signal.neuron.quant_to_usize();
            let flags = self
                .phase_2_neuron_dynamics
                .neuron_flags
                .get_mut(EngineNeuronIndex::quant_from_usize_unchecked(engine_start + local))
                .unwrap();
            if flags.scratch_is_forced_to_fire() {
                continue;
            }
            flags.set_scratch_is_forced_to_fire(true);
            // What came through synapses is replaced too. Left on, the model would take the potential for input, and rest after it
            flags.set_scratch_is_getting_incoming_fire(false);
            let potentials = NM::collections_mut(self).potentials;
            *potentials
                .get_mut(NeuronModelNeuronQuantIndex::quant_from_usize_unchecked(model_start + local))
                .unwrap() = CorticalAreaNeuronPotential::new(NM::MembranePotentialQuant::from_quantization(signal.potential));
        }
    }
}

/// How many neurons an area has, if neurons of its model can be reached from outside
fn number_neurons<FIQ: FeagiIndexQuantization>(element: &RayonTableCorticalElement<FIQ>) -> Result<usize, NeuronIoError> {
    if matches!(element.neuron_model_quant_identifier, NMKind::MemoryFireHashing(_)) {
        return Err(NeuronIoError::UnsupportedNeuronModel);
    }
    let layout = element.neuron_layout_enum.as_voxel().ok_or(NeuronIoError::UnsupportedNeuronModel)?;
    Ok(layout.get_number_neurons_to_allocate_for().quant_to_usize())
}
