use crate::feagi_genome::basis::brain_region::BrainRegionID;
use crate::feagi_genome::basis::cortical_area::{CSTNeurogenesisTag, CorticalTypedEnum};
use crate::feagi_genome::basis::modulator::ModulatorID;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::{NMEnum, NMNeurogenesisTagType};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::basis::prelude::QuantizedDecimalTrait;
use crate::feagi_genome::data::containers::{GenomeObjectMetadata, GenomeObjectPositioning};
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::LeakRegulationSettings;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_basis::neuron_layout::CorticalLayoutContextEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use crate::feagi_io_units::UnitArea;
use crate::feagi_genome::data::containers::GenomeObjectCoordinate3D;

/// A cortical area as held by a genome. `NeurogenesisTag` selects what form of neurogenesis it
/// holds: the generator, the storage, or either
pub struct CorticalAreaContainer<FIQ, NeurogenesisTag>
where
    FIQ: FeagiIndexQuantization,
    NeurogenesisTag: NMNeurogenesisTagType<FIQ>,
{
    pub(in crate::feagi_genome) metadata: GenomeObjectMetadata,
    pub(in crate::feagi_genome) positioning: GenomeObjectPositioning,
    pub(in crate::feagi_genome) parent_region: BrainRegionID,
    pub(in crate::feagi_genome) neurogenesis: CorticalTypedEnum<CSTNeurogenesisTag<NeurogenesisTag>>,
    /// What a sensor or motor area is for. None for any other area
    pub(in crate::feagi_genome) unit_area: Option<UnitArea>,
    /// The modulators that act on it, in the order their effects are combined
    pub(in crate::feagi_genome) modulators: Vec<ModulatorID>,
    /// Whether visualizers draw it
    pub(in crate::feagi_genome) visible: bool,
    /// Free text of whoever made it, kept and given back. None for none
    pub(in crate::feagi_genome) sub_group: Option<String>,
    pub(in crate::feagi_genome) _p: core::marker::PhantomData<FIQ>,
}

impl<FIQ, NeurogenesisTag> CorticalAreaContainer<FIQ, NeurogenesisTag>
where
    FIQ: FeagiIndexQuantization,
    NeurogenesisTag: NMNeurogenesisTagType<FIQ>,
{
    pub fn new(
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        parent_id: BrainRegionID,
        neurogenesis: CorticalTypedEnum<CSTNeurogenesisTag<NeurogenesisTag>>,
        unit_area: Option<UnitArea>,
        modulators: Vec<ModulatorID>,
    ) -> Self {
        Self {
            metadata,
            positioning,
            parent_region: parent_id,
            neurogenesis,
            unit_area,
            modulators,
            visible: true,
            sub_group: None,
            _p: Default::default()
        }
    }

    /// What this area is for, if it is an area of a sensor or motor unit
    pub fn get_unit_area(&self) -> Option<UnitArea> {
        self.unit_area
    }

    /// The leak besides the leak share of the neuron model, if the area has one
    pub fn get_leak(&self) -> Option<LeakRegulationSettings<NMFeagiLegacyQuantStandard32Bit>> {
        let properties = self.neurogenesis.copy_neurogenesis_as_generator::<FIQ>().copy_editable_cortical_properties();
        let NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties)) = properties else { return None };
        let constant_leak = properties.cortical_properties.constant_leak.quant_to_f32();
        let homeostat = properties.cortical_properties.homeostat;
        (constant_leak != 0.0 || homeostat.is_some()).then_some(LeakRegulationSettings { constant_leak, homeostat })
    }

    /// The twin that replays what a memory area saw here: same settings and layout, named `<name>_twin`, a quarter width to the right.
    /// None for an area without voxels.
    pub(in crate::feagi_genome) fn new_replay_twin(
        &self,
        root_region: BrainRegionID,
        memory_region: BrainRegionID,
    ) -> Option<CorticalAreaContainer<FIQ, NMNeurogenesisGeneratorTag<FIQ>>> {
        let CorticalLayoutContextEnum::Voxel(dimensions) = self.neurogenesis.get_layout_cortical_context::<FIQ>() else { return None };
        let width = dimensions.as_slice()[0].quant_to_usize() as i64;
        let [x, y, z] = self.positioning.position_3d.as_slice() else { return None };
        let mut positioning = self.positioning;
        positioning.position_3d = GenomeObjectCoordinate3D::new_from_array([x.saturating_add(width + (width + 3) / 4), *y, *z]);
        Some(CorticalAreaContainer::new(
            GenomeObjectMetadata::new(format!("{}_twin", self.metadata.name.replace(' ', "_")), String::new()),
            positioning,
            if self.parent_region == root_region { memory_region } else { self.parent_region },
            self.neurogenesis.copy_neurogenesis_as_generator::<FIQ>(),
            None,
            Vec::new(),
        ))
    }

    /// Whether visualizers draw it
    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Its sub group, if it has one
    pub fn get_sub_group(&self) -> Option<&str> {
        self.sub_group.as_deref()
    }

    /// The modulators that act on it, in the order their effects are combined
    pub fn get_modulators(&self) -> &[ModulatorID] {
        &self.modulators
    }
}

impl<FIQ, NeurogenesisTag> core::fmt::Debug for CorticalAreaContainer<FIQ, NeurogenesisTag>
where
    FIQ: FeagiIndexQuantization,
    NeurogenesisTag: NMNeurogenesisTagType<FIQ>,
    CorticalTypedEnum<CSTNeurogenesisTag<NeurogenesisTag>>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CorticalAreaContainer")
            .field("metadata", &self.metadata)
            .field("positioning", &self.positioning)
            .field("parent_region", &self.parent_region)
            .field("neurogenesis", &self.neurogenesis)
            .field("unit_area", &self.unit_area)
            .field("modulators", &self.modulators)
            .field("visible", &self.visible)
            .field("sub_group", &self.sub_group)
            .finish()
    }
}
