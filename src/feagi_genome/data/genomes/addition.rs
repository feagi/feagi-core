//! Making a stored genome (a block) fit a running one: renaming, filtering and moving. No engine is asked anything

use crate::feagi_genome::basis::brain_region::BrainRegionID;
use crate::feagi_genome::basis::brain_region_ports::RegionPorts;
use crate::feagi_genome::basis::brain_region_ports::PortSizes;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNGSTD;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierParseError};
use crate::feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::feagi_genome::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::feagi_genome::basis::cortical_area::processing::modulator_driver::CSTProcessingModulatorDriver;
use crate::feagi_genome::basis::cortical_area::CorticalSubType;
use crate::feagi_genome::basis::cortical_mapping::learned_mapping::{CorticalMappingLearnedMapping, CorticalMappingLearnedMappingIdentifier};
use crate::feagi_genome::basis::cortical_mapping::memory_input::{CorticalMappingMemoryInput, CorticalMappingMemoryInputIdentifier};
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{
    ConnectivityRuleIdentifier, ConnectivityRuleMappingContainerEnum, UserDefinedConnectivityRuleID,
};
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::container::{CorticalMappingEntryContainer, CorticalMappingVoxelToVoxelContainer};
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::CorticalMappingVoxelToVoxelIdentifier;
use crate::feagi_genome::basis::modulator::ModulatorID;
use crate::feagi_genome::data::containers::brain_region::{BrainRegionContainer, BrainRegionHierarchyContextInner};
use crate::feagi_genome::data::containers::cortical_area::CorticalAreaContainer;
use crate::feagi_genome::data::containers::modulator::{acts_on_mappings, check_modulator_list, ModulatorContainer, ModulatorListError};
use crate::feagi_genome::data::containers::{GenomeObjectCoordinate3D, GenomeObjectMetadata, GenomeObjectPositioning};
use crate::feagi_genome::data::genomes::designer::{free_position, remake_synapses, InsertParts};
use crate::feagi_genome::data::genomes::genome_builder::{is_same_layout, modulator_kinds_of_area};
use crate::feagi_genome::data::genomes::storage::sealed::GenesisDensityGeneratorOnly;
use crate::feagi_genome::data::genomes::storage::{GenomeStorage, GenomeStorageLite};
use crate::basis::feagi_warn;
use crate::basis::observability::component;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_basis::modulation::ModulatorKind;
use crate::feagi_connectome::connectome_basis::neuron_layout::CorticalLayoutContextEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMCorticalPropertiesTag;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisGeneratorTag;
use crate::feagi_genome::genome_worker::genome_load::engine_runs;
use crate::feagi_io_units::UnitArea;
use std::collections::{HashMap, HashSet};

type Area<FIQ> = CorticalAreaContainer<FIQ, NMNeurogenesisGeneratorTag<FIQ>>;
type Mapping<FIQ> = CorticalMappingVoxelToVoxelContainer<FIQ, SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>;
type Entry<FIQ> = CorticalMappingEntryContainer<FIQ, SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>;
type Region = BrainRegionContainer<BrainRegionHierarchyContextInner>;
type RegionIds = HashMap<BrainRegionID, BrainRegionID>;
type Rules<FIQ> = HashMap<ConnectivityRuleIdentifier, ConnectivityRuleMappingContainerEnum<FIQ>>;

/// Where and how a block is added: the title names the new region, the origin is its position, and a block cut from this brain uses its
/// modulators
#[derive(Debug, Clone)]
pub(in crate::feagi_genome) struct AdditionRequest {
    pub title: String,
    pub origin: GenomeObjectCoordinate3D,
    pub parent_region: BrainRegionID,
    pub new_region: BrainRegionID,
    pub from_this_brain: bool,
}

/// What preparing needs to know of an area of the running genome
pub(in crate::feagi_genome) struct RunningArea<FIQ: FeagiIndexQuantization> {
    pub unit_area: Option<UnitArea>,
    pub layout: CorticalLayoutContextEnum<FIQ>,
}

/// What preparing needs to know of the running genome
pub(in crate::feagi_genome) struct RunningGenome<'a, FIQ: FeagiIndexQuantization> {
    pub root: BrainRegionID,
    pub inner_regions: HashSet<BrainRegionID>,
    pub areas: HashMap<CorticalIdentifier, RunningArea<FIQ>>,
    pub rules: HashMap<ConnectivityRuleIdentifier, &'a ConnectivityRuleMappingContainerEnum<FIQ>>,
    pub modulators: &'a HashMap<ModulatorID, ModulatorContainer>,
    pub taken_positions: HashSet<GenomeObjectCoordinate3D>,
}

/// What an addition brings. A connection is a pair of areas, counted once whatever connects them. Used areas are those the brain had,
/// without drivers of modulators
#[derive(Debug, Default)]
pub(in crate::feagi_genome) struct AdditionReport {
    pub added_areas: Vec<CorticalIdentifier>,
    pub areas_of_block: usize,
    pub new_area_ids: Vec<CorticalIdentifier>,
    pub used_areas: Vec<CorticalIdentifier>,
    pub connections_added: usize,
    pub connections_left_out: usize,
    pub rules_added: usize,
    pub rules_already_there: usize,
    pub sub_regions: u32,
    pub modulators_added: u32,
    pub notices: Vec<String>,
    /// Names of the areas that are on a port list but were not added
    pub dropped_ports: Vec<String>,
}

/// False for a neuron model that would panic the neural engine at its first burst
pub(in crate::feagi_genome) fn engine_can_run(properties: &NMEnum<NMCorticalPropertiesTag>) -> bool {
    match properties {
        NMEnum::ExclusivePower(quantized) => matches!(quantized, NMExclusivePowerQuantEnum::Float32(_)),
        NMEnum::ExclusiveDeath(_) => false,
        _ => true,
    }
}

/// Why a block can't be added. All are found before anything changes
#[derive(Debug, thiserror::Error)]
pub(in crate::feagi_genome) enum AdditionError {
    #[error("Brain region {0} is not in this genome")]
    UnknownParent(BrainRegionID),
    #[error("Brain region {0} is in this genome already")]
    RegionIdTaken(BrainRegionID),
    #[error("{0} would be placed out of range")]
    PositionOutOfRange(String),
    #[error("Cortical area ID {0} is taken")]
    AreaIdTaken(CorticalIdentifier),
    #[error(transparent)]
    InvalidCorticalID(#[from] CorticalIdentifierParseError),
    #[error("The neural engine can't run cortical area {0}")]
    AreaNotRunnable(String),
    #[error("The block has no brain region {0} below its root")]
    UnknownRegion(BrainRegionID),
    #[error("The block names a twin or driver, {0}, that it does not have")]
    UnknownArea(CorticalIdentifier),
    #[error("The block uses a connectivity rule, {0}, that it does not have")]
    UnknownRule(ConnectivityRuleIdentifier),
    #[error("A list of modulators is refused: {0}")]
    ModulatorList(#[from] ModulatorListError),
    #[error("The brain would have more cortical areas than can be numbered")]
    TooManyAreas,
    #[error("The brain would have more neurons than can be numbered")]
    TooManyNeurons,
}

/// Where an area of the block is in the brain afterwards
#[derive(Clone, Copy)]
struct Target {
    id: CorticalIdentifier,
    is_added: bool,
}

/// The block's modulators: their IDs in the brain, those to add, and the drivers of the brain that stand in for block drivers
struct Modulators {
    ids: HashMap<ModulatorID, ModulatorID>,
    added: HashMap<ModulatorID, ModulatorContainer>,
    stand_ins: HashMap<CorticalIdentifier, Option<CorticalIdentifier>>,
}

impl Modulators {
    /// The list with the brain's IDs, if all of it may act on something that takes the kinds `takes` says
    fn renamed(
        &self,
        list: &[ModulatorID],
        running: &HashMap<ModulatorID, ModulatorContainer>,
        takes: impl Fn(ModulatorKind) -> bool,
    ) -> Result<Vec<ModulatorID>, AdditionError> {
        let list = list
            .iter()
            .map(|id| self.ids.get(id).copied().ok_or(ModulatorListError::Unknown(*id)))
            .collect::<Result<Vec<_>, _>>()?;
        let kind_of = |id: &ModulatorID| running.get(id).or_else(|| self.added.get(id)).map(|modulator| modulator.settings.kind());
        check_modulator_list(&list, takes, kind_of)?;
        Ok(list)
    }
}

/// Makes the block fit the running genome. Its refresh rate and the ports of its root are not taken over
pub(in crate::feagi_genome) fn prepare_addition<FIQ: FeagiIndexQuantization>(
    block: GenomeStorageLite<FIQ>,
    running: &RunningGenome<'_, FIQ>,
    request: &AdditionRequest,
) -> Result<(InsertParts<FIQ, GenesisDensityGeneratorOnly>, AdditionReport), AdditionError> {
    // Taken apart, so that a new part of a genome doesn't compile until it is added here
    let GenomeStorage {
        target_frequency: _,
        root_brain_region,
        inner_brain_regions,
        cortical_areas,
        connectivity_rules,
        mappings_voxel_to_voxel,
        memory_inputs,
        learned_mappings,
        modulators,
        unit_owners: _,
        owner_scope: _,
        learned: _,
    } = block;
    let block_root = *root_brain_region.get_root_id();

    let is_region = |id: &BrainRegionID| *id == running.root || running.inner_regions.contains(id);
    if !is_region(&request.parent_region) {
        return Err(AdditionError::UnknownParent(request.parent_region));
    }
    if is_region(&request.new_region) {
        return Err(AdditionError::RegionIdTaken(request.new_region));
    }

    let mut report = AdditionReport {
        areas_of_block: cortical_areas.len(),
        ..Default::default()
    };
    let modulators = plan_modulators(modulators, &cortical_areas, block_root, running, request, &mut report.notices);
    let targets = plan_areas(&cortical_areas, &modulators, running, &mut report)?;
    let of_block: HashMap<CorticalIdentifier, (String, CorticalLayoutContextEnum<FIQ>)> = cortical_areas
        .iter()
        .map(|(id, area)| (*id, (area.metadata.name.clone(), area.neurogenesis.get_layout_cortical_context::<FIQ>())))
        .collect();

    let root_description = root_brain_region.metadata.description.clone();
    let (mut regions, region_ids) = plan_regions::<FIQ>(inner_brain_regions, block_root, root_description, request)?;
    report.sub_regions = u32::try_from(regions.len() - 1).unwrap_or(u32::MAX);
    for region in regions.values_mut() {
        region.ports = renamed_ports(&region.ports, &targets, &of_block, &mut report.dropped_ports);
    }

    let mut areas = HashMap::new();
    // In the order of the block's IDs, so that areas asked for at one position are moved apart the same way every time
    let mut in_order: Vec<_> = cortical_areas.into_iter().collect();
    in_order.sort_unstable_by_key(|(id, _)| id.to_bytes());
    let mut taken = running.taken_positions.clone();
    for (block_id, mut area) in in_order {
        let Some(&target) = targets.get(&block_id).filter(|target| target.is_added) else {
            continue;
        };
        let is_own_driver = CSTProcessingModulatorDriver::owns_cortical_identifier(&target.id);
        area.parent_region = if matches!(block_id, CorticalIdentifier::Processing(_)) && !is_own_driver {
            *region_ids
                .get(&area.parent_region)
                .ok_or(AdditionError::UnknownRegion(area.parent_region))?
        } else {
            running.root
        };
        let out_of_range = || AdditionError::PositionOutOfRange(area.metadata.name.clone());
        let asked = moved(area.positioning.position_3d, request.origin).ok_or_else(out_of_range)?;
        let width = match area.neurogenesis.get_layout_cortical_context::<FIQ>() {
            CorticalLayoutContextEnum::Voxel(dimensions) => {
                i64::try_from(dimensions.as_slice()[0].quant_to_u64_unchecked()).map_err(|_| out_of_range())?
            }
            CorticalLayoutContextEnum::Linear(_) => 1,
        };
        area.positioning.position_3d = free_position(asked, width, &taken);
        taken.insert(area.positioning.position_3d);
        let properties = area.neurogenesis.copy_editable_cortical_properties();
        let kinds = modulator_kinds_of_area(&target.id, &properties);
        area.modulators = modulators.renamed(&area.modulators, running.modulators, |kind| kinds.contains(&kind))?;
        areas.insert(target.id, area);
    }

    // The running genome's area for an end of a connection, also one the block has no area for
    let end = |id: &CorticalIdentifier| {
        targets
            .get(id)
            .copied()
            .or_else(|| (running.areas.contains_key(id) && !modulators.stand_ins.contains_key(id)).then_some(Target { id: *id, is_added: false }))
    };
    // An area the brain already had keeps its own outgoing connections
    let added_source = |id: &CorticalIdentifier| targets.get(id).copied().filter(|target| target.is_added);

    let mut rules = RulePlan {
        block: &connectivity_rules,
        running,
        planned: HashMap::new(),
        added: HashMap::new(),
        already_there: HashSet::new(),
    };
    // By the block's IDs. Connections from an area that is not added are not counted
    let mut added_pairs = HashSet::new();
    let mut left_pairs = HashSet::new();
    let mut mappings = HashMap::new();
    for (pair, mapping) in mappings_voxel_to_voxel {
        let Some(source) = added_source(&pair.source) else {
            continue;
        };
        let Some(destination) = end(&pair.destination) else {
            left_pairs.insert((pair.source, pair.destination));
            continue;
        };
        // None for an area the block has, with the layout the brain's area has too
        let other_layout = running.areas.get(&destination.id).map(|existing| &existing.layout).filter(|existing| {
            !destination.is_added
                && !of_block
                    .get(&pair.destination)
                    .is_some_and(|(_, layout)| is_same_layout(layout, existing))
        });
        let mut entries = HashMap::new();
        for (entry_id, entry) in mapping.into_mappings() {
            let (rule_id, differs) = rules.plan(entry.connectivity_rule_id())?;
            let list = modulators.renamed(entry.modulators(), running.modulators, acts_on_mappings)?;
            let delay = entry.delay();
            let mut synapses = entry.into_synapse_model_parameters();
            if differs || other_layout.is_some() {
                let to = other_layout.or_else(|| of_block.get(&pair.destination).map(|(_, layout)| layout));
                let to = to.or_else(|| running.areas.get(&destination.id).map(|area| &area.layout));
                let remade = to.and_then(|to| remake_synapses(&of_block[&pair.source].1, to, rule_id, rules.get(&rule_id)?, &synapses));
                let Some(remade) = remade else {
                    left_pairs.insert((pair.source, pair.destination));
                    continue;
                };
                synapses = remade;
            }
            rules.keep(rule_id);
            entries.insert(entry_id, Entry::<FIQ>::new(rule_id, synapses, delay, list));
        }
        if !entries.is_empty() {
            added_pairs.insert((pair.source, pair.destination));
            let (source, destination) = (source.id, destination.id);
            let id = CorticalMappingVoxelToVoxelIdentifier { source, destination };
            mappings.insert(id, Mapping::<FIQ>::new(entries));
        }
    }

    let mut inputs: HashMap<CorticalMappingMemoryInputIdentifier, CorticalMappingMemoryInput> = HashMap::new();
    for (id, input) in memory_inputs {
        let Some(source) = added_source(&id.source) else {
            continue;
        };
        let Some(memory) = end(&id.memory) else {
            left_pairs.insert((id.source, id.memory));
            continue;
        };
        let twin = match input.twin {
            Some(twin) => Some(targets.get(&twin).ok_or(AdditionError::UnknownArea(twin))?.id),
            None => None,
        };
        added_pairs.insert((id.source, id.memory));
        let (source, memory) = (source.id, memory.id);
        inputs.insert(
            CorticalMappingMemoryInputIdentifier { source, memory },
            CorticalMappingMemoryInput { twin },
        );
    }

    let mut learned: HashMap<CorticalMappingLearnedMappingIdentifier, CorticalMappingLearnedMapping> = HashMap::new();
    for (id, mut mapping) in learned_mappings {
        let Some(source) = added_source(&id.source) else {
            continue;
        };
        let Some(destination) = end(&id.destination) else {
            left_pairs.insert((id.source, id.destination));
            continue;
        };
        mapping.modulators = modulators.renamed(&mapping.modulators, running.modulators, acts_on_mappings)?;
        added_pairs.insert((id.source, id.destination));
        let (source, destination) = (source.id, destination.id);
        learned.insert(CorticalMappingLearnedMappingIdentifier { source, destination }, mapping);
    }

    let mut added_modulators = modulators.added;
    for modulator in added_modulators.values_mut() {
        if let Some(driver) = modulator.driver {
            modulator.driver = Some(end(&driver).ok_or(AdditionError::UnknownArea(driver))?.id);
        }
    }

    check_numbers(&areas, running)?;
    report.connections_added = added_pairs.len();
    report.connections_left_out = left_pairs.difference(&added_pairs).count();
    report.added_areas = areas.keys().copied().collect();
    let is_new_id =
        |id: &CorticalIdentifier| CSTProcessingInterconnect::owns_cortical_identifier(id) || CSTProcessingMemory::owns_cortical_identifier(id);
    report.new_area_ids = report.added_areas.iter().copied().filter(is_new_id).collect();
    report.rules_added = rules.added.len();
    report.rules_already_there = rules.already_there.len();
    report.modulators_added = u32::try_from(added_modulators.len()).unwrap_or(u32::MAX);

    Ok((
        InsertParts {
            inner_brain_regions: regions,
            connectivity_rules: rules.added,
            cortical_areas: areas,
            mappings_voxel_to_voxel: mappings,
            memory_inputs: inputs,
            learned_mappings: learned,
            modulators: added_modulators,
        },
        report,
    ))
}

impl<FIQ: FeagiIndexQuantization> GenomeStorageLite<FIQ> {
    /// The port areas of the region that becomes the new one when this block is added
    pub(in crate::feagi_genome) fn port_sizes(&self) -> PortSizes {
        let root = *self.root_brain_region.get_root_id();
        let mut below_root = self.inner_brain_regions.values().filter(|region| region.hierarchy.parent_region == root);
        // More than one region gets a new one above them, which has no ports
        let ports = match (below_root.next(), below_root.next()) {
            (Some(top), None) => Some(&top.ports),
            _ => None,
        };
        let sizes = |ports: &[CorticalIdentifier]| {
            ports
                .iter()
                .filter_map(|id| self.cortical_areas.get(id))
                .filter_map(|area| match area.neurogenesis.get_layout_cortical_context::<FIQ>() {
                    CorticalLayoutContextEnum::Voxel(dimensions) => {
                        Some([0, 1, 2].map(|axis| u32::try_from(dimensions.as_slice()[axis].quant_to_u64_unchecked()).unwrap_or(u32::MAX)))
                    }
                    _ => None,
                })
                .collect()
        };
        PortSizes {
            inputs: sizes(ports.map(RegionPorts::inputs).unwrap_or_default()),
            outputs: sizes(ports.map(RegionPorts::outputs).unwrap_or_default()),
        }
    }
}

/// Which modulators of the block the brain has already, and new IDs and free names for the others
fn plan_modulators<FIQ: FeagiIndexQuantization>(
    block: HashMap<ModulatorID, ModulatorContainer>,
    areas: &HashMap<CorticalIdentifier, Area<FIQ>>,
    block_root: BrainRegionID,
    running: &RunningGenome<'_, FIQ>,
    request: &AdditionRequest,
    notices: &mut Vec<String>,
) -> Modulators {
    let mut planned = Modulators {
        ids: HashMap::new(),
        added: HashMap::new(),
        stand_ins: HashMap::new(),
    };
    let running_names: HashSet<&str> = running.modulators.values().map(|modulator| modulator.name.as_str()).collect();
    let mut taken: HashSet<String> = running_names.iter().map(|name| name.to_string()).collect();
    taken.extend(block.values().map(|modulator| modulator.name.clone()));
    let mut block: Vec<(ModulatorID, ModulatorContainer)> = block.into_iter().collect();
    block.sort_by(|(_, left), (_, right)| left.name.cmp(&right.name));

    for (block_id, mut modulator) in block {
        if let Some(existing) = running.modulators.get(&block_id).filter(|_| request.from_this_brain) {
            planned.ids.insert(block_id, block_id);
            // A driver that is a member of a region of the block is an area of the block like any other
            let is_stood_for = |driver: &CorticalIdentifier| {
                CSTProcessingModulatorDriver::owns_cortical_identifier(driver)
                    || areas.get(driver).is_some_and(|area| area.parent_region == block_root)
            };
            if let Some(driver) = modulator.driver.filter(is_stood_for) {
                // With no driver in the brain to stand in for it, an own driver is left out
                if existing.driver.is_some() || CSTProcessingModulatorDriver::owns_cortical_identifier(&driver) {
                    planned.stand_ins.insert(driver, existing.driver);
                }
            }
            notices.push(format!("Reused existing modulator '{}'; host settings apply.", existing.name));
            continue;
        }
        if running_names.contains(modulator.name.as_str()) {
            let renamed = free_name(&modulator.name, &request.title, &taken);
            let name = &modulator.name;
            notices.push(format!(
                "Renamed modulator '{name}' to '{renamed}' because it already exists in this brain."
            ));
            taken.insert(renamed.clone());
            modulator.name = renamed;
        }
        let mut id = ModulatorID::new_random();
        while running.modulators.contains_key(&id) || planned.added.contains_key(&id) {
            id = ModulatorID::new_random();
        }
        planned.ids.insert(block_id, id);
        planned.added.insert(id, modulator);
    }
    planned
}

/// `<name> (<title>)`, then with ` 2`, ` 3` and so on, as the first one that is free
fn free_name(base: &str, title: &str, taken: &HashSet<String>) -> String {
    let title = title.trim();
    let title = if title.is_empty() { "imported" } else { title };
    let first = format!("{base} ({title})");
    let mut name = first.clone();
    let mut number = 2u32;
    while taken.contains(&name) {
        name = format!("{first} {number}");
        number += 1;
    }
    name
}

/// Sensor and motor areas are matched by place, custom, memory and driver areas are new, all others are matched by ID
fn plan_areas<FIQ: FeagiIndexQuantization>(
    block: &HashMap<CorticalIdentifier, Area<FIQ>>,
    modulators: &Modulators,
    running: &RunningGenome<'_, FIQ>,
    report: &mut AdditionReport,
) -> Result<HashMap<CorticalIdentifier, Target>, AdditionError> {
    let mut targets = HashMap::new();
    let mut new_ids = HashSet::new();
    for (block_id, area) in block {
        let is_custom = matches!(block_id, CorticalIdentifier::Processing(_));
        let stand_in = modulators.stand_ins.get(block_id);
        if stand_in == Some(&None) {
            continue;
        }
        let existing = if let Some(stand_in) = stand_in {
            *stand_in
        } else if let Some(unit_area) = &area.unit_area {
            let takes_place = |other: &RunningArea<FIQ>| other.unit_area.is_some_and(|other| other.occupies_same_place(unit_area));
            running.areas.iter().find(|(_, other)| takes_place(other)).map(|(id, _)| *id)
        } else {
            (!is_custom && running.areas.contains_key(block_id)).then_some(*block_id)
        };
        if let Some(id) = existing {
            // As in staging's reply, which passes over drivers
            if stand_in.is_none() {
                report.used_areas.push(id);
            }
            targets.insert(*block_id, Target { id, is_added: false });
            continue;
        }

        let properties = area.neurogenesis.copy_editable_cortical_properties();
        if !engine_runs(properties.kind()) {
            return Err(AdditionError::AreaNotRunnable(area.metadata.name.clone()));
        }
        let id = if CSTProcessingInterconnect::owns_cortical_identifier(block_id) {
            CSTProcessingInterconnect::wrap_cortical_identifier_from_data_and_context((), &CorticalIDInnerRNGSTD)?
        } else if CSTProcessingMemory::owns_cortical_identifier(block_id) {
            CSTProcessingMemory::wrap_cortical_identifier_from_data_and_context((), &CorticalIDInnerRNGSTD)?
        } else if CSTProcessingModulatorDriver::owns_cortical_identifier(block_id) {
            CSTProcessingModulatorDriver::wrap_cortical_identifier_from_data_and_context((), &CorticalIDInnerRNGSTD)?
        } else {
            *block_id
        };
        if running.areas.contains_key(&id) || !new_ids.insert(id) {
            return Err(AdditionError::AreaIdTaken(id));
        }
        targets.insert(*block_id, Target { id, is_added: true });
    }
    Ok(targets)
}

/// The one region below the block's root, or a new one for all of them, becomes the new region. Also gives the new ID of every block region
fn plan_regions<FIQ: FeagiIndexQuantization>(
    mut block: HashMap<BrainRegionID, Region>,
    block_root: BrainRegionID,
    root_description: String,
    request: &AdditionRequest,
) -> Result<(HashMap<BrainRegionID, Region>, RegionIds), AdditionError> {
    let records = block.iter().map(|(id, region)| ((), id, region)).collect();
    GenomeStorageLite::<FIQ>::inner_regions_parents_first(&block_root, records).map_err(AdditionError::UnknownRegion)?;
    let below_root: Vec<BrainRegionID> = block
        .iter()
        .filter(|(_, region)| region.hierarchy.parent_region == block_root)
        .map(|(id, _)| *id)
        .collect();
    let top = (below_root.len() == 1).then(|| below_root[0]);
    let mut ids = HashMap::from([(block_root, request.new_region)]);
    ids.extend(block.keys().map(|id| {
        let own = top.filter(|top| top == id).map(|_| request.new_region);
        (*id, own.unwrap_or_else(BrainRegionID::new_now))
    }));

    let top = top.and_then(|id| block.remove(&id));
    let mut regions = HashMap::new();
    for (id, mut region) in block {
        region.hierarchy.parent_region = ids[&region.hierarchy.parent_region];
        let position = &mut region.hierarchy.positioning.position_3d;
        *position = moved(*position, request.origin).ok_or_else(|| AdditionError::PositionOutOfRange(region.metadata.name.clone()))?;
        regions.insert(ids[&id], region);
    }

    let mut new_region = top.unwrap_or_else(|| {
        let metadata = GenomeObjectMetadata::new(String::new(), root_description);
        BrainRegionContainer::new_inner(
            request.new_region.into(),
            metadata,
            GenomeObjectPositioning::default(),
            request.parent_region,
        )
    });
    new_region.metadata.name = request.title.clone();
    new_region.hierarchy.parent_region = request.parent_region;
    // Its 2D position is zero, whatever the block's region had
    new_region.hierarchy.positioning = GenomeObjectPositioning {
        position_3d: request.origin,
        ..Default::default()
    };
    regions.insert(request.new_region, new_region);
    Ok((regions, ids))
}

/// The ports with the new IDs. Those of areas that are not added go
fn renamed_ports(
    ports: &RegionPorts,
    targets: &HashMap<CorticalIdentifier, Target>,
    of_block: &HashMap<CorticalIdentifier, (String, impl Sized)>,
    dropped: &mut Vec<String>,
) -> RegionPorts {
    let mut new_id = |area: &CorticalIdentifier| {
        let added = targets.get(area).filter(|target| target.is_added).map(|target| target.id);
        if added.is_none() {
            let name = of_block.get(area).map(|(name, _)| name.clone()).unwrap_or_else(|| area.to_string());
            if !dropped.contains(&name) {
                dropped.push(name);
            }
        }
        added
    };
    let inputs = ports.inputs().iter().filter_map(&mut new_id).collect();
    let outputs = ports.outputs().iter().filter_map(&mut new_id).collect();
    let signals = ports
        .signals()
        .iter()
        .filter_map(|(area, signal)| Some((new_id(area)?, *signal)))
        .collect();
    RegionPorts::new(inputs, outputs, signals)
}

fn moved(position: GenomeObjectCoordinate3D, origin: GenomeObjectCoordinate3D) -> Option<GenomeObjectCoordinate3D> {
    let ([x, y, z], [by_x, by_y, by_z]) = (*position.as_data_slice(), *origin.as_data_slice());
    Some(GenomeObjectCoordinate3D::new_from_array([
        x.checked_add(by_x)?,
        y.checked_add(by_y)?,
        z.checked_add(by_z)?,
    ]))
}

/// The brain's rules for the block's, by name. Only rules that a connection keeps are added
struct RulePlan<'a, FIQ: FeagiIndexQuantization> {
    block: &'a Rules<FIQ>,
    running: &'a RunningGenome<'a, FIQ>,
    /// By the block's ID: the ID in the brain, and whether the brain's rule differs from the block's
    planned: HashMap<ConnectivityRuleIdentifier, (ConnectivityRuleIdentifier, bool)>,
    /// A rule goes in with the first connection that keeps it
    added: Rules<FIQ>,
    already_there: HashSet<ConnectivityRuleIdentifier>,
}

impl<FIQ: FeagiIndexQuantization> RulePlan<'_, FIQ> {
    fn plan(&mut self, id: ConnectivityRuleIdentifier) -> Result<(ConnectivityRuleIdentifier, bool), AdditionError> {
        if let Some(planned) = self.planned.get(&id) {
            return Ok(*planned);
        }
        let rule = self.block.get(&id).ok_or(AdditionError::UnknownRule(id))?;
        let planned = match self.running.rules.iter().find(|(_, other)| other.get_name() == rule.get_name()) {
            Some((other_id, other)) => {
                let differs = !is_same_rule(rule, other);
                if differs {
                    feagi_warn!(
                        component::GENOME,
                        "The added block has another connectivity rule named {} than the brain, whose rule is used",
                        rule.get_name()
                    );
                }
                (*other_id, differs)
            }
            None => {
                let mut new_id = id;
                // A built-in rule is in every brain under its own ID
                while self.running.rules.contains_key(&new_id) && !new_id.is_built_in_connectivity_rule() {
                    new_id = with_new_id(new_id);
                }
                (new_id, false)
            }
        };
        self.planned.insert(id, planned);
        Ok(planned)
    }

    /// The rule that has this ID in the brain afterwards
    fn get(&self, id: &ConnectivityRuleIdentifier) -> Option<&ConnectivityRuleMappingContainerEnum<FIQ>> {
        self.running.rules.get(id).copied().or_else(|| {
            let (old_id, _) = self.planned.iter().find(|(_, (new_id, _))| new_id == id)?;
            self.block.get(old_id)
        })
    }

    /// Notes that a connection uses the rule of this ID
    fn keep(&mut self, id: ConnectivityRuleIdentifier) {
        if self.running.rules.contains_key(&id) {
            self.already_there.insert(id);
        } else if let Some(rule) = self.get(&id).cloned() {
            self.added.insert(id, rule);
        }
    }
}

/// Whether two rules connect alike. Their descriptions do not count
fn is_same_rule<FIQ: FeagiIndexQuantization>(
    first: &ConnectivityRuleMappingContainerEnum<FIQ>,
    second: &ConnectivityRuleMappingContainerEnum<FIQ>,
) -> bool {
    let bytes = |rule: &ConnectivityRuleMappingContainerEnum<FIQ>| {
        let mut rule = rule.clone();
        if let Some(metadata) = rule.edit_metadata() {
            metadata.description.clear();
        }
        postcard::to_allocvec(&rule).ok()
    };
    bytes(first) == bytes(second)
}

/// Another ID of the same kind of rule. A built-in rule has no other
fn with_new_id(id: ConnectivityRuleIdentifier) -> ConnectivityRuleIdentifier {
    use ConnectivityRuleIdentifier as Id;
    let new = UserDefinedConnectivityRuleID::new_random();
    match id {
        Id::AllToVoxel(_) => Id::AllToVoxel(new),
        Id::SingleVoxel(_) => Id::SingleVoxel(new),
        Id::VoxelToAll(_) => Id::VoxelToAll(new),
        Id::Vector(_) => Id::Vector(new),
        Id::Pattern(_) => Id::Pattern(new),
        Id::KnownList(_) => Id::KnownList(new),
        Id::Randomizer(_) => Id::Randomizer(new),
        built_in => built_in,
    }
}

/// Whether the engine can number the areas and neurons there are afterwards
fn check_numbers<FIQ: FeagiIndexQuantization>(
    added: &HashMap<CorticalIdentifier, Area<FIQ>>,
    running: &RunningGenome<'_, FIQ>,
) -> Result<(), AdditionError> {
    if added.len() + running.areas.len() > FIQ::CorticalAreaIndexCountQuant::QUANT_MAX_USIZE {
        return Err(AdditionError::TooManyAreas);
    }
    // None if there are none, or more than can be counted
    let count = |layout: &CorticalLayoutContextEnum<FIQ>| {
        let neurons = match layout {
            CorticalLayoutContextEnum::Voxel(dimensions) => {
                let mut sides = dimensions.as_slice().iter();
                sides.try_fold(1u64, |neurons, side| neurons.checked_mul(side.quant_to_u64_unchecked()))
            }
            CorticalLayoutContextEnum::Linear(neurons) => Some(neurons.quant_to_u64_unchecked()),
        };
        neurons.filter(|neurons| *neurons > 0)
    };
    let present = running.areas.values().filter_map(|area| count(&area.layout));
    let mut neurons = present.fold(0u64, u64::saturating_add);
    for area in added.values() {
        let more = count(&area.neurogenesis.get_layout_cortical_context::<FIQ>());
        neurons = more.and_then(|more| neurons.checked_add(more)).ok_or(AdditionError::TooManyNeurons)?;
    }
    if neurons > FIQ::NeuronIndexCountQuant::QUANT_MAX_USIZE as u64 {
        return Err(AdditionError::TooManyNeurons);
    }
    Ok(())
}
