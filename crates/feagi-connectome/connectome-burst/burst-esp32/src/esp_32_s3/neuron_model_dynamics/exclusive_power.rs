use super::{add_signals, NeuronBlock, NeuronS3Dynamics, S3NeuronDynamics};
use crate::esp_32_s3::neuron_block::NeuronMask;
use crate::esp_32_s3::potential_loops::PotentialLoops;
use burst_basis::neuron_io::NeuronSignal;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantKind;
use connectome_basis::neuron_models::neuron_models::exclusive_power::NMExclusivePowerTrait;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_basis::neurons::CorticalAreaNeuronPotential;

impl<FIQ: FeagiIndexQuantization, NM: NMExclusivePowerTrait> NeuronS3Dynamics<FIQ, NM> for S3NeuronDynamics<FIQ, NMExclusivePowerQuantKind>
where
    NM::MembranePotentialQuant: PotentialLoops,
{
    type AreaValues = ();

    fn process_model_cortical_area_properties(_cortical_properties: &NM::CorticalDataProperties) {}

    fn process_model_block_dynamics(
        block: &mut NeuronBlock<'_, NM>,
        _got_input: NeuronMask,
        _cortical_properties: &NM::CorticalDataProperties,
        _area_values: &(),
    ) -> NeuronMask {
        // Power always fires, with or without input
        block.all()
    }

    fn process_model_block_inputs(
        potentials: &mut [CorticalAreaNeuronPotential<NM::MembranePotentialQuant>],
        sums: &mut [CorticalAreaNeuronPotential<NM::MembranePotentialQuant>],
        got_input: NeuronMask,
        _cortical_properties: &NM::CorticalDataProperties,
    ) {
        PotentialLoops::add_inputs(potentials, sums, got_input, true);
    }

    fn process_model_outside_signals(
        potentials: &mut [CorticalAreaNeuronPotential<NM::MembranePotentialQuant>],
        _sums: &mut [CorticalAreaNeuronPotential<NM::MembranePotentialQuant>],
        signals: &[NeuronSignal<FIQ>],
        _cortical_properties: &NM::CorticalDataProperties,
    ) {
        add_signals(potentials, signals);
    }
}
