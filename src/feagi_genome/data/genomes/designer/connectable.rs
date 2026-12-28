//! Which areas of units can be connected, for whoever connects bodies and for the plan of a registration

use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutParameters;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::{NMNeurogenesisGeneratorTag, NMNeurogenesisStorageOrGeneratorTag};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_genome::basis::cortical_unit::{AreaCoding, CorticalUnitSpawnRequest, Frames, Unit, UnitArea};
use crate::feagi_genome::data::containers::cortical_area::CorticalAreaContainer;
use crate::feagi_io_units::CoderRule;

/// An on/off area doesn't say whether changes were asked for, so only the request can
pub(in crate::feagi_genome) fn asks_changes_of_on_off(request: &CorticalUnitSpawnRequest) -> bool {
    request.unit().definition().coder == CoderRule::Boolean && request.frames() == Frames::Incremental
}

/// If an area that is there can be connected
pub(in crate::feagi_genome) fn can_be_connected<FIQ: FeagiIndexQuantization>(
    container: &CorticalAreaContainer<FIQ, NMNeurogenesisGeneratorTag<FIQ>>,
) -> bool {
    container.get_unit_area().is_some_and(|unit_area| is_supported(&unit_area)) && size_and_layout(container).is_ok()
}

/// Not connected yet: pictures and grids that say what changed since the last frame, which has to be added up, and text
/// that the brain gives. A sensor's percentages may be changes: the newest frame replaces the one before, and nothing is added up
pub(in crate::feagi_genome) fn is_supported(unit_area: &UnitArea) -> bool {
    match (unit_area.unit(), unit_area.coding()) {
        (_, AreaCoding::Boolean) => true,
        (Unit::Sensor(_), AreaCoding::Percentage { .. }) => true,
        (Unit::Sensor(sensor), AreaCoding::Picture { frames } | AreaCoding::Grid { frames }) => {
            let coder = sensor.definition().coder;
            frames == Frames::Absolute && matches!(coder, CoderRule::Picture | CoderRule::Grid | CoderRule::Text | CoderRule::Spectrum | CoderRule::Midi)
        }
        (Unit::Motor(_), AreaCoding::Percentage { .. }) => true,
        (Unit::Motor(motor), AreaCoding::Picture { frames } | AreaCoding::Grid { frames }) => {
            let coder = motor.definition().coder;
            frames == Frames::Absolute && matches!(coder, CoderRule::Picture | CoderRule::Grid | CoderRule::Spectrum | CoderRule::Midi)
        }
        (Unit::Motor(_), AreaCoding::Pose { frames, .. }) => frames == Frames::Absolute,
        _ => false,
    }
}

/// Why an area can't be stimulated. Follows the name of the area in a sentence
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(in crate::feagi_genome) enum NotStimulated {
    #[error("does not exist")]
    Missing,
    #[error("is a memory area, which can't be stimulated")]
    Memory,
    #[error("is Power, which can't be stimulated, as it fires in every burst")]
    Power,
    #[error("is of a kind that can't be stimulated yet")]
    NotSupportedYet,
}

/// An error if input from outside can't reach the neurons, or voxels have several of them
pub(in crate::feagi_genome) fn size_and_layout<FIQ: FeagiIndexQuantization>(
    container: &CorticalAreaContainer<FIQ, NMNeurogenesisGeneratorTag<FIQ>>,
) -> Result<([u32; 3], NeuronLayoutVoxel<FIQ>), NotStimulated> {
    let neurogenesis: NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> = container
        .neurogenesis
        .copy_neurogenesis_as_generator::<FIQ>()
        .into_storage_or_generator::<FIQ>()
        .into();
    let generator = match neurogenesis {
        NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(generator))) => generator,
        NMEnum::ExclusivePower(_) => return Err(NotStimulated::Power),
        NMEnum::FeagiLegacyMemory(_) => return Err(NotStimulated::Memory),
        _ => return Err(NotStimulated::NotSupportedYet),
    };
    let layout = generator.neuron_layout;
    let [x, y, z, density] = layout.get_cortical_layout_context().as_slice().map(|side| side.quant_to_usize() as u32);
    if density == 1 {
        Ok(([x, y, z], layout))
    } else {
        Err(NotStimulated::NotSupportedYet)
    }
}
