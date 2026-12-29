use crate::feagi_genome::basis::brain_region::{BrainRegionAncestryID, BrainRegionID};
use crate::feagi_genome::basis::brain_region_ports::RegionPorts;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNGSTD;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::inner::CorticalIdentifierInnerEncoder;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierParseError};
use crate::feagi_genome::basis::cortical_area::foundation::power::CSTFoundationPower;
use crate::feagi_genome::basis::cortical_area::motor::unit_area::CSTMotorUnitArea;
use crate::feagi_genome::basis::cortical_area::sensor::unit_area::CSTSensorUnitArea;
use crate::feagi_genome::basis::cortical_area::processing::memory::{prepare_new_memory_area, CSTProcessingMemory, MemoryAreaProblem};
use crate::feagi_genome::basis::cortical_area::{
    CSTNeurogenesisTag, CorticalAllowedRegions, CorticalSubType, CorticalSubTypeLayoutDefault, CorticalTypedEnum, CorticalTypedSpawningRequest, CorticalTypedStorageOrGenerator,
};
use crate::feagi_genome::basis::cortical_unit::{new_area, AreaCoding, CorticalUnitSpawnRequest, CorticalUnitSpawnResponse, RequestError, Unit, UnitArea, UnitAreaRole, MAX_AREAS};
use crate::feagi_genome::basis::cortical_mapping::learned_mapping::{CorticalMappingLearnedMapping, CorticalMappingLearnedMappingIdentifier};
use crate::feagi_genome::basis::cortical_mapping::memory_input::{CorticalMappingMemoryInput, CorticalMappingMemoryInputIdentifier};
use crate::feagi_genome::basis::cortical_area::processing::modulator_driver::CSTProcessingModulatorDriver;
use crate::feagi_genome::basis::modulator::ModulatorID;
use crate::feagi_genome::data::containers::modulator::{acts_on_mappings, check_modulator_list, ModulatorContainer, ModulatorListError};
use core::num::NonZeroU32;
use crate::feagi_connectome::connectome_basis::modulation::{ModulatorKind, ModulatorSettings};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::{feagi_legacy, feagi_legacy_memory};
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{plastic_generator_parameters, SMV2VPlasticDataAxonBundleProperties, SMV2VPlasticPropertiesError};
use crate::feagi_connectome::connectome_basis::neuron_layout::CorticalLayoutContextEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::replay::MOST_REPLAY_TWINS;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{
    add_innate_connectivity_rules, ConnectivityRuleMapperUserDefined, ConnectivityRuleMappingContainerEnum,
};
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{ConnectivityRuleIdentifier, UserDefinedConnectivityRuleID};
use crate::feagi_genome::data::containers::brain_region::{
    BrainRegionContainer, BrainRegionContainerUniversal, BrainRegionHierarchyContextInner, BrainRegionHierarchyContextRoot,
};
use crate::feagi_genome::data::containers::cortical_area::CorticalAreaContainer;
use crate::feagi_genome::data::containers::{GenomeObjectCoordinate3D, GenomeObjectMetadata, GenomeObjectPositioning};
use crate::feagi_genome::data::genomes::storage::sealed::{GenesisDensity, GenesisDensityGeneratorOnly, GenesisDensityStorageOrGenerator};
use crate::feagi_genome::data::genomes::port_refresh::{self, AreaToRefresh, RegionToRefresh};
use crate::feagi_genome::data::genomes::storage::GenomeStorage;
use crate::basis::collections::spatial::integer_signed::SignedIntegerSpatial;
use crate::basis::target_frequency::TargetFrequency;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::{NMCorticalPropertiesTag, NMNeurogenesisStorageOrGeneratorTag};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::collections::{HashMap, HashSet};
use crate::basis::voxels::CorticalAreaVoxelCoordinates;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::single_voxel_map::{ConnectivityRuleMapperSingleVoxelMap, ConnectivityRuleSingleVoxelMapParameters};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::{LeakRegulationError, LeakRegulationSettings};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::basis::prelude::QuantizedDecimalTrait;
use crate::basis::neurons::CorticalAreaNeuronPotential;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag;
use crate::feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::{CorticalMappingVoxelToVoxelIdentifier, MappingEntryID};
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::container::{CorticalMappingEntryContainer, CorticalMappingVoxelToVoxelContainer};

/// This struct builds genomes. Useful for defining standard launch genomes in code
/// or as an endpoint for a genome migration tool. Start here
#[derive(Debug)]
pub struct GenomeBuilder<FIQ: FeagiIndexQuantization> {
    initial_burst_frequency: TargetFrequency,
    root_region: BrainRegionContainer<BrainRegionHierarchyContextRoot>,
    inner_regions: HashMap<BrainRegionID, BrainRegionContainer<BrainRegionHierarchyContextInner>>,
    cortical_areas: HashMap<CorticalIdentifier, CorticalAreaContainer<FIQ, NMNeurogenesisStorageOrGeneratorTag<FIQ>>>,
    /// The unit, area, group and coding of every area that has the facts of a unit area
    taken_places: HashSet<(Unit, u8, u16, AreaCoding)>,
    connectivity_rules: HashMap<ConnectivityRuleIdentifier, ConnectivityRuleMappingContainerEnum<FIQ>>,
    mappings_voxel_to_voxel: HashMap<CorticalMappingVoxelToVoxelIdentifier, CorticalMappingVoxelToVoxelContainer<FIQ, SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>>,
    memory_inputs: HashMap<CorticalMappingMemoryInputIdentifier, CorticalMappingMemoryInput>,
    learned_mappings: HashMap<CorticalMappingLearnedMappingIdentifier, CorticalMappingLearnedMapping>,
    modulators: HashMap<ModulatorID, ModulatorContainer>,
}

impl<FIQ: FeagiIndexQuantization> GenomeBuilder<FIQ> {
    
    //region Inits
    
    /// inits with absolutely nothing but the root brain region and the built-in connectivity rules
    pub fn init_void(
        genome_object_metadata: GenomeObjectMetadata, // root region metadata
        initial_burst_frequency: TargetFrequency,
        id_builder: BrainRegionIDBuilder,
    ) -> Self {
        let (root_region_id, ancestry_id) = id_builder.into_ids();

        let root_region = BrainRegionContainer::new_root(ancestry_id, genome_object_metadata, root_region_id);

        // Enforce adding built-in connectivity rules
        let mut connectivity_rules = HashMap::new();
        add_innate_connectivity_rules(|(id, container)| _ = connectivity_rules.insert(id, container));

        Self {
            initial_burst_frequency,
            root_region,
            inner_regions: HashMap::new(),
            cortical_areas: HashMap::new(),
            taken_places: HashSet::new(),
            connectivity_rules,
            mappings_voxel_to_voxel: HashMap::new(),
            memory_inputs: HashMap::new(),
            learned_mappings: HashMap::new(),
            modulators: HashMap::new(),
        }
    }

    /// Inits With the root brain region (named "The Essential Genome"), an essentials brain region,
    /// core power cortical area, and 2 example interconnect areas with a single voxel of the first
    /// mapped to the second
    pub fn init_essentials_genome(initial_burst_frequency: TargetFrequency) -> Self {
        let mut builder = Self::init_void(
            GenomeObjectMetadata {
                name: "The Essentials Genome 2".to_string(),
                description: "https://www.youtube.com/watch?v=wAGcb4IuVVw".to_string(),
            },
            initial_burst_frequency,
            BrainRegionIDBuilder::RandomizeBothSame,
        );

        let root_region_id = builder.get_root_region_id().clone();

        let essential_region_id = builder
            .add_brain_region(
                GenomeObjectMetadata {
                    name: "Essentials Brain Region".to_string(),
                    description: "Place Processing Cortical Areas Here".to_string(),
                },
                GenomeObjectPositioning {
                    position_2d: SignedIntegerSpatial::new_from_array_const([0, 0]),
                    position_3d: SignedIntegerSpatial::new_from_array_const([-10, 0, 30]),
                },
                root_region_id.clone(),
                Default::default(),
            )
            .unwrap();

        // Power is only allowed in the root region
        let power = builder
            .add_cortical_area_with_spawning_request(
                GenomeObjectMetadata {
                    name: "Power".to_string(),
                    description: "Power every burst".to_string(),
                },
                Default::default(), // TODO position?
                root_region_id,
                CSTFoundationPower::new_default_spawning_request_for::<FIQ, NMExclusivePowerQuantFloat32>(()),
            )
            .unwrap();


        // Cortical area A
        let area_a = builder
            .add_cortical_area_with_spawning_request(
                GenomeObjectMetadata {
                    name: "Marco".to_string(),
                    description: "Knack".to_string(),
                },
                GenomeObjectPositioning {
                    position_2d: SignedIntegerSpatial::new_from_array_const([0, 0]),
                    position_3d: SignedIntegerSpatial::new_from_array_const([-10, 0, 30]),
                },
                essential_region_id.clone(),
                CSTProcessingInterconnect::new_default_spawning_request_for::<FIQ, NMFeagiLegacyQuantStandard32Bit>(())
            ).unwrap();

        // Cortical Area B
        let area_b = builder
            .add_cortical_area_with_spawning_request(
                GenomeObjectMetadata {
                    name: "Polo".to_string(),
                    description: "2".to_string(),
                },
                GenomeObjectPositioning {
                    position_2d: SignedIntegerSpatial::new_from_array_const([0, 0]),
                    position_3d: SignedIntegerSpatial::new_from_array_const([-10, 0, 30]),
                },
                essential_region_id.clone(),
                CSTProcessingInterconnect::new_default_spawning_request_for::<FIQ, NMFeagiLegacyQuantStandard32Bit>(())
            ).unwrap();

        // Connectivity Rule
        let connectivity_rule = builder
            .add_connectivity_rule_with_typed_parameters::<ConnectivityRuleMapperSingleVoxelMap<FIQ>>(
                GenomeObjectMetadata {
                    name: "Example Connectivity Rule".to_string(),
                    description: "o_o".to_string()
                },
                ConnectivityRuleSingleVoxelMapParameters {
                    source: CorticalAreaVoxelCoordinates::new_from_usizes_unchecked([0,0,0]),
                    destination: CorticalAreaVoxelCoordinates::new_from_usizes_unchecked([0,0,0]),
                },
                None
            ).unwrap();

        // TODO make this better (we should be pulling the layouts from the areas in the functions)

        // Mappings Power -> A -> B, so that there is activity. All areas were spawned with the default
        // layout of their subtype
        let power_layout = <CSTFoundationPower as CorticalSubType>::NeuronLayoutDefault::<FIQ>::default_neuron_layout();
        let area_layout = || <CSTProcessingInterconnect as CorticalSubType>::NeuronLayoutDefault::<FIQ>::default_neuron_layout();
        for (source, source_layout, destination) in [(power, power_layout, area_a), (area_a, area_layout(), area_b)] {
            let mapper = builder.connectivity_rules[&connectivity_rule]
                .spawn_mapper(source_layout, area_layout())
                .unwrap();
            let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper);

            _ = builder
                .add_cortical_mapping_entry_voxel_to_voxel(
                    source,
                    destination,
                    connectivity_rule,
                    SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into(),
                    None,
                    SynapticDelay::SHORTEST,
                ).unwrap();
        }

        builder
    }

    // TODO inits with other starting points
    
    //endregion
    
    //region Add

    /// Adds a brain region, returning an error if some property is invalid, and if successful, returns the brain region ID generated / given
    pub fn add_brain_region(
        &mut self,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        parent_region: BrainRegionID,
        ids: BrainRegionIDBuilder,
    ) -> Result<BrainRegionID, GenomeBuilderError> {
        self.verify_parent_id_exists(&parent_region)?;
        let (id, ancestry) = ids.into_ids();
        self.verify_region_id_not_already_used(&id)?;
        _ = self.inner_regions.insert(
            id.clone(),
            BrainRegionContainer::new_inner(ancestry, metadata, positioning, parent_region),
        );
        Ok(id)
    }

    //region Cortical Area
    
    /// Adds a cortical area using a spawning request (same system used by systems like BV).
    /// Depending on the request type, may not be possible to define an explicit cortical ID to spawn
    pub fn add_cortical_area_with_spawning_request(
        &mut self,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        parent_region: BrainRegionID,
        spawning_request: CorticalTypedSpawningRequest<FIQ>,
    ) -> Result<CorticalIdentifier, GenomeBuilderError> {
        self.verify_parent_id_exists(&parent_region)?;
        self.verify_region_is_allowed(&parent_region, spawning_request.get_allowed_regions())?;
        let cortical_id = spawning_request
            .roll_valid_cortical_identifier(&CorticalIDInnerRNGSTD)
            .map_err(|e| GenomeBuilderError::FailedToParseCorticalIDArguments(e))?;
        if CSTProcessingModulatorDriver::owns_cortical_identifier(&cortical_id) {
            return Err(GenomeBuilderError::ModulatorDriverWithoutModulator(cortical_id));
        }
        self.verify_cortical_id_not_already_used(&cortical_id)?;
        let mut neurogenesis = spawning_request.export_internal_neurogenesis();
        Self::prepare_memory_area(&cortical_id, &mut neurogenesis)?;
        check_leak_of::<FIQ>(cortical_id, &neurogenesis)?;

        let container = CorticalAreaContainer::new(metadata, positioning, parent_region, neurogenesis, None, Vec::new());

        _ = self.cortical_areas.insert(cortical_id.clone(), container);

        Ok(cortical_id)
    }

    /// Add a cortical area with a specific ID and a neurogenesis container directly. Check is
    /// preformed to ensure cortical ID matches
    pub fn add_cortical_area_with_neurogenesis_and_specific_id(
        &mut self,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        parent_region: BrainRegionID,
        cortical_id: CorticalIdentifier,
        neurogenesis: CorticalTypedEnum<CSTNeurogenesisTag<NMNeurogenesisStorageOrGeneratorTag<FIQ>>>,
    ) -> Result<CorticalIdentifier, GenomeBuilderError> {
        self.add_area(metadata, positioning, parent_region, cortical_id, neurogenesis, None)
    }

    /// Adds one area of a unit exactly as given, without comparing it with what the unit allows.
    /// For converters
    pub fn add_unit_area_with_neurogenesis_and_specific_id(
        &mut self,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        parent_region: BrainRegionID,
        cortical_id: CorticalIdentifier,
        neurogenesis: CorticalTypedEnum<CSTNeurogenesisTag<NMNeurogenesisStorageOrGeneratorTag<FIQ>>>,
        unit_area: UnitArea,
    ) -> Result<CorticalIdentifier, GenomeBuilderError> {
        self.add_area(metadata, positioning, parent_region, cortical_id, neurogenesis, Some(unit_area))
    }

    /// Adds all areas of a unit, in the order of their numbers. Either all are added or none
    pub fn add_cortical_unit(
        &mut self,
        request: CorticalUnitSpawnRequest,
        anchor: GenomeObjectCoordinate3D,
        parent_region: BrainRegionID,
    ) -> Result<CorticalUnitSpawnResponse, GenomeBuilderError> {
        let checked = request.check()?;
        self.verify_parent_id_exists(&parent_region)?;
        let allowed = match checked.unit() {
            Unit::Sensor(_) => <CSTSensorUnitArea as CorticalSubType>::ALLOWED_REGIONS,
            Unit::Motor(_) => <CSTMotorUnitArea as CorticalSubType>::ALLOWED_REGIONS,
        };
        self.verify_region_is_allowed(&parent_region, allowed)?;

        // Nothing is added before every area has passed every check
        let mut prepared: Vec<(CorticalIdentifier, CorticalAreaContainer<FIQ, NMNeurogenesisStorageOrGeneratorTag<FIQ>>)> = Vec::new();
        for new in checked.areas(checked.group()) {
            let unit_area = new.unit_area();
            let size = new.size();
            let voxels = size.iter().try_fold(1u64, |count, side| count.checked_mul(u64::from(*side)));
            if !voxels.is_some_and(|count| count <= FIQ::MAX_NEURON_COUNT) {
                return Err(GenomeBuilderError::UnitAreaTooLarge { area: unit_area.area(), size });
            }
            // The areas of one unit differ in their numbers, so only the genome can hold the place
            self.verify_unit_area_place_free(&unit_area)?;

            let spawning_request = new_area::spawning_request::<FIQ>(unit_area.role(), size, new.firing_threshold());
            let cortical_id = spawning_request.roll_valid_cortical_identifier(&CorticalIDInnerRNGSTD)?;
            if self.cortical_areas.contains_key(&cortical_id) || prepared.iter().any(|(id, _)| *id == cortical_id) {
                return Err(GenomeBuilderError::CollidingCorticalID(cortical_id));
            }

            let [x, y, z] = *anchor.as_data_slice();
            let [dx, dy, dz] = new.position();
            let positioning = GenomeObjectPositioning {
                position_3d: GenomeObjectCoordinate3D::new_from_array([x.saturating_add(i64::from(dx)), y.saturating_add(i64::from(dy)), z.saturating_add(i64::from(dz))]),
                ..Default::default()
            };
            let metadata = GenomeObjectMetadata::new(new.name().to_string(), String::new());
            let container = CorticalAreaContainer::new(metadata, positioning, parent_region, spawning_request.export_internal_neurogenesis(), Some(unit_area), Vec::new());
            prepared.push((cortical_id, container));
        }

        let mut generated = heapless::Vec::<CorticalIdentifier, MAX_AREAS>::new();
        for (cortical_id, container) in prepared {
            // A unit has at most `MAX_AREAS` areas
            let _ = generated.push(cortical_id);
            if let Some(unit_area) = &container.unit_area {
                self.taken_places.insert(unit_area.place());
            }
            self.cortical_areas.insert(cortical_id, container);
        }
        Ok(CorticalUnitSpawnResponse::new(generated))
    }

    /// Adds an area with or without the facts of a unit area. The one way in for areas of a given ID,
    /// including those read from a file, except for the area a modulator made to be its driver
    pub(in crate::feagi_genome) fn add_area(
        &mut self,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        parent_region: BrainRegionID,
        cortical_id: CorticalIdentifier,
        neurogenesis: CorticalTypedEnum<CSTNeurogenesisTag<NMNeurogenesisStorageOrGeneratorTag<FIQ>>>,
        unit_area: Option<UnitArea>,
    ) -> Result<CorticalIdentifier, GenomeBuilderError> {
        if CSTProcessingModulatorDriver::owns_cortical_identifier(&cortical_id) {
            return Err(GenomeBuilderError::ModulatorDriverWithoutModulator(cortical_id));
        }
        self.add_area_of_any_subtype(metadata, positioning, parent_region, cortical_id, neurogenesis, unit_area)
    }

    fn add_area_of_any_subtype(
        &mut self,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        parent_region: BrainRegionID,
        cortical_id: CorticalIdentifier,
        mut neurogenesis: CorticalTypedEnum<CSTNeurogenesisTag<NMNeurogenesisStorageOrGeneratorTag<FIQ>>>,
        unit_area: Option<UnitArea>,
    ) -> Result<CorticalIdentifier, GenomeBuilderError> {
        if !neurogenesis.matches_cortical_identifier(&cortical_id) {
            return Err(GenomeBuilderError::MismatchedCorticalIDType(cortical_id));
        }
        self.verify_parent_id_exists(&parent_region)?;
        self.verify_region_is_allowed(&parent_region, neurogenesis.get_allowed_regions())?;
        self.verify_cortical_id_not_already_used(&cortical_id)?;
        if let Some(unit_area) = &unit_area {
            let fits = matches!(
                (unit_area.role(), &cortical_id),
                (UnitAreaRole::Sensor { .. }, CorticalIdentifier::Sensor(_)) | (UnitAreaRole::Motor { .. }, CorticalIdentifier::Motor(_))
            );
            if !fits {
                return Err(GenomeBuilderError::UnitAreaOnWrongKindOfArea(cortical_id));
            }
            self.verify_unit_area_place_free(unit_area)?;
        }
        Self::prepare_memory_area(&cortical_id, &mut neurogenesis)?;
        check_leak_of::<FIQ>(cortical_id, &neurogenesis)?;

        if let Some(unit_area) = &unit_area {
            self.taken_places.insert(unit_area.place());
        }
        let container = CorticalAreaContainer::new(metadata, positioning, parent_region, neurogenesis, unit_area, Vec::new());

        _ = self.cortical_areas.insert(cortical_id, container);

        Ok(cortical_id)
    }

    /// Sets whether visualizers draw an area that was added, and its sub group. An empty sub group is none
    pub fn set_area_display(&mut self, id: CorticalIdentifier, visible: bool, sub_group: Option<String>) -> Result<(), GenomeBuilderError> {
        let area = self.cortical_areas.get_mut(&id).ok_or(GenomeBuilderError::MissingCorticalID(id))?;
        area.visible = visible;
        area.sub_group = sub_group.filter(|sub_group| !sub_group.is_empty());
        Ok(())
    }

    /// Adds a leak besides the model's leak share, refusing settings that are not valid; no constant leak or homeostat is stored as none.
    /// Nothing changes on an error.
    pub fn set_area_leak(&mut self, id: CorticalIdentifier, settings: LeakRegulationSettings<NMFeagiLegacyQuantStandard32Bit>) -> Result<(), GenomeBuilderError> {
        let area = self.cortical_areas.get_mut(&id).ok_or(GenomeBuilderError::MissingCorticalID(id))?;
        let NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(mut properties)) = area.neurogenesis.copy_neurogenesis_as_generator::<FIQ>().copy_editable_cortical_properties() else {
            return Err(GenomeBuilderError::LeakNotOfThisNeuronModel(id));
        };
        let leak_share = properties.cortical_properties.leak_coefficient.quant_to_f32();
        settings.check(leak_share).map_err(|error| GenomeBuilderError::LeakRefused(id, error))?;
        properties.cortical_properties.constant_leak = CorticalAreaNeuronPotential::new(settings.constant_leak);
        properties.cortical_properties.homeostat = settings.homeostat;
        let properties = NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties));
        area.neurogenesis = area.neurogenesis.with_editable_cortical_properties(properties).ok_or(GenomeBuilderError::LeakNotOfThisNeuronModel(id))?;
        Ok(())
    }

    /// Of a specific cortical type, spawn cortical area of it
    pub fn add_cortical_area_with_typed_parameters<CST>(
        &mut self,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        parent_region: BrainRegionID,
        cortical_id_parameters: <CST::InnerCorticalIDEncoder as CorticalIdentifierInnerEncoder>::ContainedData,
        neurogenesis: CST::SubTypeNMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>,
    ) -> Result<CorticalIdentifier, GenomeBuilderError>
    where
        CST: CorticalSubType,
    {
        let request = CST::new_spawning_request(neurogenesis, cortical_id_parameters);
        self.add_cortical_area_with_spawning_request(metadata, positioning, parent_region, request)
    }
    
    // TODO other ways to add cortical area

    //endregion
    
    //region Mappings
    
    //region Voxel To Voxel
    
    pub fn add_cortical_mapping_entry_voxel_to_voxel(
        &mut self,
        source_id: CorticalIdentifier,
        destination_id: CorticalIdentifier,
        connectivity_rule_id: ConnectivityRuleIdentifier,
        synaptogenesis_enum: SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>,
        mapping_entry_id: Option<MappingEntryID>,
        delay: SynapticDelay,
    ) -> Result<MappingEntryID, GenomeBuilderError> {
        self.verify_cortical_id_exists(&source_id)?;
        self.verify_cortical_id_exists(&destination_id)?;

        // A memory area sends only through learned mappings, so the outgoing count of its neurons has one owner
        if CSTProcessingMemory::owns_cortical_identifier(&source_id) {
            return Err(GenomeBuilderError::MappingSourceIsMemory(source_id));
        }
        // A linear area (a memory area) has no voxels to map from or to
        for id in [&source_id, &destination_id] {
            if matches!(self.cortical_areas[id].neurogenesis.get_layout_cortical_context::<FIQ>(), CorticalLayoutContextEnum::Linear(_)) {
                return Err(GenomeBuilderError::LinearAreaInVoxelMapping(*id));
            }
        }
        
        self.verify_connectivity_id_exists(&connectivity_rule_id)?;
        if matches!(synaptogenesis_enum, SMV2VData::Plastic(_)) {
            self.verify_no_reward_from(&destination_id)?;
        }

        let mapping_entry_id = mapping_entry_id.unwrap_or(MappingEntryID::new_random());
        
        let cortical_mapping_id = CorticalMappingVoxelToVoxelIdentifier {
            source: source_id.clone(),
            destination: destination_id.clone(),
        };
        
        if !self.mappings_voxel_to_voxel.contains_key(&cortical_mapping_id) {
            self.mappings_voxel_to_voxel.insert(
                cortical_mapping_id.clone(),
                CorticalMappingVoxelToVoxelContainer::new_empty()
            );
        }
        let container = self.mappings_voxel_to_voxel.get_mut(&cortical_mapping_id).unwrap();
        
        if container.contains(&mapping_entry_id) {
            return Err(GenomeBuilderError::CorticalMappingAlreadyContainsMappingEntryID(mapping_entry_id))
        }
        _ = container.get_mappings_mut().insert(
            mapping_entry_id,
            CorticalMappingEntryContainer::new(
                connectivity_rule_id,
                synaptogenesis_enum,
                delay,
                Vec::new(),
            )
        );
        
        Ok(mapping_entry_id)
    }
    
    
    //endregion

    //region Memory Inputs

    /// Makes `source` feed memory area `memory`, with an optional `twin`; makes no synapses and refuses all the engine would.
    /// Nothing is added on an error.
    pub fn add_memory_input(
        &mut self,
        source: CorticalIdentifier,
        memory: CorticalIdentifier,
        twin: Option<CorticalIdentifier>,
    ) -> Result<(), GenomeBuilderError> {
        self.verify_cortical_id_exists(&source)?;
        self.verify_cortical_id_exists(&memory)?;
        if !CSTProcessingMemory::owns_cortical_identifier(&memory) {
            return Err(GenomeBuilderError::MemoryInputDestinationNotMemory(memory));
        }
        if source == memory {
            return Err(GenomeBuilderError::MemoryInputIsOwnSource(memory));
        }
        let identifier = CorticalMappingMemoryInputIdentifier { source, memory };
        if self.memory_inputs.contains_key(&identifier) {
            return Err(GenomeBuilderError::MemoryInputExists(source, memory));
        }

        if let Some(twin) = twin {
            if CSTProcessingMemory::owns_cortical_identifier(&source) {
                return Err(GenomeBuilderError::MemoryReplaySourceIsMemory(source));
            }
            self.verify_cortical_id_exists(&twin)?;
            if !CSTProcessingInterconnect::owns_cortical_identifier(&twin) {
                return Err(GenomeBuilderError::MemoryReplayTwinNotInterconnect(twin));
            }
            if twin == source {
                return Err(GenomeBuilderError::MemoryReplayTwinIsSource(twin));
            }
            let layout_of = |id: &CorticalIdentifier| self.cortical_areas[id].neurogenesis.get_layout_cortical_context::<FIQ>();
            if !is_same_layout(&layout_of(&source), &layout_of(&twin)) {
                return Err(GenomeBuilderError::MemoryReplayTwinLayoutDiffers(source, twin));
            }
            if self.memory_inputs.values().any(|input| input.twin == Some(twin)) {
                return Err(GenomeBuilderError::MemoryReplayTwinTaken(twin));
            }
            let twins_of_memory = self.memory_inputs.iter().filter(|(id, input)| id.memory == memory && input.twin.is_some()).count();
            if twins_of_memory >= usize::from(MOST_REPLAY_TWINS) {
                return Err(GenomeBuilderError::MemoryReplayTooManyTwins(memory));
            }
        }

        self.memory_inputs.insert(identifier, CorticalMappingMemoryInput { twin });
        Ok(())
    }

    /// [`Self::add_memory_input`] with a new twin `twin_id` of an Interconnect `source`, named `<source>_twin`, to its right.
    /// Nothing is added on an error.
    pub fn add_memory_input_with_new_twin(
        &mut self,
        source: CorticalIdentifier,
        memory: CorticalIdentifier,
        twin_id: CorticalIdentifier,
    ) -> Result<CorticalIdentifier, GenomeBuilderError> {
        self.verify_cortical_id_exists(&source)?;
        self.verify_cortical_id_exists(&memory)?;
        if !CSTProcessingInterconnect::owns_cortical_identifier(&source) {
            return Err(GenomeBuilderError::NewTwinSourceNotInterconnect(source));
        }
        if !CSTProcessingMemory::owns_cortical_identifier(&memory) {
            return Err(GenomeBuilderError::MemoryInputDestinationNotMemory(memory));
        }

        // An Interconnect area is never linear
        let twin = self.cortical_areas[&source]
            .new_replay_twin(*self.root_region.get_root_id(), self.cortical_areas[&memory].parent_region)
            .ok_or(GenomeBuilderError::NewTwinSourceNotInterconnect(source))?;
        let neurogenesis = twin.neurogenesis.into_storage_or_generator::<FIQ>();
        self.add_cortical_area_with_neurogenesis_and_specific_id(twin.metadata, twin.positioning, twin.parent_region, twin_id, neurogenesis)?;
        if let Err(error) = self.add_memory_input(source, memory, Some(twin_id)) {
            self.cortical_areas.remove(&twin_id);
            return Err(error);
        }
        Ok(twin_id)
    }

    //endregion

    //region Learned Mappings

    /// Adds a learned mapping (no links yet, one per pair, `is_associative` on); `most_links` `None` means 1 million.
    /// Refuses all the engine would; nothing is added on an error.
    pub fn add_learned_mapping(
        &mut self,
        source: CorticalIdentifier,
        destination: CorticalIdentifier,
        properties: SMV2VPlasticDataAxonBundleProperties,
        delay: SynapticDelay,
        most_links: Option<NonZeroU32>,
    ) -> Result<(), GenomeBuilderError> {
        self.verify_cortical_id_exists(&source)?;
        self.verify_cortical_id_exists(&destination)?;
        if !CSTProcessingMemory::owns_cortical_identifier(&source) {
            return Err(GenomeBuilderError::LearnedMappingSourceNotMemory(source));
        }
        let identifier = CorticalMappingLearnedMappingIdentifier { source, destination };
        if self.learned_mappings.contains_key(&identifier) {
            return Err(GenomeBuilderError::LearnedMappingExists(source, destination));
        }
        if !properties.rule.is_associative {
            return Err(GenomeBuilderError::LearnedMappingNotAssociative(source, destination));
        }
        plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(properties.clone())
            .map_err(|error| GenomeBuilderError::LearnedMappingSettingsRefused(source, destination, error))?;
        self.verify_no_reward_from(&destination)?;
        self.learned_mappings.insert(identifier, CorticalMappingLearnedMapping { properties, delay, most_links, modulators: Vec::new() });
        Ok(())
    }

    //endregion

    //region Modulators

    /// Adds a modulator. `driver` is the area it watches, any of the genome that no modulator made for itself. None: nothing starts it.
    /// Without an ID it gets a random one. Nothing is added on an error
    pub fn add_modulator(
        &mut self,
        id: Option<ModulatorID>,
        name: String,
        settings: ModulatorSettings,
        driver: Option<CorticalIdentifier>,
    ) -> Result<ModulatorID, GenomeBuilderError> {
        if let Some(driver) = &driver {
            self.verify_cortical_id_exists(driver)?;
            if CSTProcessingModulatorDriver::owns_cortical_identifier(driver) {
                return Err(GenomeBuilderError::ModulatorDriverIsOfAnother(*driver));
            }
        }
        let id = id.unwrap_or_else(ModulatorID::new_random);
        self.verify_modulator_is_new(&id, &name)?;
        self.modulators.insert(id, ModulatorContainer { name, settings, driver });
        Ok(id)
    }

    /// Adds a modulator with its own one-neuron `CSTProcessingModulatorDriver` area, which may have no rest, limit or pause.
    /// Nothing is added on an error.
    #[allow(clippy::too_many_arguments)]
    pub fn add_modulator_with_own_driver(
        &mut self,
        id: Option<ModulatorID>,
        name: String,
        settings: ModulatorSettings,
        driver: CorticalIdentifier,
        driver_metadata: GenomeObjectMetadata,
        driver_positioning: GenomeObjectPositioning,
        driver_region: BrainRegionID,
        driver_neurogenesis: CorticalTypedStorageOrGenerator<FIQ>,
    ) -> Result<ModulatorID, GenomeBuilderError> {
        if !CSTProcessingModulatorDriver::owns_cortical_identifier(&driver) {
            return Err(GenomeBuilderError::NotAModulatorDriver(driver));
        }
        let id = id.unwrap_or_else(ModulatorID::new_random);
        self.verify_modulator_is_new(&id, &name)?;
        if !is_plain_modulator_driver(&driver_neurogenesis) {
            return Err(GenomeBuilderError::ModulatorDriverNotPlain(driver));
        }
        self.add_area_of_any_subtype(driver_metadata, driver_positioning, driver_region, driver, driver_neurogenesis, None)?;
        self.modulators.insert(id, ModulatorContainer { name, settings, driver: Some(driver) });
        Ok(id)
    }

    /// Sets the modulators that act on an area, in the order their effects are combined. Nothing is changed on an error
    pub fn set_area_modulators(&mut self, area: CorticalIdentifier, modulators: Vec<ModulatorID>) -> Result<(), GenomeBuilderError> {
        let container = self.cortical_areas.get(&area).ok_or(GenomeBuilderError::MissingCorticalID(area))?;
        let kinds = modulator_kinds_of_area(&area, &container.neurogenesis.copy_neurogenesis_as_generator::<FIQ>().copy_editable_cortical_properties());
        self.check_modulators(&modulators, |kind| kinds.contains(&kind))?;
        self.cortical_areas.get_mut(&area).ok_or(GenomeBuilderError::MissingCorticalID(area))?.modulators = modulators;
        Ok(())
    }

    /// Sets the modulators that act on a mapping entry, in the order their effects are combined. Nothing is changed on an error
    pub fn set_mapping_entry_modulators(
        &mut self,
        source: CorticalIdentifier,
        destination: CorticalIdentifier,
        entry: MappingEntryID,
        modulators: Vec<ModulatorID>,
    ) -> Result<(), GenomeBuilderError> {
        self.check_modulators(&modulators, acts_on_mappings)?;
        let mapping = CorticalMappingVoxelToVoxelIdentifier { source, destination };
        let missing = GenomeBuilderError::MissingMappingEntry(entry);
        let Some(container) = self.mappings_voxel_to_voxel.get(&mapping).and_then(|mapping| mapping.get_mappings().get(&entry)) else { return Err(missing) };
        if matches!(container.synapse_model_parameters(), SMV2VData::Plastic(_)) {
            self.verify_no_learning_into_rewards(&modulators)?;
        }
        let Some(container) = self.mappings_voxel_to_voxel.get_mut(&mapping).and_then(|mapping| mapping.get_mappings_mut().get_mut(&entry)) else { return Err(missing) };
        container.set_modulators(modulators);
        Ok(())
    }

    /// Sets the modulators that act on a learned mapping, in the order their effects are combined. Nothing is changed on an error
    pub fn set_learned_mapping_modulators(
        &mut self,
        source: CorticalIdentifier,
        destination: CorticalIdentifier,
        modulators: Vec<ModulatorID>,
    ) -> Result<(), GenomeBuilderError> {
        self.check_modulators(&modulators, acts_on_mappings)?;
        self.verify_no_learning_into_rewards(&modulators)?;
        let identifier = CorticalMappingLearnedMappingIdentifier { source, destination };
        let learned = self.learned_mappings.get_mut(&identifier).ok_or(GenomeBuilderError::MissingLearnedMapping(source, destination))?;
        learned.modulators = modulators;
        Ok(())
    }

    fn check_modulators(&self, modulators: &[ModulatorID], takes: impl Fn(ModulatorKind) -> bool) -> Result<(), GenomeBuilderError> {
        check_modulator_list(modulators, takes, |id| self.modulators.get(id).map(|modulator| modulator.settings.kind()))
            .map_err(GenomeBuilderError::ModulatorListRefused)
    }

    fn verify_modulator_is_new(&self, id: &ModulatorID, name: &str) -> Result<(), GenomeBuilderError> {
        if self.modulators.contains_key(id) {
            return Err(GenomeBuilderError::CollidingModulatorID(*id));
        }
        if self.modulators.values().any(|modulator| modulator.name == name) {
            return Err(GenomeBuilderError::CollidingModulatorName(name.to_string()));
        }
        Ok(())
    }

    /// Whether anything that learns ends at this area
    fn is_learned_into(&self, area: &CorticalIdentifier) -> bool {
        let mut mappings = self.mappings_voxel_to_voxel.iter().filter(|(mapping, _)| mapping.destination == *area);
        self.learned_mappings.keys().any(|learned| learned.destination == *area)
            || mappings.any(|(_, mapping)| mapping.get_mappings().values().any(|entry| matches!(entry.synapse_model_parameters(), SMV2VData::Plastic(_))))
    }

    /// Whether anything that learns lists this modulator
    fn is_used_by_learning(&self, modulator: &ModulatorID) -> bool {
        let mut entries = self.mappings_voxel_to_voxel.values().flat_map(|mapping| mapping.get_mappings().values());
        self.learned_mappings.values().any(|learned| learned.modulators.contains(modulator))
            || entries.any(|entry| entry.modulators().contains(modulator) && matches!(entry.synapse_model_parameters(), SMV2VData::Plastic(_)))
    }

    /// For something that learns and is about to end at this area: refused if the area gives a reward to something that learns. A brain could
    /// learn to reward itself
    fn verify_no_reward_from(&self, area: &CorticalIdentifier) -> Result<(), GenomeBuilderError> {
        let rewards = self.modulators.iter().filter(|(_, modulator)| modulator.driver == Some(*area) && modulator.settings.kind() == ModulatorKind::Reward);
        match rewards.into_iter().any(|(id, _)| self.is_used_by_learning(id)) {
            true => Err(GenomeBuilderError::LearningIntoRewardDriver(*area)),
            false => Ok(()),
        }
    }

    /// The other way round, for something that learns and is about to list these
    fn verify_no_learning_into_rewards(&self, modulators: &[ModulatorID]) -> Result<(), GenomeBuilderError> {
        let listed = modulators.iter().filter_map(|id| self.modulators.get(id));
        let mut drivers = listed.filter(|modulator| modulator.settings.kind() == ModulatorKind::Reward).filter_map(|modulator| modulator.driver);
        match drivers.find(|driver| self.is_learned_into(driver)) {
            Some(driver) => Err(GenomeBuilderError::LearningIntoRewardDriver(driver)),
            None => Ok(()),
        }
    }

    //endregion

    //region Voxel To Voxel Rules

    /// Adds a connectivity rule for voxel -> voxel mapping entries. If no identifier is given, a random one is generated. Disallows existing names
    pub fn add_connectivity_rule_with_typed_parameters<CRM>(
        &mut self,
        metadata: GenomeObjectMetadata,
        parameters: CRM::InitParameters,
        specific_id: Option<UserDefinedConnectivityRuleID>,
    ) -> Result<ConnectivityRuleIdentifier, GenomeBuilderError>
    where
        CRM: ConnectivityRuleMapperUserDefined<FIQ>, // disallow adding in built in mapping entries
    {
        for (_, container) in &self.connectivity_rules {
            if container.get_name() == &metadata.name {
                return Err(GenomeBuilderError::CollidingConnectivityRuleName(metadata.name));
            }
        }

        let id = match specific_id {
            None => CRM::custom_id_to_enum(UserDefinedConnectivityRuleID::new_random()),
            Some(id) => CRM::custom_id_to_enum(id),
        };
        self.verify_connectivity_id_not_already_used(&id)?;

        let container = CRM::parameters_into_container_enum(metadata, parameters);

        self.connectivity_rules.insert(id.clone(), container);
        Ok(id)
    }

    /// Adds a container connectivity rule under `id` (from a genome file): not built in, kind matching the ID, ID and name unused.
    pub fn add_connectivity_rule_with_container(
        &mut self,
        id: ConnectivityRuleIdentifier,
        container: ConnectivityRuleMappingContainerEnum<FIQ>,
    ) -> Result<ConnectivityRuleIdentifier, GenomeBuilderError> {
        if id.is_built_in_connectivity_rule() || !container.can_be_stored_in_genome() {
            return Err(GenomeBuilderError::BuiltInConnectivityRule(id));
        }
        if !connectivity_rule_id_matches_container(&id, &container) {
            return Err(GenomeBuilderError::MismatchedConnectivityRuleKind(id));
        }
        for existing in self.connectivity_rules.values() {
            if existing.get_name() == container.get_name() {
                return Err(GenomeBuilderError::CollidingConnectivityRuleName(container.get_name().to_string()));
            }
        }
        self.verify_connectivity_id_not_already_used(&id)?;
        self.connectivity_rules.insert(id, container);
        Ok(id)
    }

    //endregion
    

    //endregion
    
    //endregion
    
    /// Exports as a genome holding only generators. Any stored per neuron data is dropped
    pub fn export_as_storage_genome_lite(self) -> GenomeStorage<FIQ, GenesisDensityGeneratorOnly> {
        Self::export_as_storage_genome::<GenesisDensityGeneratorOnly>(self)
    }

    /// Exports as a genome holding every cortical area as it was added, keeping any stored per
    /// neuron data
    pub fn export_as_storage_genome_full(self) -> GenomeStorage<FIQ, GenesisDensityStorageOrGenerator> {
        Self::export_as_storage_genome::<GenesisDensityStorageOrGenerator>(self)
    }

    pub fn get_root_region_id(&self) -> &BrainRegionID {
        self.root_region.get_root_id()
    }

    pub fn get_root_ancestry_region_id(&self) -> &BrainRegionAncestryID {
        self.root_region.get_ancestor_id()
    }

    //region Ports

    /// Gives a region its ports, in place of those it had. Every area they name must be in the genome already. Whether a
    /// listed area is a port of the region is not checked here: [`Self::refresh_ports`] drops the others
    pub fn set_region_ports(&mut self, region: BrainRegionID, ports: RegionPorts) -> Result<(), GenomeBuilderError> {
        if let Some(area) = ports.named_areas().find(|area| !self.cortical_areas.contains_key(*area)) {
            return Err(GenomeBuilderError::PortOfUnknownArea(*area));
        }
        let ports = RegionPorts::new(ports.inputs().to_vec(), ports.outputs().to_vec(), ports.signals().to_vec());
        if self.root_region.get_root_id() == &region {
            self.root_region.ports = ports;
        } else {
            self.inner_regions
                .get_mut(&region)
                .ok_or(GenomeBuilderError::NonexistentBrainRegionID(region))?
                .ports = ports;
        }
        Ok(())
    }

    /// None if there is no such region
    pub fn get_region_ports(&self, region: &BrainRegionID) -> Option<&RegionPorts> {
        if self.root_region.get_root_id() == region {
            return Some(self.root_region.get_ports());
        }
        self.inner_regions.get(region).map(|region| region.get_ports())
    }

    /// Drops the listed areas that are no ports of their region, and works out the signal types of the others from the
    /// wiring, as the running brain does after every edit. For converters, once everything is added
    pub fn refresh_ports(&mut self) {
        let areas = self
            .cortical_areas
            .iter()
            .map(|(id, area)| {
                (
                    *id,
                    AreaToRefresh {
                        region: area.parent_region,
                        coding: area.unit_area.map(|unit_area| unit_area.coding()),
                    },
                )
            })
            .collect();
        let wires: Vec<(CorticalIdentifier, CorticalIdentifier)> = self
            .mappings_voxel_to_voxel
            .iter()
            .filter(|(_, mapping)| !mapping.get_mappings().is_empty())
            .map(|(id, _)| (id.source, id.destination))
            .chain(self.memory_inputs.keys().map(|id| (id.source, id.memory)))
            .chain(self.learned_mappings.keys().map(|id| (id.source, id.destination)))
            .collect();
        let root_id = *self.root_region.get_root_id();
        let regions = core::iter::once(RegionToRefresh {
            id: root_id,
            parent: None,
            ports: &mut self.root_region.ports,
        })
        .chain(self.inner_regions.iter_mut().map(|(id, region)| RegionToRefresh {
            id: *id,
            parent: Some(region.hierarchy.parent_region),
            ports: &mut region.ports,
        }))
        .collect();
        port_refresh::refresh_ports(regions, &areas, &wires);
    }

    //endregion

    //region Internal
    
    pub(in crate::feagi_genome) fn export_as_storage_genome<Density: GenesisDensity>(self) -> GenomeStorage<FIQ, Density> {
        let mut cortical_areas = HashMap::new();
        for (cortical_id, area) in self.cortical_areas {
            let mut container = CorticalAreaContainer::new(
                area.metadata,
                area.positioning,
                area.parent_region,
                Density::convert_neurogenesis(area.neurogenesis),
                area.unit_area,
                area.modulators,
            );
            container.visible = area.visible;
            container.sub_group = area.sub_group;

            cortical_areas.insert(cortical_id, container);
        }

        let mappings_voxel_to_voxel = self
            .mappings_voxel_to_voxel
            .into_iter()
            .map(|(id, container)| (id, container.convert_synaptogenesis(Density::convert_synaptogenesis)))
            .collect();

        GenomeStorage {
            target_frequency: self.initial_burst_frequency,
            root_brain_region: self.root_region,
            inner_brain_regions: self.inner_regions,
            cortical_areas,
            connectivity_rules: self.connectivity_rules,
            mappings_voxel_to_voxel,
            memory_inputs: self.memory_inputs,
            learned_mappings: self.learned_mappings,
            modulators: self.modulators,
            unit_owners: Default::default(),
            owner_scope: None,
            learned: None,
        }
    }

    /// Checks a new memory area, and sets what a genome does not hold back to its start values. Does
    /// nothing for any other area
    fn prepare_memory_area(id: &CorticalIdentifier, neurogenesis: &mut CorticalTypedStorageOrGenerator<FIQ>) -> Result<(), GenomeBuilderError> {
        prepare_new_memory_area(neurogenesis).map_err(|problem| match problem {
            MemoryAreaProblem::NoSlots => GenomeBuilderError::MemoryAreaHasNoSlots(*id),
            MemoryAreaProblem::TooManySlots => GenomeBuilderError::MemoryAreaHasTooManySlots(*id),
            MemoryAreaProblem::PotentialNotFinite => GenomeBuilderError::MemoryAreaPotentialNotFinite(*id),
            MemoryAreaProblem::LifespanOutOfRange => GenomeBuilderError::MemoryAreaLifespanOutOfRange(*id),
            MemoryAreaProblem::PeriodNotWhole => GenomeBuilderError::MemoryAreaPeriodNotWhole(*id),
        })
    }

    //region Verifies
    
    fn verify_parent_id_exists(&self, id: &BrainRegionID) -> Result<(), GenomeBuilderError> {
        if self.root_region.get_root_id() == id {
            return Ok(());
        }

        if self.inner_regions.contains_key(id) {
            return Ok(());
        }
        Err(GenomeBuilderError::NonexistentParentBrainRegionID(id.clone()))
    }
    
    /// Checks a cortical area may be placed in the given region, which must already exist
    fn verify_region_is_allowed(&self, id: &BrainRegionID, allowed: CorticalAllowedRegions) -> Result<(), GenomeBuilderError> {
        let is_allowed = if self.root_region.get_root_id() == id {
            allowed.is_root_allowed()
        } else {
            allowed.is_inner_allowed()
        };
        if !is_allowed {
            return Err(GenomeBuilderError::DisallowedRegionForCorticalArea(id.clone(), allowed));
        }
        Ok(())
    }

    fn verify_region_id_not_already_used(&self, id: &BrainRegionID) -> Result<(), GenomeBuilderError> {
        if self.root_region.get_root_id() == id {
            return Err(GenomeBuilderError::CollidingBrainRegionID(id.clone()));
        }

        if self.inner_regions.contains_key(id) {
            return Err(GenomeBuilderError::CollidingBrainRegionID(id.clone()));
        }
        Ok(())
    }

    fn verify_cortical_id_exists(&self, id: &CorticalIdentifier) -> Result<(), GenomeBuilderError> {
        if self.cortical_areas.contains_key(id) {
            return Ok(())
            
        }
        Err(GenomeBuilderError::MissingCorticalID(id.clone()))
    }
    
    fn verify_cortical_id_not_already_used(&self, id: &CorticalIdentifier) -> Result<(), GenomeBuilderError> {
        if self.cortical_areas.contains_key(id) {
            return Err(GenomeBuilderError::CollidingCorticalID(id.clone()));
        }
        Ok(())
    }

    /// Checks no area of the genome has the same unit, area, group and coding
    fn verify_unit_area_place_free(&self, unit_area: &UnitArea) -> Result<(), GenomeBuilderError> {
        if self.taken_places.contains(&unit_area.place()) {
            return Err(unit_area_place_taken(unit_area));
        }
        Ok(())
    }

    fn verify_connectivity_id_exists(&self, id: &ConnectivityRuleIdentifier) -> Result<(), GenomeBuilderError> {
        if self.connectivity_rules.contains_key(id) {
            return Ok(())
        }
        Err(GenomeBuilderError::MissingConnectivityRuleID(id.clone()))
    }
    
    fn verify_connectivity_id_not_already_used(&self, id: &ConnectivityRuleIdentifier) -> Result<(), GenomeBuilderError> {
        if self.connectivity_rules.contains_key(id) {
            return Err(GenomeBuilderError::CollidingConnectivityRuleID(id.clone()));
        }
        Ok(())
    }
    
    //endregion
    
    //endregion
}

#[non_exhaustive]
#[derive(Debug, thiserror::Error)] // TODO add clone, serde, hash, partial eq support
pub enum GenomeBuilderError {
    #[error("Brain Region ID {0} is not in this genome!")]
    NonexistentBrainRegionID(BrainRegionID),
    #[error("A port names cortical area {0}, which is not in this genome!")]
    PortOfUnknownArea(CorticalIdentifier),
    #[error("Parent Brain Region ID {0} is not valid as it is not in this genome!")]
    NonexistentParentBrainRegionID(BrainRegionID),
    #[error("Cannot add brain region with ID {0} as a region with this ID already exists!")]
    CollidingBrainRegionID(BrainRegionID),
    #[error("Failed to create a cortical ID from the given arguments! {0}")]
    FailedToParseCorticalIDArguments(#[from] CorticalIdentifierParseError),
    #[error("Cortical area of ID {0} already exists and cannot be added again!")]
    CollidingCorticalID(CorticalIdentifier),
    #[error("Cortical ID {0} is not of the same cortical type and subtype as the given neurogenesis!")]
    MismatchedCorticalIDType(CorticalIdentifier),
    #[error("Cortical ID {0} doesn not exist to be mapped to!!")]
    MissingCorticalID(CorticalIdentifier),
    #[error("Cortical area cannot be placed in Brain Region ID {0} as its type is restricted to {1:?}!")]
    DisallowedRegionForCorticalArea(BrainRegionID, CorticalAllowedRegions),
    #[error("Connectivity Rule ID {0} already exists and cannot be added again!")]
    CollidingConnectivityRuleID(ConnectivityRuleIdentifier),
    #[error("Connectivity Rule Name {0} already exists and cannot be allowed again due to legacy constraints!!")]
    CollidingConnectivityRuleName(String),
    #[error("Connectivity Rule ID {0} does not exist to be used!")]
    MissingConnectivityRuleID(ConnectivityRuleIdentifier),
    #[error("Connectivity Rule ID {0} is a built in rule, which cannot be added!")]
    BuiltInConnectivityRule(ConnectivityRuleIdentifier),
    #[error("Connectivity Rule ID {0} is not of the same kind as the connectivity rule given with it!")]
    MismatchedConnectivityRuleKind(ConnectivityRuleIdentifier),
    #[error("Cortical Voxel To Voxel Mapping already contains a Mapping Entry ID of {0}!")]
    CorticalMappingAlreadyContainsMappingEntryID(MappingEntryID),
    #[error("Cortical area {0} cannot hold the facts of a unit area: a sensor unit goes on a sensor area, and a motor unit on a motor area!")]
    UnitAreaOnWrongKindOfArea(CorticalIdentifier),
    #[error("An area of {unit:?}, area {area}, group {group} with this coding is already in the genome!")]
    UnitAreaPlaceTaken { unit: Unit, area: u8, group: u16 },
    #[error("The request for a unit was refused: {0}")]
    UnitRequestRefused(#[from] RequestError),
    #[error("Area {area} of the unit, of size {size:?}, has more voxels than the genome can count!")]
    UnitAreaTooLarge { area: u8, size: [u32; 3] },
    #[error("Memory area {0} has no slots for memory neurons!")]
    MemoryAreaHasNoSlots(CorticalIdentifier),
    #[error("Memory area {0} has more slots for memory neurons than can be numbered!")]
    MemoryAreaHasTooManySlots(CorticalIdentifier),
    #[error("Memory area {0} has a potential that is not a finite number!")]
    MemoryAreaPotentialNotFinite(CorticalIdentifier),
    #[error("Memory area {0} has a lifespan it cannot count (not a whole number, or too large), a lifespan of 0, or makes memories long-term at a lifespan of 0!")]
    MemoryAreaLifespanOutOfRange(CorticalIdentifier),
    #[error("Memory area {0} has a refractory or snooze period that is not a whole number of bursts!")]
    MemoryAreaPeriodNotWhole(CorticalIdentifier),
    #[error("Cortical area {0} has a linear layout, which has no voxels to map from or to!")]
    LinearAreaInVoxelMapping(CorticalIdentifier),
    #[error("Cortical area {0} is not a memory area, so it can't take a memory input!")]
    MemoryInputDestinationNotMemory(CorticalIdentifier),
    #[error("Cortical area {0} can't be its own memory input!")]
    MemoryInputIsOwnSource(CorticalIdentifier),
    #[error("Cortical area {0} is already an input of memory area {1}!")]
    MemoryInputExists(CorticalIdentifier, CorticalIdentifier),
    #[error("Cortical area {0} is a memory area, so it can't be the source of an ordinary mapping: it sends through learned mappings!")]
    MappingSourceIsMemory(CorticalIdentifier),
    #[error("Cortical area {0} is not a memory area, so it can't be the source of a learned mapping!")]
    LearnedMappingSourceNotMemory(CorticalIdentifier),
    #[error("Cortical area {0} already has a learned mapping to cortical area {1}!")]
    LearnedMappingExists(CorticalIdentifier, CorticalIdentifier),
    #[error("The learned mapping from cortical area {0} to cortical area {1} does not learn as memory connections do, which it must!")]
    LearnedMappingNotAssociative(CorticalIdentifier, CorticalIdentifier),
    #[error("The settings of the learned mapping from cortical area {0} to cortical area {1} are not possible: {2}!")]
    LearnedMappingSettingsRefused(CorticalIdentifier, CorticalIdentifier, SMV2VPlasticPropertiesError),
    #[error("Cortical area {0} is a memory area, so it can't have a replay twin!")]
    MemoryReplaySourceIsMemory(CorticalIdentifier),
    #[error("Cortical area {0} is not an Interconnect area, so it can't be a replay twin!")]
    MemoryReplayTwinNotInterconnect(CorticalIdentifier),
    #[error("Cortical area {0} is the source itself, so it can't be its own replay twin!")]
    MemoryReplayTwinIsSource(CorticalIdentifier),
    #[error("Replay twin {1} has another layout than its source {0}!")]
    MemoryReplayTwinLayoutDiffers(CorticalIdentifier, CorticalIdentifier),
    #[error("Cortical area {0} is the replay twin of something already!")]
    MemoryReplayTwinTaken(CorticalIdentifier),
    #[error("Memory area {0} has as many replay twins as it can hold!")]
    MemoryReplayTooManyTwins(CorticalIdentifier),
    #[error("Cortical area {0} is not an Interconnect area, so a twin can't be made from it!")]
    NewTwinSourceNotInterconnect(CorticalIdentifier),
    #[error("Cortical area {0} has a neuron model that has no leak besides its leak share!")]
    LeakNotOfThisNeuronModel(CorticalIdentifier),
    #[error("The leak settings of cortical area {0} are refused: {1}!")]
    LeakRefused(CorticalIdentifier, LeakRegulationError),
    #[error("Cortical area {0} is the driver a modulator made for itself, so it can only be added with its modulator!")]
    ModulatorDriverWithoutModulator(CorticalIdentifier),
    #[error("Cortical area {0} is the driver another modulator made for itself!")]
    ModulatorDriverIsOfAnother(CorticalIdentifier),
    #[error("Cortical area {0} has not the ID of a driver that a modulator made for itself!")]
    NotAModulatorDriver(CorticalIdentifier),
    #[error("Cortical area {0} can't be the driver of a modulator, as it is not one neuron without a rest, a limit or a pause of its own!")]
    ModulatorDriverNotPlain(CorticalIdentifier),
    #[error("Modulator ID {0} already exists and cannot be added again!")]
    CollidingModulatorID(ModulatorID),
    #[error("A modulator of the name {0} already exists!")]
    CollidingModulatorName(String),
    #[error("The list of modulators is refused: {0}!")]
    ModulatorListRefused(ModulatorListError),
    #[error("Cortical area {0} gives a reward to a connection that learns, so nothing that learns may end there!")]
    LearningIntoRewardDriver(CorticalIdentifier),
    #[error("Mapping Entry ID {0} does not exist between these areas!")]
    MissingMappingEntry(MappingEntryID),
    #[error("Cortical area {0} has no learned mapping to cortical area {1}!")]
    MissingLearnedMapping(CorticalIdentifier, CorticalIdentifier),
}

/// The kinds of modulators an area can list, which its neuron model says
pub(in crate::feagi_genome) fn modulator_kinds_of_area(id: &CorticalIdentifier, properties: &NMEnum<NMCorticalPropertiesTag>) -> &'static [ModulatorKind] {
    if CSTProcessingMemory::owns_cortical_identifier(id) {
        return feagi_legacy_memory::MODULATOR_KINDS;
    }
    match properties {
        NMEnum::FeagiLegacy(_) => feagi_legacy::MODULATOR_KINDS,
        _ => &[],
    }
}

/// Refuses neurogenesis with a leak setting that is not valid, which the engine would take unchecked
fn check_leak_of<FIQ: FeagiIndexQuantization>(id: CorticalIdentifier, neurogenesis: &CorticalTypedStorageOrGenerator<FIQ>) -> Result<(), GenomeBuilderError> {
    let properties = neurogenesis.copy_neurogenesis_as_generator::<FIQ>().copy_editable_cortical_properties();
    let NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties)) = properties else { return Ok(()) };
    let constant_leak = properties.cortical_properties.constant_leak.quant_to_f32();
    let homeostat = properties.cortical_properties.homeostat;
    let leak_share = properties.cortical_properties.leak_coefficient.quant_to_f32();
    // A leak that is only a share is refused if it is not finite, and else left as it is
    if constant_leak == 0.0 && homeostat.is_none() && leak_share.is_finite() {
        return Ok(());
    }
    LeakRegulationSettings { constant_leak, homeostat }.check(leak_share).map_err(|error| GenomeBuilderError::LeakRefused(id, error))
}

/// Whether this is what a modulator makes to be its driver: a single neuron that fires in every burst its input reaches its threshold
fn is_plain_modulator_driver<FIQ: FeagiIndexQuantization>(neurogenesis: &CorticalTypedStorageOrGenerator<FIQ>) -> bool {
    let is_one_neuron = match neurogenesis.get_layout_cortical_context::<FIQ>() {
        CorticalLayoutContextEnum::Voxel(dimensions) => dimensions.as_slice().iter().all(|side| side.quant_to_usize() == 1),
        CorticalLayoutContextEnum::Linear(_) => false,
    };
    let properties = neurogenesis.copy_neurogenesis_as_generator::<FIQ>().copy_editable_cortical_properties();
    is_one_neuron && has_no_timing_of_its_own(&properties)
}

/// Whether a neuron with these properties has no rest, limit or pause, which for the driver of a modulator belong to the modulator
pub(in crate::feagi_genome) fn has_no_timing_of_its_own(properties: &NMEnum<NMCorticalPropertiesTag>) -> bool {
    let NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties)) = properties else { return false };
    let properties = &properties.cortical_properties;
    properties.consecutive_fire_count_max == 0 && properties.snooze_period.quant_to_f32() == 0.0 && properties.refractory_period.quant_to_f32() == 0.0
}

fn unit_area_place_taken(unit_area: &UnitArea) -> GenomeBuilderError {
    GenomeBuilderError::UnitAreaPlaceTaken { unit: unit_area.unit(), area: unit_area.area(), group: unit_area.group() }
}

/// If two layouts are of the same kind and size
pub(in crate::feagi_genome) fn is_same_layout<FIQ: FeagiIndexQuantization>(first: &CorticalLayoutContextEnum<FIQ>, second: &CorticalLayoutContextEnum<FIQ>) -> bool {
    match (first, second) {
        (CorticalLayoutContextEnum::Linear(first), CorticalLayoutContextEnum::Linear(second)) => first == second,
        (CorticalLayoutContextEnum::Voxel(first), CorticalLayoutContextEnum::Voxel(second)) => first == second,
        _ => false,
    }
}

/// If the kind of rule the ID names is the kind the container holds
fn connectivity_rule_id_matches_container<FIQ: FeagiIndexQuantization>(
    id: &ConnectivityRuleIdentifier,
    container: &ConnectivityRuleMappingContainerEnum<FIQ>,
) -> bool {
    match container {
        ConnectivityRuleMappingContainerEnum::AllToAll(_) => matches!(id, ConnectivityRuleIdentifier::AllToAll),
        ConnectivityRuleMappingContainerEnum::AllToVoxel(_) => matches!(id, ConnectivityRuleIdentifier::AllToVoxel(_)),
        ConnectivityRuleMappingContainerEnum::Pattern(_) => matches!(id, ConnectivityRuleIdentifier::Pattern(_)),
        ConnectivityRuleMappingContainerEnum::KnownList(_) => matches!(id, ConnectivityRuleIdentifier::KnownList(_)),
        ConnectivityRuleMappingContainerEnum::SingleVoxelMap(_) => matches!(id, ConnectivityRuleIdentifier::SingleVoxel(_)),
        ConnectivityRuleMappingContainerEnum::VoxelToAll(_) => matches!(id, ConnectivityRuleIdentifier::VoxelToAll(_)),
        ConnectivityRuleMappingContainerEnum::Vector(_) => matches!(id, ConnectivityRuleIdentifier::Vector(_)),
        ConnectivityRuleMappingContainerEnum::Projector(_) => matches!(id, ConnectivityRuleIdentifier::Projector),
        ConnectivityRuleMappingContainerEnum::TransposeXY(_) => matches!(id, ConnectivityRuleIdentifier::TransposeXY),
        ConnectivityRuleMappingContainerEnum::TransposeYZ(_) => matches!(id, ConnectivityRuleIdentifier::TransposeYZ),
        ConnectivityRuleMappingContainerEnum::TransposeXZ(_) => matches!(id, ConnectivityRuleIdentifier::TransposeXZ),
        ConnectivityRuleMappingContainerEnum::LastToFirst(_) => matches!(id, ConnectivityRuleIdentifier::LastToFirst),
        ConnectivityRuleMappingContainerEnum::FirstToLast(_) => matches!(id, ConnectivityRuleIdentifier::FirstToLast),
        ConnectivityRuleMappingContainerEnum::Sweeper(_) => matches!(id, ConnectivityRuleIdentifier::Sweeper),
        ConnectivityRuleMappingContainerEnum::Tile(_) => matches!(id, ConnectivityRuleIdentifier::Tile),
        ConnectivityRuleMappingContainerEnum::RotatorZ(_) => matches!(id, ConnectivityRuleIdentifier::RotatorZ),
        ConnectivityRuleMappingContainerEnum::Randomizer(_) => matches!(id, ConnectivityRuleIdentifier::Randomizer(_)),
    }
}

// TODO move this?

#[derive(Clone, Debug, Default)]
pub enum BrainRegionIDBuilder {
    /// Randomize the region ID and the ancestry ID separately
    RandomizeBothSeparately,
    /// Randomize both to the same UUID
    #[default]
    RandomizeBothSame,
    /// define a specific Ancestry ID, but randomize the region ID itself
    SpecificAncestry(BrainRegionAncestryID),
    /// Define a specific brain region ID and an ancestry ID
    Specific(BrainRegionID, BrainRegionAncestryID),
}

impl BrainRegionIDBuilder {
    pub fn into_ids(self) -> (BrainRegionID, BrainRegionAncestryID) {
        match self {
            BrainRegionIDBuilder::RandomizeBothSeparately => (BrainRegionID::new_now(), BrainRegionAncestryID::new_now()),
            BrainRegionIDBuilder::RandomizeBothSame => {
                let id = BrainRegionID::new_now();
                (id.clone(), id.into())
            }
            BrainRegionIDBuilder::SpecificAncestry(ancestry) => (BrainRegionID::new_now(), ancestry),
            BrainRegionIDBuilder::Specific(id, ancestry) => (id, ancestry),
        }
    }
}

#[cfg(test)]
pub(in crate::feagi_genome) mod tests;
#[cfg(test)]
mod modulator_tests;
