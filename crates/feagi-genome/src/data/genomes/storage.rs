use crate::basis::brain_region::{BrainRegionAncestryID, BrainRegionID};
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::data::containers::brain_region::{BrainRegionContainer, BrainRegionHierarchyContextInner, BrainRegionHierarchyContextRoot};
use crate::data::containers::cortical_area::CorticalAreaContainer;
use crate::data::containers::{ContainerWithContext, GenomeObjectCoordinate2D, GenomeObjectCoordinate3D, GenomeObjectMetadata, GenomeObjectPositioning};
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use sealed::{GenesisDensityGeneratorOnly, GenesisDensityStorageOrGenerator};
use std::collections::HashMap;
use feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutOf;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::quant_standard_32_bit::NMFeagiSimpleQuantStandard32Bit;
use crate::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNGSTD;
use crate::basis::cortical_area::{CorticalSubType, CorticalSubTypeLayoutDefault, CorticalSubTypeNM, CorticalTypedSpawningRequest};
use crate::basis::cortical_area::cortical_identifiers::inner::CorticalIdentifierInnerEncoder;
use crate::basis::cortical_area::foundation::power::CSTFoundationPower;
use crate::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{ConnectivityRuleContainerEnum, ConnectivityRuleIdentifier};
// TODO naming disagreements with team, settle this asap!

//region External Types

/// A storage genome that cannot store per element data. Light on memory but cannot hold trained
/// data
pub type GenomeStorageLite<FIQ: FeagiIndexQuantization> = GenomeStorage<FIQ, GenesisDensityGeneratorOnly>;

/// A storage genome that has the ability to hold per element data. Can hold trained data but is
/// not forced to.
pub type GenomeStorageFull<FIQ: FeagiIndexQuantization> = GenomeStorage<FIQ, GenesisDensityStorageOrGenerator>;

/// Enum covering either Lite or Full Storage Genome
pub enum GenomeStorageLiteOrFull<FIQ: FeagiIndexQuantization> {
    Lite(GenomeStorageLite<FIQ>),
    Full(GenomeStorageFull<FIQ>)
}

//endregion

/// A genome that is meant to be exported and saved, and importable again. It prioritizes size over
/// speed.
pub struct GenomeStorage<FIQ: FeagiIndexQuantization, Density: sealed::GenesisDensity> {
    pub(crate) target_frequency: TargetFrequency,
    pub(crate) root_brain_region: ContainerWithContext<BrainRegionContainer<BrainRegionHierarchyContextRoot>, ()>,
    pub(crate) inner_brain_regions: HashMap<BrainRegionID, ContainerWithContext<BrainRegionContainer<BrainRegionHierarchyContextInner>, ()>>,
    pub(crate) cortical_areas: HashMap<CorticalIdentifier, ContainerWithContext<CorticalAreaContainer<FIQ, Density::NeurogenesisTag<FIQ>>, ()>>,
    pub(crate) connectivity_rules: HashMap<ConnectivityRuleIdentifier, (ConnectivityRuleContainerEnum<FIQ>, ())>
}

impl<FIQ: FeagiIndexQuantization, Density: sealed::GenesisDensity> GenomeStorage<FIQ, Density> {

    pub fn new_void_genome_now( // TODO maybe dont expose this public, have essentials instead exposed
        root_region_metadata: GenomeObjectMetadata,
        starting_freq: TargetFrequency) -> Self {

        let root_id = BrainRegionID::new_now();
        let ancestry_id = root_id.clone().into();

        let root = BrainRegionContainer::new_root(
            ancestry_id,
            root_region_metadata,
            root_id
        );

        let mut connectivity_rules = HashMap::new();
        Self::init_and_enforce_connectivity_rules(&mut connectivity_rules);

        Self {
            target_frequency: starting_freq,
            root_brain_region: ContainerWithContext::new(root, ()),
            inner_brain_regions: HashMap::new(),
            cortical_areas: HashMap::new(),
            connectivity_rules
        }

    }

    // TODO move to factory
    fn add_brain_region_to_building_genome(&mut self, parent_region: BrainRegionID, metadata: GenomeObjectMetadata, positioning: GenomeObjectPositioning, ancestor_id: Option<BrainRegionAncestryID>) -> BrainRegionID {

        // TODO some filtering

        let id = BrainRegionID::new_now();
        let ancestor_id =  ancestor_id.unwrap_or(id.clone().into());

        let container = BrainRegionContainer::new_inner(
            ancestor_id,
            metadata,
            positioning,
            parent_region
        );
        let container_with_context = ContainerWithContext::new(container, ());

        self.inner_brain_regions.insert(id.clone(), container_with_context);
        id
    }

    fn init_and_enforce_connectivity_rules(rules: &mut HashMap<ConnectivityRuleIdentifier, (ConnectivityRuleContainerEnum<FIQ>, ())>) {
        crate::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::add_innate_connectivity_rules(
            |(rule, container)| {
                if !rules.contains_key(&rule) {
                    rules.insert(rule, (container, ()));
                } // Right now the only other field are flags TODO we may want to enforce certain flags
            }
        )
    }
}

impl<FIQ: FeagiIndexQuantization> GenomeStorage<FIQ, GenesisDensityGeneratorOnly> {

    // TODO move to factory
    fn add_default_cortical_area_to_building_genome<CST: CorticalSubType, NM: CorticalSubTypeNM<CST>>(
        &mut self,
        cortical_id_params: <CST::InnerCorticalIDEncoder as CorticalIdentifierInnerEncoder>::ContainedData,
        metadata: GenomeObjectMetadata,
        pos: GenomeObjectPositioning,
        parent_region: BrainRegionID
    ) -> CorticalIdentifier
    where
        CST::NeuronLayoutDefault<FIQ>: CorticalSubTypeLayoutDefault<FIQ, NeuronLayout = NeuronLayoutOf<FIQ, NM>>,
    {
        let request = CST::new_default_spawning_request_for::<FIQ, NM>(cortical_id_params);
        self.add_cortical_area_to_building_genome(request, metadata, pos, parent_region)
    }

    // TODO move to factory
    fn add_cortical_area_to_building_genome(
        &mut self,
        request: CorticalTypedSpawningRequest<FIQ>,
        metadata: GenomeObjectMetadata,
        pos: GenomeObjectPositioning,
        parent_region: BrainRegionID
    ) -> CorticalIdentifier {

        let cortical_id = request.roll_valid_cortical_identifier(&CorticalIDInnerRNGSTD).unwrap();
        let neurogenesis = request.copy_neurogenesis_as_generator();

        let container = ContainerWithContext::new(
            CorticalAreaContainer::new(
                metadata,
                pos,
                parent_region,
                neurogenesis
            ),
            ()
        );
        self.cortical_areas.insert(
            cortical_id.clone(), container
        );
        cortical_id
    }

    pub fn new_essentials_genome_now(
        starting_freq: TargetFrequency
    ) -> Self {

        let root_metadata = GenomeObjectMetadata {
            name: "The Essentials Genome 2".to_string(),
            description: "https://www.youtube.com/watch?v=wAGcb4IuVVw".to_string(),
        };

        let mut building = Self::new_void_genome_now(root_metadata, starting_freq);
        let root_id = building.get_root_brain_region_id().clone();

        let region_essentials = building.add_brain_region_to_building_genome(
            root_id.clone(),
            GenomeObjectMetadata {
                name: "Essentials Region".to_string(),
                description: "".to_string(),
            },
            Default::default(), // TODO position?
            None
        );

        building.add_default_cortical_area_to_building_genome::<CSTFoundationPower, NMExclusivePowerQuantFloat32>(
            (),
            GenomeObjectMetadata {
                name: "Power".to_string(),
                description: "Power every burst".to_string()
            },
            Default::default(), // TODO position?
            root_id
        );

        building.add_default_cortical_area_to_building_genome::<CSTProcessingInterconnect, NMFeagiSimpleQuantStandard32Bit>(
            (),
            GenomeObjectMetadata {
                name: "Cortical Area A".to_string(),
                description: "Apples".to_string()
            },
            GenomeObjectPositioning {
                position_2d: GenomeObjectCoordinate2D::new_from_array_const([10, 10]),
                position_3d: GenomeObjectCoordinate3D::new_from_array_const([20,0, 20]),
            },
            region_essentials
        );

        building.add_default_cortical_area_to_building_genome::<CSTProcessingInterconnect, NMFeagiSimpleQuantStandard32Bit>(
            (),
            GenomeObjectMetadata {
                name: "Cortical Area B".to_string(),
                description: "Bannana".to_string()
            },
            GenomeObjectPositioning {
                position_2d: GenomeObjectCoordinate2D::new_from_array_const([-10, 10]),
                position_3d: GenomeObjectCoordinate3D::new_from_array_const([-20,0, 20]),
            },
            region_essentials
        );

        building
    }

}

impl<FIQ: FeagiIndexQuantization, Density: sealed::GenesisDensity> GenomeStorage<FIQ, Density> {
    pub fn get_root_brain_region(&self) -> &ContainerWithContext<BrainRegionContainer<BrainRegionHierarchyContextRoot>, ()> {
        &self.root_brain_region
    }

    pub fn get_inner_brain_regions(&self) -> &HashMap<BrainRegionID, ContainerWithContext<BrainRegionContainer<BrainRegionHierarchyContextInner>, ()>> {
        &self.inner_brain_regions
    }

    pub fn get_cortical_areas(&self) -> &HashMap<CorticalIdentifier, ContainerWithContext<CorticalAreaContainer<FIQ, Density::NeurogenesisTag<FIQ>>, ()>> {
        &self.cortical_areas
    }

    pub fn get_connectivity_rules(&self) -> &HashMap<ConnectivityRuleIdentifier, (ConnectivityRuleContainerEnum<FIQ>, ())> {
        &self.connectivity_rules
    }

    //region Defined

    /// Returns the ID of the root brain region
    pub fn get_root_brain_region_id(&self) -> &BrainRegionID {
        &self.root_brain_region.base_data.hierarchy.root_id
    }

    /// Returns None if the brain region is not found at all. Returns true if the id is of the
    /// root, otherwise returns false
    pub fn is_root_region_id(&self, region_id: &BrainRegionID) -> Option<bool> {
        if self.root_brain_region.base_data.get_root_id() == region_id {
            Some(true)
        } else if self.inner_brain_regions.contains_key(region_id) {
            Some(false)
        } else {
            None
        }
    }

    /// Returns the brain region ref for an inner region by id
    pub fn get_inner_brain_region(
        &self,
        region_id: &BrainRegionID,
    ) -> Option<&ContainerWithContext<BrainRegionContainer<BrainRegionHierarchyContextInner>, ()>> {
        self.inner_brain_regions.get(region_id)
    }

    // TODO redudant by is_root_region_id
    /// Returns true if the given brain region ID is contained by the genome (root or inner)
    pub fn contains_brain_region_id(&self, region_id: &BrainRegionID) -> bool {
        if self.root_brain_region.base_data.get_root_id() == region_id {
            true
        } else {
            self.inner_brain_regions.contains_key(region_id)
        }
    }

    /// Returns the number of brain regions, which is the number of inner regions plus the 1 root region
    pub fn total_brain_region_count(&self) -> usize { // Not quantized
        1 + self.inner_brain_regions.len()
    }

    /// Gets the cortical area by identifier if it exists
    pub fn get_cortical_area(
        &self,
        cortical_identifier: &CorticalIdentifier,
    ) -> Option<&ContainerWithContext<CorticalAreaContainer<FIQ, Density::NeurogenesisTag<FIQ>>, ()>> {
        self.cortical_areas.get(cortical_identifier)
    }

    /// Returns true if the given cortical identifier has a cortical area
    pub fn contains_cortical_area_id(&self, cortical_identifier: &CorticalIdentifier) -> bool {
        self.cortical_areas.contains_key(cortical_identifier)
    }

    //endregion
}



// TODO this seems redudant?
pub(crate) mod sealed {
    use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::{NMNeurogenesisGeneratorTag, NMNeurogenesisStorageOrGeneratorTag};
    use feagi_connectome::connectome_basis::neuron_models::neuron_models::NMNeurogenesisTagType;
    use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;

    /// Defines the forms of neurogenesis allowed, as the tag selecting them
    pub trait GenesisDensity {
        type NeurogenesisTag<FIQ: FeagiIndexQuantization>: NMNeurogenesisTagType<FIQ>;
    }
    
    /// Allows the use of storage or generator types (storage being a full replica but very large in memory)
    pub struct GenesisDensityStorageOrGenerator;
    
    impl GenesisDensity for GenesisDensityStorageOrGenerator {
        type NeurogenesisTag<FIQ: FeagiIndexQuantization> = NMNeurogenesisStorageOrGeneratorTag<FIQ>;
    }

    /// Allows only the use of generator representations, which recreates data from parameters but
    /// is less memory intensive
    pub struct GenesisDensityGeneratorOnly;

    impl GenesisDensity for GenesisDensityGeneratorOnly {
        type NeurogenesisTag<FIQ: FeagiIndexQuantization> = NMNeurogenesisGeneratorTag<FIQ>;
    }
}

