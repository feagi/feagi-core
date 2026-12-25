use super::{NeuronBlock, NeuronS3Dynamics, S3NeuronDynamics};
use crate::esp_32_s3::connectome::{S3NeuronModel, S3NeuronModelCollection, S3NeuronModelCollections};
use crate::esp_32_s3::memory_sizes::{add, S3MemorySizes, S3ModelMemorySizes, S3SizeError};
use crate::esp_32_s3::neuron_block::NeuronMask;
use crate::esp_32_s3::potential_loops::PotentialLoops;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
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
}

impl<FIQ: FeagiIndexQuantization> S3NeuronModel<FIQ> for NMExclusivePowerQuantFloat32 {
    type Dynamics = S3NeuronDynamics<FIQ, Self::QuantKind>;

    fn collection_mut(models: &mut S3NeuronModelCollections<FIQ>) -> &mut S3NeuronModelCollection<FIQ, Self> {
        &mut models.exclusive_power_float_32
    }

    fn is_supported(_properties: &Self::CorticalDataProperties) -> bool {
        true
    }

    fn changes_internal(_properties: &Self::CorticalDataProperties) -> bool {
        false
    }

    fn is_internal_needed(_internal: &Self::NeuronDataInternal) -> bool {
        false
    }

    fn is_variance_needed(_variance: &Self::NeuronDataVariance) -> bool {
        false
    }

    fn spike_train_bursts(_properties: &Self::CorticalDataProperties) -> usize {
        0
    }

    type AreaMemory = ();

    fn area_memory(_properties: &Self::CorticalDataProperties, _is_any_resting: bool, _has_own_values: bool) -> Result<(), S3SizeError> {
        Ok(())
    }

    fn add_area_memory(sizes: &mut S3MemorySizes, areas: u32, _neurons_per_area: u32, _each: &()) -> Result<(), S3SizeError> {
        add(&mut sizes.exclusive_power_float_32.cortical_areas, areas, 1)
    }

    fn model_sizes(sizes: &S3MemorySizes) -> S3ModelMemorySizes {
        sizes.exclusive_power_float_32
    }

    const SAVED_SETTINGS_BYTES: u32 = 0;
    const SAVED_INTERNAL_BYTES: u32 = 0;
}
