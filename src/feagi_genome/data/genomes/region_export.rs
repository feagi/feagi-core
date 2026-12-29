//! Cutting one brain region, with all it needs, out of a stored genome

use crate::feagi_genome::basis::brain_region::BrainRegionID;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::cortical_mapping::learned_mapping::{CorticalMappingLearnedMapping, CorticalMappingLearnedMappingIdentifier};
use crate::feagi_genome::basis::cortical_mapping::memory_input::{CorticalMappingMemoryInput, CorticalMappingMemoryInputIdentifier};
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::container::CorticalMappingVoxelToVoxelContainer;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::CorticalMappingVoxelToVoxelIdentifier;
use crate::feagi_genome::basis::modulator::ModulatorID;
use crate::feagi_genome::data::containers::brain_region::{BrainRegionContainer, BrainRegionHierarchyContextInner};
use crate::feagi_genome::data::containers::cortical_area::CorticalAreaContainer;
use crate::feagi_genome::data::containers::modulator::ModulatorContainer;
use crate::feagi_genome::data::containers::GenomeObjectMetadata;
use crate::feagi_genome::data::genomes::genome_builder::BrainRegionIDBuilder;
use crate::feagi_genome::data::genomes::storage::{GenomeStorage, GenomeStorageLite};
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisGeneratorTag;
use std::collections::{HashMap, HashSet};

type Areas<FIQ> = HashMap<CorticalIdentifier, CorticalAreaContainer<FIQ, NMNeurogenesisGeneratorTag<FIQ>>>;
type Mappings<FIQ> =
    HashMap<CorticalMappingVoxelToVoxelIdentifier, CorticalMappingVoxelToVoxelContainer<FIQ, SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>>;
type MemoryInputs = HashMap<CorticalMappingMemoryInputIdentifier, CorticalMappingMemoryInput>;
type LearnedMappings = HashMap<CorticalMappingLearnedMappingIdentifier, CorticalMappingLearnedMapping>;

/// Why a region could not be cut out of a genome
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RegionExportError {
    #[error("Brain region {0} is not in the genome")]
    UnknownRegion(BrainRegionID),
}

impl<FIQ: FeagiIndexQuantization> GenomeStorageLite<FIQ> {
    /// The genome of one region: it and all below it under a new root, with what they need. The root's ID gives the whole genome.
    pub fn into_region(self, region: &BrainRegionID) -> Result<Self, RegionExportError> {
        // An export has no owners
        if region == self.get_root_brain_region_id() {
            return Ok(self.without_owners());
        }
        // Taken apart, so that a new part of a genome doesn't compile until it is cut here
        let GenomeStorage {
            target_frequency,
            root_brain_region: _,
            mut inner_brain_regions,
            mut cortical_areas,
            mut connectivity_rules,
            mut mappings_voxel_to_voxel,
            mut memory_inputs,
            mut learned_mappings,
            mut modulators,
            unit_owners: _,
            owner_scope: _,
            learned: _,
        } = self;

        let (root_id, ancestor_id) = BrainRegionIDBuilder::default().into_ids();
        let top = inner_brain_regions.get_mut(region).ok_or(RegionExportError::UnknownRegion(*region))?;
        top.hierarchy.parent_region = root_id;
        let metadata = GenomeObjectMetadata::new(top.metadata.name.clone(), String::new());

        let branch = branch_of(&inner_brain_regions, *region);
        inner_brain_regions.retain(|id, _| branch.contains(id));
        let members: HashSet<CorticalIdentifier> = cortical_areas
            .iter()
            .filter(|(_, area)| branch.contains(&area.parent_region))
            .map(|(id, _)| *id)
            .collect();

        let (used_modulators, mut kept) = needed(&members, &modulators, &cortical_areas, &mappings_voxel_to_voxel, &learned_mappings);
        modulators.retain(|id, _| used_modulators.contains(id));
        let dropped = drop_orphan_twins(&mut kept, &memory_inputs);
        for modulator in modulators.values_mut() {
            modulator.driver = modulator.driver.filter(|driver| !dropped.contains(driver));
        }
        for region in inner_brain_regions.values_mut() {
            dropped.iter().for_each(|twin| region.ports.forget_area(twin));
        }
        cortical_areas.retain(|id, _| kept.contains(id));
        place_outside_drivers(&mut cortical_areas, &members, root_id, *region);

        mappings_voxel_to_voxel.retain(|id, _| kept.contains(&id.source) && kept.contains(&id.destination));
        memory_inputs.retain(|id, _| kept.contains(&id.source) && kept.contains(&id.memory));
        for input in memory_inputs.values_mut() {
            input.twin = input.twin.filter(|twin| kept.contains(twin));
        }
        learned_mappings.retain(|id, _| kept.contains(&id.source) && kept.contains(&id.destination));

        let used_rules: HashSet<_> = mappings_voxel_to_voxel
            .values()
            .flat_map(|mapping| mapping.get_mappings().values().map(|entry| entry.connectivity_rule_id()))
            .collect();
        // Innate rules are not saved in a genome file, so every genome holds them
        connectivity_rules.retain(|id, rule| used_rules.contains(id) || !rule.can_be_stored_in_genome());

        Ok(Self {
            target_frequency,
            root_brain_region: BrainRegionContainer::new_root(ancestor_id, metadata, root_id),
            inner_brain_regions,
            cortical_areas,
            connectivity_rules,
            mappings_voxel_to_voxel,
            memory_inputs,
            learned_mappings,
            modulators,
            unit_owners: Default::default(),
            owner_scope: None,
            learned: None,
        })
    }
}

/// The region and all its descendants
fn branch_of(regions: &HashMap<BrainRegionID, BrainRegionContainer<BrainRegionHierarchyContextInner>>, top: BrainRegionID) -> HashSet<BrainRegionID> {
    let mut branch = HashSet::from([top]);
    let mut grew = true;
    while grew {
        grew = false;
        for (id, region) in regions {
            if branch.contains(&region.hierarchy.parent_region) {
                grew |= branch.insert(*id);
            }
        }
    }
    branch
}

/// The modulators the member areas need, and the areas to keep: the members and the drivers of those modulators
fn needed<FIQ: FeagiIndexQuantization>(
    members: &HashSet<CorticalIdentifier>,
    modulators: &HashMap<ModulatorID, ModulatorContainer>,
    areas: &Areas<FIQ>,
    mappings: &Mappings<FIQ>,
    learned_mappings: &LearnedMappings,
) -> (HashSet<ModulatorID>, HashSet<CorticalIdentifier>) {
    // A modulator a member drives is needed even if nothing here lists it
    let mut used: HashSet<ModulatorID> = modulators
        .iter()
        .filter(|(_, modulator)| modulator.driver.is_some_and(|driver| members.contains(&driver)))
        .map(|(id, _)| *id)
        .collect();
    let mut kept = members.clone();
    loop {
        let before = (used.len(), kept.len());
        add_listed_modulators(&mut used, &kept, areas, mappings, learned_mappings);
        kept.extend(used.iter().filter_map(|id| modulators.get(id).and_then(|modulator| modulator.driver)));
        if (used.len(), kept.len()) == before {
            return (used, kept);
        }
    }
}

/// Takes each twin whose source is not kept out of `kept`, and returns them. A dropped twin can be the source of another.
fn drop_orphan_twins(kept: &mut HashSet<CorticalIdentifier>, memory_inputs: &MemoryInputs) -> HashSet<CorticalIdentifier> {
    let mut dropped = HashSet::new();
    let mut shrank = true;
    while shrank {
        shrank = false;
        for (id, input) in memory_inputs {
            let Some(twin) = input.twin else { continue };
            if !kept.contains(&id.source) && kept.remove(&twin) {
                dropped.insert(twin);
                shrank = true;
            }
        }
    }
    dropped
}

/// Adds the modulators that kept areas, and the connections between them, list
fn add_listed_modulators<FIQ: FeagiIndexQuantization>(
    used: &mut HashSet<ModulatorID>,
    kept: &HashSet<CorticalIdentifier>,
    areas: &Areas<FIQ>,
    mappings: &Mappings<FIQ>,
    learned_mappings: &LearnedMappings,
) {
    used.extend(areas.iter().filter(|(id, _)| kept.contains(id)).flat_map(|(_, area)| &area.modulators));
    for (id, mapping) in mappings {
        if kept.contains(&id.source) && kept.contains(&id.destination) {
            used.extend(mapping.get_mappings().values().flat_map(|entry| entry.modulators()));
        }
    }
    for (id, learned) in learned_mappings {
        if kept.contains(&id.source) && kept.contains(&id.destination) {
            used.extend(&learned.modulators);
        }
    }
}

/// Puts each driver from outside in the new root if its kind is allowed there, else in the exported region
fn place_outside_drivers<FIQ: FeagiIndexQuantization>(
    areas: &mut Areas<FIQ>,
    members: &HashSet<CorticalIdentifier>,
    root: BrainRegionID,
    region: BrainRegionID,
) {
    for (id, area) in areas {
        if !members.contains(id) {
            area.parent_region = if area.neurogenesis.get_allowed_regions().is_root_allowed() {
                root
            } else {
                region
            };
        }
    }
}

//region Tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feagi_genome::basis::brain_region_ports::{PortSignal, PortSignalSource, RegionPorts};
    use crate::feagi_genome::basis::cortical_area::processing::modulator_driver::CSTProcessingModulatorDriver;
    use crate::feagi_genome::basis::cortical_area::CorticalSubType;
    use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{
        add_innate_connectivity_rules, ConnectivityRuleIdentifier, ConnectivityRuleMappingContainerEnum,
    };
    use crate::feagi_genome::data::genomes::genome_builder::tests::{add_interconnect, add_memory_area, builder_with_region, id_of, memory_generator, meta, Fiq};
    use crate::feagi_genome::data::genomes::genome_builder::GenomeBuilder;
    use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
    use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
    use crate::basis::neurons::DimensionalCorticalAreaDimensions;
    use crate::feagi_connectome::connectome_basis::modulation::{ModulatorKind, ModulatorSettings, ModulatorStrength, ModulatorTiming};
    use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
    use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
    use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_voxel::{
        ConnectivityRuleAllToVoxelParameters, ConnectivityRuleMapperAllToVoxel,
    };
    use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
    use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
    use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
    use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
    use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;

    /// A builder whose `inside` region holds two areas, with one area in `outside`
    struct Scene {
        builder: GenomeBuilder<Fiq>,
        inside: BrainRegionID,
        outside: BrainRegionID,
        a: CorticalIdentifier,
        b: CorticalIdentifier,
        far: CorticalIdentifier,
    }

    fn scene() -> Scene {
        let (mut builder, inside) = builder_with_region();
        let root = *builder.get_root_region_id();
        let outside = builder
            .add_brain_region(meta("Outside"), Default::default(), root, BrainRegionIDBuilder::default())
            .unwrap();
        let a = add_interconnect(&mut builder, inside, "A", 1, [1, 1, 1], [0, 0, 0]);
        let b = add_interconnect(&mut builder, inside, "B", 2, [1, 1, 1], [0, 0, 0]);
        let far = add_interconnect(&mut builder, outside, "Far", 3, [1, 1, 1], [0, 0, 0]);
        Scene {
            builder,
            inside,
            outside,
            a,
            b,
            far,
        }
    }

    fn connect(builder: &mut GenomeBuilder<Fiq>, from: CorticalIdentifier, to: CorticalIdentifier, rule: ConnectivityRuleIdentifier) {
        let layout = || {
            NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([
                1, 1, 1, 1,
            ]))
        };
        let mut all_to_all: Option<ConnectivityRuleMappingContainerEnum<Fiq>> = None;
        add_innate_connectivity_rules(|(id, container)| {
            if id == ConnectivityRuleIdentifier::AllToAll {
                all_to_all = Some(container);
            }
        });
        let mapper = all_to_all.unwrap().spawn_mapper(layout(), layout()).unwrap();
        let data = SMV2VMultiplierQuantEnum::Float32(
            SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper).into_storage_or_generator_enum(),
        )
        .into();
        builder
            .add_cortical_mapping_entry_voxel_to_voxel(from, to, rule, data, None, SynapticDelay::SHORTEST)
            .unwrap();
    }

    fn settings() -> ModulatorSettings {
        let timing = ModulatorTiming {
            duration_bursts: 3,
            pause_bursts: 1,
        };
        ModulatorSettings::new(ModulatorKind::Leak, 50.0, ModulatorStrength::Fixed, timing).unwrap()
    }

    fn modulator(builder: &mut GenomeBuilder<Fiq>, name: &str, driver: CorticalIdentifier) -> ModulatorID {
        builder.add_modulator(None, name.to_string(), settings(), Some(driver)).unwrap()
    }

    fn cut(genome: GenomeStorageLite<Fiq>, region: &BrainRegionID) -> GenomeStorageLite<Fiq> {
        let cut = GenomeStorageLiteOrFull::Lite(genome.into_region(region).unwrap());
        let bytes = cut.to_file_bytes().unwrap();
        let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&bytes).unwrap();
        assert_eq!(loaded.to_file_bytes().unwrap(), bytes);
        let GenomeStorageLiteOrFull::Lite(loaded) = loaded else {
            panic!("not lite")
        };
        loaded
    }

    #[test]
    fn a_nested_region_keeps_what_is_inside_it() {
        let Scene {
            mut builder,
            inside,
            a,
            b,
            far,
            ..
        } = scene();
        let nested = builder
            .add_brain_region(meta("Nested"), Default::default(), inside, BrainRegionIDBuilder::default())
            .unwrap();
        let c = add_interconnect(&mut builder, nested, "C", 4, [1, 1, 1], [0, 0, 0]);
        let parameters =
            ConnectivityRuleAllToVoxelParameters(crate::basis::voxels::CorticalAreaVoxelCoordinates::new_from_usizes_unchecked([0, 0, 0]));
        let unused = builder
            .add_connectivity_rule_with_typed_parameters::<ConnectivityRuleMapperAllToVoxel<Fiq>>(meta("Unused"), parameters, None)
            .unwrap();
        connect(&mut builder, a, c, ConnectivityRuleIdentifier::AllToAll);
        connect(&mut builder, far, a, ConnectivityRuleIdentifier::AllToAll);
        connect(&mut builder, b, far, ConnectivityRuleIdentifier::AllToAll);
        let stated = PortSignal {
            kind: None,
            signed: Some(true),
            frame: None,
            positioning: None,
            source: PortSignalSource::Author,
        };
        builder
            .set_region_ports(inside, RegionPorts::new(vec![a], vec![c], vec![(a, stated)]))
            .unwrap();
        builder
            .set_region_ports(nested, RegionPorts::new(vec![], vec![c], vec![(c, stated)]))
            .unwrap();
        let genome = builder.export_as_storage_genome_lite();
        let ancestors = [inside, nested].map(|id| genome.inner_brain_regions[&id].ancestor_id);
        let ports = [inside, nested].map(|id| genome.inner_brain_regions[&id].ports.clone());

        let out = cut(genome, &inside);
        assert_eq!(out.root_brain_region.metadata.name, "Inner");
        assert_eq!(out.root_brain_region.ports, RegionPorts::default());
        assert_eq!(out.inner_brain_regions.len(), 2);
        assert_eq!(out.inner_brain_regions[&inside].hierarchy.parent_region, *out.get_root_brain_region_id());
        assert_eq!(out.inner_brain_regions[&nested].hierarchy.parent_region, inside);
        assert_eq!([inside, nested].map(|id| out.inner_brain_regions[&id].ancestor_id), ancestors);
        assert_eq!([inside, nested].map(|id| out.inner_brain_regions[&id].ports.clone()), ports);
        assert_eq!(out.cortical_areas.keys().copied().collect::<HashSet<_>>(), HashSet::from([a, b, c]));
        let mappings: Vec<_> = out.mappings_voxel_to_voxel.keys().map(|id| (id.source, id.destination)).collect();
        assert_eq!(mappings, [(a, c)]);
        assert!(!out.connectivity_rules.contains_key(&unused));
        assert!(out.connectivity_rules.contains_key(&ConnectivityRuleIdentifier::AllToAll));
    }

    #[test]
    fn an_outside_driver_of_a_used_modulator_comes_along() {
        let Scene {
            mut builder,
            inside,
            outside,
            a,
            b,
            far,
        } = scene();
        let own = id_of::<CSTProcessingModulatorDriver>(7);
        let neurogenesis =
            CSTProcessingModulatorDriver::new_default_spawning_request_for::<Fiq, NMFeagiLegacyQuantStandard32Bit>(()).export_internal_neurogenesis();
        let by_own = builder
            .add_modulator_with_own_driver(
                None,
                "Own".to_string(),
                settings(),
                own,
                meta("Driver"),
                Default::default(),
                outside,
                neurogenesis,
            )
            .unwrap();
        let by_custom = modulator(&mut builder, "Custom", far);
        builder.set_area_modulators(a, vec![by_own]).unwrap();
        builder.set_area_modulators(b, vec![by_custom]).unwrap();

        let out = cut(builder.export_as_storage_genome_lite(), &inside);
        assert_eq!(out.cortical_areas[&own].parent_region, *out.get_root_brain_region_id());
        assert_eq!(out.cortical_areas[&far].parent_region, inside);
        assert_eq!(out.modulators.len(), 2);
    }

    #[test]
    fn modulators_of_drivers_and_driven_from_inside_come_too() {
        let Scene {
            mut builder,
            inside,
            outside,
            a,
            b,
            far,
        } = scene();
        let farther = add_interconnect(&mut builder, outside, "Farther", 4, [1, 1, 1], [0, 0, 0]);
        let first = modulator(&mut builder, "First", far);
        let second = modulator(&mut builder, "Second", farther);
        let only_driven = modulator(&mut builder, "Driven", b);
        modulator(&mut builder, "Unrelated", farther);
        builder.set_area_modulators(a, vec![first]).unwrap();
        builder.set_area_modulators(far, vec![second]).unwrap();

        let out = cut(builder.export_as_storage_genome_lite(), &inside);
        assert_eq!(
            out.modulators.keys().copied().collect::<HashSet<_>>(),
            HashSet::from([first, second, only_driven])
        );
        assert_eq!(
            out.cortical_areas.keys().copied().collect::<HashSet<_>>(),
            HashSet::from([a, b, far, farther])
        );
    }

    #[test]
    fn a_twin_goes_when_its_source_is_outside_with_all_that_names_it() {
        let Scene {
            mut builder,
            inside,
            outside,
            a,
            b,
            far,
        } = scene();
        let twin_outside = add_interconnect(&mut builder, outside, "Twin outside", 4, [1, 1, 1], [0, 0, 0]);
        let second = add_interconnect(&mut builder, inside, "Twin of a twin", 5, [1, 1, 1], [0, 0, 0]);
        let memory = add_memory_area(&mut builder, inside, 1, memory_generator(8)).unwrap();
        builder.add_memory_input(a, memory, Some(twin_outside)).unwrap();
        builder.add_memory_input(far, memory, Some(b)).unwrap();
        builder.add_memory_input(b, memory, Some(second)).unwrap();
        connect(&mut builder, b, a, ConnectivityRuleIdentifier::AllToAll);
        let stated = PortSignal {
            kind: None,
            signed: Some(true),
            frame: None,
            positioning: None,
            source: PortSignalSource::Author,
        };
        builder
            .set_region_ports(inside, RegionPorts::new(vec![b, a], vec![second], vec![(b, stated)]))
            .unwrap();
        let by_twin = modulator(&mut builder, "By twin", b);

        let out = cut(builder.export_as_storage_genome_lite(), &inside);
        assert_eq!(out.cortical_areas.keys().copied().collect::<HashSet<_>>(), HashSet::from([a, memory]));
        let inputs: Vec<_> = out.memory_inputs.iter().map(|(id, input)| (id.source, input.twin)).collect();
        assert_eq!(inputs, [(a, None)]);
        assert!(out.mappings_voxel_to_voxel.is_empty());
        assert_eq!(out.inner_brain_regions[&inside].ports, RegionPorts::new(vec![a], vec![], vec![]));
        assert_eq!(out.modulators[&by_twin].driver, None);
    }

    #[test]
    fn a_twin_stays_when_only_its_memory_area_is_outside() {
        let Scene {
            mut builder,
            inside,
            outside,
            a,
            b,
            ..
        } = scene();
        let memory = add_memory_area(&mut builder, outside, 1, memory_generator(8)).unwrap();
        builder.add_memory_input(a, memory, Some(b)).unwrap();

        let out = cut(builder.export_as_storage_genome_lite(), &inside);
        assert!(out.memory_inputs.is_empty());
        assert!(out.cortical_areas.contains_key(&b));
    }

    #[test]
    fn an_unknown_region_is_refused_and_the_root_gives_everything() {
        let Scene { builder, .. } = scene();
        let genome = builder.export_as_storage_genome_lite();
        let root = *genome.get_root_brain_region_id();
        let out = cut(genome, &root);
        assert_eq!(out.get_root_brain_region_id(), &root);
        assert_eq!((out.cortical_areas.len(), out.inner_brain_regions.len()), (3, 2));
        let unknown = BrainRegionIDBuilder::default().into_ids().0;
        assert_eq!(out.into_region(&unknown).err(), Some(RegionExportError::UnknownRegion(unknown)));
    }
}

//endregion
