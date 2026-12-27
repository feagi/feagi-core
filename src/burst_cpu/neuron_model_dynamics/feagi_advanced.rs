use crate::burst_cpu::neuron_model_dynamics::{add_signals, CPUParallelNeuronDynamics, NeuronCPUAreaState, NeuronCPUParallelDynamics};
use crate::burst_cpu::shared_structs::NeuronRandom;
use crate::burst_cpu::modulator_dynamics::ModulatorList;
use crate::burst_basis::neuron_io::NeuronSignal;
use crate::connectome_basis::neuron_layout::NeuronLayoutOf;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::spike_train::SpikeTrain;
use crate::connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::NMFeagiAdvancedQuantKind;
use crate::connectome_basis::neuron_models::neuron_models::feagi_advanced::NMFeagiAdvancedTrait;
use crate::basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use crate::basis::BurstDelta;
use crate::connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::quant_standard_32_bit::NMFeagiAdvancedQuantStandard32Bit;

impl NeuronCPUAreaState for NMFeagiAdvancedQuantStandard32Bit {
    type AreaState = ();
}

impl<FIQ: FeagiIndexQuantization, NM: NeuronCPUAreaState> NeuronCPUParallelDynamics<FIQ, NM>
for CPUParallelNeuronDynamics<FIQ, NMFeagiAdvancedQuantKind> where NM: NMFeagiAdvancedTrait {
    fn rest_neuron(neuron_internal: &mut NM::NeuronDataInternal) {
        use crate::connectome_basis::neuron_models::neuron_models::feagi_advanced::wrapped::Period;
        neuron_internal.refractory_countdown = Period::QUANT_ZERO;
    }

    fn process_model_cortical_area_dynamics(
        layout_context: &NeuronLayoutOf<FIQ, NM>,
        _modulators: ModulatorList<'_, FIQ::CorticalAreaIndexCountQuant>,
        cortical_properties: &NM::CorticalDataProperties,
        cortical_internal: &mut NM::CorticalDataInternal,
        cortical_scratch: &mut NM::CorticalDataScratch,
        _area_state: &mut NM::AreaState,
    ) -> () {
        // Unused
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
        use crate::connectome_basis::neuron_models::neuron_models::feagi_advanced::wrapped::*;
        // TODO extremely simple port, redo later

        /*
        // A refractory neuron stays at rest, and any incoming charge is lost
        if neuron_internal.refractory_countdown > Period::QUANT_ZERO {
            neuron_internal.refractory_countdown -= Period::QUANT_ONE;
            *processing_buffer = CorticalAreaNeuronPotential::QUANT_ZERO;
            return false;
        }

        let firing_threshold =
            cortical_properties.firing_threshold + neuron_variance.firing_threshold_offset;
        if processing_buffer.deref() >= firing_threshold.deref() {
            neuron_internal.refractory_countdown = cortical_properties.refractory_period;
            return true;
        }

        // Only a neuron that did not fire keeps charge to leak
        let retained_fraction =
            CorticalAreaNeuronPotential::QUANT_ONE - cortical_properties.leak_coefficient;
        *processing_buffer *= retained_fraction;
        false
        
         */
        false
    }

    fn process_model_outside_signals(
        potentials: &mut [CorticalAreaNeuronPotential<NM::MembranePotentialQuant>],
        signals: &[NeuronSignal<FIQ>],
        _cortical_properties: &NM::CorticalDataProperties,
    ) {
        add_signals(potentials, signals);
    }
}
