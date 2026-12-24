use crate::neuron_model_dynamics::{add_signals, CPUParallelNeuronDynamics, NeuronCPUAreaState, NeuronCPUParallelDynamics};
use crate::shared_structs::NeuronRandom;
use crate::modulator_dynamics::ModulatorList;
use burst_basis::neuron_io::NeuronSignal;
use connectome_basis::neuron_layout::NeuronLayoutOf;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::spike_train::SpikeTrain;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantKind;
use connectome_basis::neuron_models::neuron_models::exclusive_power::NMExclusivePowerTrait;
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use feagi_basis::BurstDelta;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_16::NMExclusivePowerQuantFloat16;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_bfloat_16::NMExclusivePowerQuantBFloat16;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_64::NMExclusivePowerQuantFloat64;

impl NeuronCPUAreaState for NMExclusivePowerQuantFloat16 {
    type AreaState = ();
}

impl NeuronCPUAreaState for NMExclusivePowerQuantBFloat16 {
    type AreaState = ();
}

impl NeuronCPUAreaState for NMExclusivePowerQuantFloat32 {
    type AreaState = ();
}

impl NeuronCPUAreaState for NMExclusivePowerQuantFloat64 {
    type AreaState = ();
}

impl<FIQ: FeagiIndexQuantization, NM: NeuronCPUAreaState> NeuronCPUParallelDynamics<FIQ, NM>
for CPUParallelNeuronDynamics<FIQ, NMExclusivePowerQuantKind> where NM: NMExclusivePowerTrait {
    fn rest_neuron(_neuron_internal: &mut NM::NeuronDataInternal) {
        // Its neurons carry nothing from burst to burst
    }

    fn process_model_cortical_area_dynamics(
        layout_context: &NeuronLayoutOf<FIQ, NM>,
        _modulators: ModulatorList<'_, FIQ::CorticalAreaIndexCountQuant>,
        cortical_properties: &NM::CorticalDataProperties,
        cortical_internal: &mut NM::CorticalDataInternal,
        cortical_scratch: &mut NM::CorticalDataScratch,
        _area_state: &mut NM::AreaState,
    ) -> () {
        // Nothing! This model has no cortical level execution!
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
        // Power type always fires. We don't care about anything else
        // TODO we should enforce ! md-psp for this, which means this enforcement needs to exist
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
