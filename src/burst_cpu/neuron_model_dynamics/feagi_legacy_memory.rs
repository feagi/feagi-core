use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::lifecycle::MemoryNeuronDynamics;
use crate::basis::prelude::{QuantizedElementBase, QuantizedUnsignedIntegerTrait};
use crate::burst_cpu::neuron_model_dynamics::{add_signals, CPUParallelNeuronDynamics, NeuronCPUAreaState, NeuronCPUParallelDynamics};
use crate::burst_cpu::shared_structs::NeuronRandom;
use crate::burst_cpu::modulator_dynamics::{ModulatedStrength, ModulatorList, ModulatorSignal};
use crate::burst_basis::neuron_io::NeuronSignal;
use crate::connectome_basis::modulation::ModulatorKind;
use crate::connectome_basis::neuron_layout::NeuronLayoutOf;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::spike_train::SpikeTrain;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantKind;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::{wrapped, NMFeagiLegacyMemoryTrait};
use crate::basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use crate::basis::BurstDelta;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;

pub(in crate::burst_cpu) mod learned_link;
pub(in crate::burst_cpu) mod learned_links;
pub mod lifecycle;
pub mod pattern;
pub mod pattern_index;
pub(in crate::burst_cpu) mod record_pool;
pub mod replay;

/// What a memory area makes of its modulators in this burst
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MemoryModulation {
    /// Product of the formation factors, from 1. Limited to 0 to 1 when read
    formation: f32,
    /// Sum of the freeze signals
    freeze: f32,
}

impl MemoryModulation {
    /// Reads the signals in the order of the list, as that decides the last digit. Without any it changes nothing
    pub fn of(signals: impl Iterator<Item = ModulatorSignal>) -> Self {
        let mut modulation = Self { formation: 1.0, freeze: 0.0 };
        for ModulatorSignal { kind, signal } in signals {
            match kind {
                ModulatorKind::MemoryFormation => modulation.formation *= 1.0 + signal,
                ModulatorKind::MemoryFreeze => modulation.freeze += signal,
                _ => {}
            }
        }
        modulation
    }

    /// Closed: the area forms no new memory neurons. Known patterns still fire
    pub fn formation(&self) -> ModulatedStrength {
        ModulatedStrength::from_factor(self.formation.clamp(0.0, 1.0))
    }

    /// The area is a full snapshot: nothing is created, ages, expires or is promoted
    pub fn is_frozen(&self) -> bool {
        self.freeze > 0.0
    }
}

impl NeuronCPUAreaState for NMFeagiLegacyMemoryQuantStandard32Bit {
    type AreaState = ();
}

// Memory areas must run in EVERY burst, whatever input they get, like Power. A neuron whose pattern was seen fires without any input, its
// pending fires move by one per burst, and its area ages its neurons and moves its window. So this model can't be lazy (skipped until
// it gets input), once the engine can do that for others
impl<FIQ: FeagiIndexQuantization, NM: NeuronCPUAreaState> NeuronCPUParallelDynamics<FIQ, NM>
for CPUParallelNeuronDynamics<FIQ, NMFeagiLegacyMemoryQuantKind> where NM: NMFeagiLegacyMemoryTrait {
    fn rest_neuron(_neuron_internal: &mut NM::NeuronDataInternal) {
        // Never asked: a memory area is not put to rest, it forgets
    }

    fn process_model_cortical_area_dynamics(
        layout_context: &NeuronLayoutOf<FIQ, NM>,
        _modulators: ModulatorList<'_, FIQ::CorticalAreaIndexCountQuant>,
        cortical_properties: &NM::CorticalDataProperties,
        cortical_internal: &mut NM::CorticalDataInternal,
        cortical_scratch: &mut NM::CorticalDataScratch,
        _area_state: &mut NM::AreaState,
    ) -> () {
        // Unused. The work of a memory area is in the memory step of the engine (phase 1), which also needs the
        // neurons and the firing of other areas, none of which are given here
        ()
    }

    fn process_model_neuron_dynamics<'train>(
        processing_buffer: &mut CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
        burst_delta: &BurstDelta,
        layout_context: &NeuronLayoutOf<FIQ, NM>,
        neuron_linear_index: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
        cortical_properties: &NM::CorticalDataProperties,
        cortical_internal: &NM::CorticalDataInternal,
        cortical_scratch: &NM::CorticalDataScratch,
        _area_state: &NM::AreaState,
        neuron_internal: &mut NM::NeuronDataInternal,
        neuron_scratch: &mut NM::NeuronDataScratch,
        neuron_variance: &mut NM::NeuronDataVariance,
        _spike_train: impl FnOnce() -> SpikeTrain<'train>,
        _random: NeuronRandom,
    ) -> bool {
        let zero = CorticalAreaNeuronPotential::QUANT_ZERO;

        // A slot without a neuron. Whatever input a mapping gave it is lost
        if !neuron_internal.memory.is_in_use() {
            *processing_buffer = zero;
            return false;
        }

        // The neuron's pattern was seen two bursts ago (the memory step schedules this one burst ahead). Called in every burst of a
        // neuron in use, as it moves every pending fire one burst closer. Input of this burst adds to what it sends, and doesn't reach
        // the charge of recall, which stays as it is
        if neuron_internal.memory.take_due_fire() {
            *processing_buffer = cortical_properties.pattern_firing_potential + *processing_buffer;
            return true;
        }

        // Recall by learned connections. The previous engine only looked at neurons getting input, so without any the rest and the fire
        // count don't move either
        if *processing_buffer == zero {
            return false;
        }

        // Like `step_sparse_memory_associative_lif` of the previous engine, without excitability. The charge lives in the neuron, the
        // buffer is only this burst's input and is 0 after it, unless the neuron fires, and then it holds the charge it fired with
        let input = *processing_buffer;
        *processing_buffer = zero;
        let fire_limit = cortical_properties.consecutive_fire_limit;
        let has_fire_limit = !fire_limit.is_zero();

        // Resting. The input is lost, and the rest ends the streak if the fire limit was reached
        let rested = wrapped::Period::QUANT_ZERO;
        if neuron_internal.refractory_countdown > rested {
            neuron_internal.refractory_countdown -= wrapped::Period::QUANT_ONE;
            if neuron_internal.refractory_countdown <= rested && has_fire_limit && neuron_internal.consecutive_fires >= fire_limit {
                neuron_internal.consecutive_fires = NM::FireCount::QUANT_ZERO;
            }
            return false;
        }

        // No leak: the charge stays until the neuron fires
        let charge = neuron_internal.charge + input;
        let threshold_limit = cortical_properties.recall_threshold_limit;
        let is_within_window = charge >= cortical_properties.recall_threshold && (threshold_limit == zero || charge <= threshold_limit);
        if !is_within_window {
            neuron_internal.charge = charge;
            if has_fire_limit {
                neuron_internal.consecutive_fires = NM::FireCount::QUANT_ZERO;
            }
            return false;
        }

        // Fired the limit's number of times in a row already. It keeps its charge and waits for the streak to end
        if has_fire_limit && neuron_internal.consecutive_fires >= fire_limit {
            neuron_internal.consecutive_fires = NM::FireCount::QUANT_ZERO;
            neuron_internal.charge = charge;
            return false;
        }

        neuron_internal.charge = zero;
        // Without a limit the count goes on for as long as the neuron fires, so it stops at its highest number
        if neuron_internal.consecutive_fires < NM::FireCount::QUANT_MAX {
            neuron_internal.consecutive_fires += NM::FireCount::QUANT_ONE;
        }
        neuron_internal.refractory_countdown = cortical_properties.refractory_period;
        if has_fire_limit && neuron_internal.consecutive_fires >= fire_limit {
            neuron_internal.refractory_countdown += cortical_properties.snooze_period;
        }
        *processing_buffer = charge;
        true
    }

    fn process_model_outside_signals(
        potentials: &mut [CorticalAreaNeuronPotential<NM::MembranePotentialQuant>],
        signals: &[NeuronSignal<FIQ>],
        _cortical_properties: &NM::CorticalDataProperties,
    ) {
        add_signals(potentials, signals);
    }
}
