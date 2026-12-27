//! Gives a plastic axon bundle new plasticity settings in place; weights, traces, freeze and lists stay. Checked by `bundle_plasticity_tests`.

use crate::burst_cpu::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::connectome::{RayonConnectome, RayonSynapseModel};
use crate::burst_cpu::parallel_burst_engines::rayon_engine::mapping_allocator::number_neurons;
use crate::burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeResultantAxonBundlePlasticityReplace, ConnectomeReshapeStep,
    ConnectomeReshapeStepAxonBundlePlasticityReplace, ConnectomeReshapeStepHandler,
};
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    plastic_generator_parameters, SMV2VPlasticDataAxonBundleProperties, SMV2VPlasticQuantDefinition, SMV2VPlasticQuantEnum,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VDefinition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::EngineAxonBundleIndex;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepAxonBundlePlasticityReplace<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_reshape(
        &mut self,
        step: ConnectomeReshapeStepAxonBundlePlasticityReplace<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeReshapeStepAxonBundlePlasticityReplace<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {
        match step.properties {
            SMV2VPlasticQuantEnum::Float32(properties) => self.replace_plasticity(step.bundle, properties, data),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> RayonConnectomeAllocator<FIQ> {
    /// Every check comes before the first change, so an error that isn't corruption changed nothing
    fn replace_plasticity(
        &mut self,
        bundle: EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>,
        properties: SMV2VPlasticDataAxonBundleProperties,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<ConnectomeReshapeResultantAxonBundlePlasticityReplace, ConnectomeReshapeError<FIQ>> {
        let missing = || ConnectomeReshapeError::PlasticityReplaceBundleMissing(bundle);
        if self.axon_bundles.get(bundle.quant_to_usize()).and_then(Option::as_ref).is_none() {
            return Err(missing());
        }
        let table = data.table_axon_bundle.axon_bundle_lookups.get(bundle).ok_or_else(missing)?;
        match table.synapse_model_quant_identifier {
            SMV2VDefinition::Plastic(SMV2VPlasticQuantDefinition::Float32(_)) => {}
            SMV2VDefinition::Multiplier(_) => return Err(ConnectomeReshapeError::PlasticityReplaceBundleNotPlastic(bundle)),
        }
        let (source, destination, model_slot) = (
            table.source_cortical_index,
            table.destination_cortical_index,
            table.model_axon_bundle_quant_start,
        );
        if data.axon_bundle_model_data.voxel_plastic_float_32.get(model_slot).is_none() {
            return Err(ConnectomeReshapeError::UnknownFailure);
        }

        // Makes the scratch anew, and refuses a start weight or a rule the model can't learn with
        let parameters = plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(properties)
            .map_err(|error| ConnectomeReshapeError::PlasticityReplaceInvalidSettings(bundle, error))?;

        // A longer window needs longer spike trains at both ends, which the limit has to hold
        let bursts = <SMV2VPlasticFloat32Definition as RayonSynapseModel>::spike_train_bursts(&parameters.axon_bundle_properties);
        let ends = [source, destination];
        let grows = ends.iter().any(|end| data.firing.spike_train_bursts(end) < bursts);
        if grows {
            self.add_spike_train_bytes(data.estimate_held(), &ends, bursts, data)?
                .check::<FIQ>(self.most_bytes())?;
        }
        let neurons = [
            number_neurons(self.area_details(&source)?),
            number_neurons(self.area_details(&destination)?),
        ];

        // Nothing below can fail unless the connectome is already corrupted
        let element = data
            .axon_bundle_model_data
            .voxel_plastic_float_32
            .get_mut(model_slot)
            .ok_or(ConnectomeReshapeError::UnknownFailure)?;
        element.properties = parameters.axon_bundle_properties;
        element.engine_state = Default::default();
        if grows {
            data.firing.keep_spike_trains(source, neurons[0], bursts);
            data.firing.keep_spike_trains(destination, neurons[1], bursts);
        }
        Ok(ConnectomeReshapeResultantAxonBundlePlasticityReplace)
    }
}
