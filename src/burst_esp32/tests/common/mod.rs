//! Builds a brain for the ESP32-S3 in tests that don't build it for another engine too

use super::on_computer::{S3ConnectomeFiller, S3FillingError};
use crate::burst_basis::connectome_reshaping::{
    ConnectomeReshapeResultantCorticalAreaAdd, ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use crate::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag;
use crate::connectome_basis::visualization::VisualizationStructureChangeCounter;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

type Area<FIQ> = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;

/// Hands over an area and says that it got number `index`, as `burst-cpu` would
pub fn add_area<FIQ: FeagiIndexQuantization>(
    filler: &mut S3ConnectomeFiller<FIQ>,
    index: usize,
    neurogenesis: &NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>,
) -> Result<Area<FIQ>, S3FillingError> {
    let add = ConnectomeReshapeStepCorticalAreaAdd {
        cortical_area_neurogenesis: neurogenesis.clone(),
    };
    let taken = filler.take(&add.into());
    let new_cortical_index = Area::<FIQ>::quant_from_usize_unchecked(index);
    let resultant = ConnectomeReshapeResultantCorticalAreaAdd {
        new_cortical_index,
        visualization_start_index: QuantizedUnsignedIntegerTrait::quant_from_usize_unchecked(0),
        visualization_change_counter: VisualizationStructureChangeCounter(0),
    };
    filler.answered(&resultant.into());
    taken.map(|_| new_cortical_index)
}

pub fn add_mapping<FIQ: FeagiIndexQuantization>(
    filler: &mut S3ConnectomeFiller<FIQ>,
    source_index: Area<FIQ>,
    destination_index: Area<FIQ>,
    synaptogenesis: SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>,
    delay: SynapticDelay,
) -> Result<(), S3FillingError> {
    let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
        source_index,
        destination_index,
        synaptogenesis,
        delay,
    };
    filler.take(&add.into())
}
