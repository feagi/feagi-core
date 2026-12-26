//! What a genome file holds, told without building a brain or a connectivity mapper, for programs that store and show
//! files. The words are those of the REST interface. A file is only fully checked by [`check_genome_file`]

use super::*;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use crate::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::ConnectivityRuleIdentifier as RuleId;
use crate::basis::cortical_mapping::voxel_to_voxel::MappingEntryID;
use crate::data::containers::modulator::ModulatorContainer;
use crate::data::genomes::designer::ports::RegionPortView;
use crate::genome_worker::genome_load::MAX_GENOME_FILE_BYTES;
use crate::genome_worker::genome_server::requests::categories::prelude::{MappingRule, ModulatorInfo, MorphologyDefinition, PortEncodingEntry};
use crate::genome_worker::genome_server::response_processing::cortical_area::area_info;
use crate::genome_worker::genome_server::response_processing::cortical_mapping::{fixed_rule, plastic_rule, with_modulators};
use crate::genome_worker::genome_server::response_processing::learned_rule::LEARNED_RULE;
use crate::genome_worker::genome_server::response_processing::modulator::modulator_info;
use crate::genome_worker::genome_server::response_processing::morphology::morphology_definition;
use crate::genome_worker::genome_server::response_processing::region_ports::encoding_entries;
use feagi_basis::quantization::quantizable::QuantizedDecimalTrait;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Raised when a field changes its meaning, not when one is added
pub const DESCRIPTION_VERSION: u16 = 1;

/// Raised when what [`GenomeDescription::structure_hash`] is made of changes
pub const STRUCTURE_HASH_VERSION: u16 = 1;

/// Why a genome file could not be described
#[derive(Debug, thiserror::Error)]
pub enum DescribeGenomeFileError {
    #[error("The file is larger than {MAX_GENOME_FILE_BYTES} bytes")]
    TooLarge,
    #[error("The file holds more neurons than can be counted")]
    TooManyNeurons,
    #[error("The genome has no cortical areas, only brain regions. A brain needs at least one area")]
    NoCorticalAreas,
    #[error("The content of the file cannot be described: {0}")]
    Encode(postcard::Error),
    #[error(transparent)]
    File(#[from] GenomeFileLoadError),
}

#[derive(Debug, Serialize)]
pub struct DescribedFile {
    pub schema: u16,
    pub size_bytes: u32,
}

/// How many of each a genome holds. There is no synapse count, as that takes the connectivity mappers
#[derive(Debug, Serialize)]
pub struct DescribedCounts {
    pub areas: u32,
    pub regions: u32,
    /// Mapping entries, memory inputs and learned mappings
    pub connections: u32,
    /// Connectivity rules that are not built in
    pub rules: u32,
    pub modulators: u32,
    pub neurons: u32,
    pub neurons_by_area_type: BTreeMap<String, u32>,
}

#[derive(Debug, Serialize)]
pub struct DescribedRegion {
    pub region_id: String,
    pub ancestor_id: String,
    pub title: String,
    pub parent_region_id: Option<String>,
    /// The ports, as declared
    pub designated_inputs: Vec<String>,
    pub designated_outputs: Vec<String>,
    pub port_encoding: BTreeMap<String, PortEncodingEntry>,
}

/// A cortical area. The fields mean what they mean in the REST reply about an area
#[derive(Debug, Serialize)]
pub struct DescribedArea {
    pub cortical_id: CorticalIdentifierBase64,
    pub cortical_name: String,
    pub area_type: String,
    pub cortical_group: String,
    pub cortical_type: String,
    pub cortical_sub_group: Option<String>,
    pub cortical_subtype: Option<String>,
    pub unit_id: Option<u16>,
    pub subunit_id: Option<u8>,
    pub dev_count: Option<u32>,
    pub coding_signage: Option<String>,
    pub coding_behavior: Option<String>,
    pub coding_type: Option<String>,
    pub parent_region_id: Option<String>,
    pub cortical_dimensions: [u32; 3],
    pub neurons_per_voxel: u32,
    pub neuron_count: u32,
    pub neuron_fire_threshold: f64,
    pub neuron_post_synaptic_potential: f64,
    pub neuron_leak_coefficient: f64,
    pub neuron_refractory_period: u32,
    pub neuron_mp_charge_accumulation: bool,
    pub visible: bool,
    /// Names of the modulators that act on the area
    pub modulators: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct DescribedMapping {
    pub source: CorticalIdentifierBase64,
    pub destination: CorticalIdentifierBase64,
    pub rule: MappingRule,
}

#[derive(Debug, Serialize)]
pub struct DescribedMemoryInput {
    pub source: CorticalIdentifierBase64,
    pub memory: CorticalIdentifierBase64,
    pub twin: Option<CorticalIdentifierBase64>,
}

#[derive(Debug, Serialize)]
pub struct DescribedModulator {
    pub modulator_id: String,
    pub name: String,
    #[serde(flatten)]
    pub settings: ModulatorInfo,
}

#[derive(Debug, Serialize)]
pub struct StructureHash {
    /// Hashes can be compared only between descriptions of one version and one file schema
    pub version: u16,
    pub sha256: String,
}

#[derive(Debug, Serialize)]
pub struct GenomeDescription {
    pub description_version: u16,
    pub file: DescribedFile,
    pub counts: DescribedCounts,
    pub refresh_rate_hz: f64,
    pub regions: Vec<DescribedRegion>,
    pub areas: Vec<DescribedArea>,
    pub rules: Vec<MorphologyDefinition>,
    pub mappings: Vec<DescribedMapping>,
    pub memory_inputs: Vec<DescribedMemoryInput>,
    pub learned_mappings: Vec<DescribedMapping>,
    pub modulators: Vec<DescribedModulator>,
    /// The same for the same areas, rules, connections and modulators with the same settings, whatever they are called and
    /// wherever they are drawn. The refresh rate is not part of it
    pub structure_hash: StructureHash,
}

/// The file schemas this core reads
pub const fn supported_genome_schemas() -> &'static [u16] {
    &[GENOME_FILE_SCHEMA]
}

/// Loads the file as a brain would be loaded, so every reference in it is checked
pub fn check_genome_file<FIQ: FeagiIndexQuantization>(bytes: &[u8]) -> Result<(), DescribeGenomeFileError> {
    if bytes.len() > MAX_GENOME_FILE_BYTES {
        return Err(DescribeGenomeFileError::TooLarge);
    }
    let genome = GenomeStorageLiteOrFull::<FIQ>::from_file_bytes(bytes)?;
    if !genome.has_cortical_areas() {
        return Err(DescribeGenomeFileError::NoCorticalAreas);
    }
    Ok(())
}

/// Describes a file from what is saved in it. References between its objects are not all checked: see [`check_genome_file`]
pub fn describe_genome_file<FIQ: FeagiIndexQuantization>(bytes: &[u8]) -> Result<GenomeDescription, DescribeGenomeFileError> {
    if bytes.len() > MAX_GENOME_FILE_BYTES {
        return Err(DescribeGenomeFileError::TooLarge);
    }
    let size_bytes = u32::try_from(bytes.len()).map_err(|_| DescribeGenomeFileError::TooLarge)?;
    let saved = GenomeStorageSaved::<FIQ>::read(bytes)?;

    let mut rules: HashMap<RuleId, ConnectivityRuleMappingContainerEnum<FIQ>> = HashMap::new();
    add_innate_connectivity_rules(|(id, container)| _ = rules.insert(id, container));
    for rule in &saved.rules {
        rules.insert(rule.id, rule.container.clone());
    }
    let modulator_names: HashMap<ModulatorID, &str> = saved.modulators.iter().map(|modulator| (modulator.id, modulator.name.as_str())).collect();
    let names_of = |ids: &[ModulatorID]| {
        ids.iter()
            .filter_map(|id| modulator_names.get(id).map(|name| (*name).to_string()))
            .collect::<Vec<_>>()
    };

    let mut counts = DescribedCounts {
        areas: 0,
        regions: 0,
        connections: 0,
        rules: 0,
        modulators: 0,
        neurons: 0,
        neurons_by_area_type: BTreeMap::new(),
    };
    let own_drivers = saved.modulators.iter().filter_map(|modulator| match &modulator.driver {
        SavedModulatorDriver::Own(area) => Some(area),
        _ => None,
    });
    let mut areas = Vec::new();
    for area in saved.areas.iter().chain(own_drivers) {
        let container = CorticalAreaContainer {
            metadata: area.metadata.clone(),
            positioning: area.positioning,
            parent_region: area.parent,
            neurogenesis: area.neurogenesis.clone(),
            unit_area: area.unit_area,
            modulators: area.modulators.clone(),
            visible: area.visible,
            sub_group: area.sub_group.clone(),
            _p: core::marker::PhantomData,
        };
        let info = area_info::<FIQ>(&area.id, &container);
        let neuron_count = u32::try_from(info.neuron_count).map_err(|_| DescribeGenomeFileError::TooManyNeurons)?;
        counts.neurons = counts.neurons.checked_add(neuron_count).ok_or(DescribeGenomeFileError::TooManyNeurons)?;
        let of_type = counts.neurons_by_area_type.entry(info.area_type.clone()).or_default();
        *of_type = of_type.saturating_add(neuron_count);
        areas.push(DescribedArea {
            cortical_id: info.cortical_id,
            cortical_name: info.cortical_name,
            area_type: info.area_type,
            cortical_group: info.cortical_group,
            cortical_type: info.cortical_type,
            cortical_sub_group: info.cortical_sub_group,
            cortical_subtype: info.cortical_subtype,
            unit_id: info.unit_id,
            subunit_id: info.subunit_id,
            dev_count: info.dev_count,
            coding_signage: info.coding_signage,
            coding_behavior: info.coding_behavior,
            coding_type: info.coding_type,
            parent_region_id: info.parent_region_id,
            cortical_dimensions: info.cortical_dimensions,
            neurons_per_voxel: info.neurons_per_voxel,
            neuron_count,
            neuron_fire_threshold: info.neuron_fire_threshold,
            neuron_post_synaptic_potential: info.neuron_post_synaptic_potential,
            neuron_leak_coefficient: info.neuron_leak_coefficient,
            neuron_refractory_period: info.neuron_refractory_period,
            neuron_mp_charge_accumulation: info.neuron_mp_charge_accumulation,
            visible: info.visible,
            modulators: names_of(&area.modulators),
        });
    }

    let region = |id: BrainRegionID, ancestor: BrainRegionAncestryID, title: &str, parent: Option<BrainRegionID>, ports: &RegionPorts| {
        let view = RegionPortView {
            signals: ports.signals().to_vec(),
            ..Default::default()
        };
        DescribedRegion {
            region_id: id.to_uuid_string(),
            ancestor_id: ancestor.to_uuid_string(),
            title: title.to_string(),
            parent_region_id: parent.map(|parent| parent.to_uuid_string()),
            designated_inputs: ports.inputs().iter().map(|area| area.to_base_64().to_string()).collect(),
            designated_outputs: ports.outputs().iter().map(|area| area.to_base_64().to_string()).collect(),
            port_encoding: encoding_entries(&view),
        }
    };
    let root = &saved.root_region;
    let mut regions = vec![region(root.id, root.ancestor, &root.metadata.name, None, &root.ports)];
    for inner in &saved.inner_regions {
        regions.push(region(inner.id, inner.ancestor, &inner.metadata.name, Some(inner.parent), &inner.ports));
    }

    let mut mappings = Vec::new();
    for mapping in &saved.mappings {
        let entry = mapping.location();
        let name = rules
            .get(&mapping.rule)
            .ok_or(GenomeFileLoadError::MappingMissingConnectivityRule { entry, rule: mapping.rule })?
            .get_name()
            .to_string();
        let rule = match &mapping.synapse {
            SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(properties)) => {
                fixed_rule(name, properties.multiplier.quant_to_f32(), mapping.delay)
            }
            SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(properties)) => plastic_rule(name, properties, mapping.delay),
        };
        mappings.push(DescribedMapping {
            source: mapping.source.to_base_64(),
            destination: mapping.destination.to_base_64(),
            rule: with_modulators(rule, names_of(&mapping.modulators)),
        });
    }
    let memory_inputs: Vec<_> = saved
        .memory_inputs
        .iter()
        .map(|input| DescribedMemoryInput {
            source: input.source.to_base_64(),
            memory: input.memory.to_base_64(),
            twin: input.twin.map(|twin| twin.to_base_64()),
        })
        .collect();
    let learned_mappings: Vec<_> = saved
        .learned_mappings
        .iter()
        .map(|learned| DescribedMapping {
            source: learned.source.to_base_64(),
            destination: learned.destination.to_base_64(),
            rule: with_modulators(
                plastic_rule(LEARNED_RULE.to_string(), &learned.properties, learned.delay),
                names_of(&learned.modulators),
            ),
        })
        .collect();

    let mut modulators = Vec::new();
    for modulator in &saved.modulators {
        let driver = match &modulator.driver {
            SavedModulatorDriver::Nothing => None,
            SavedModulatorDriver::Area(area) => Some(*area),
            SavedModulatorDriver::Own(area) => Some(area.id),
        };
        let container = ModulatorContainer {
            name: modulator.name.clone(),
            settings: modulator.settings()?,
            driver,
        };
        modulators.push(DescribedModulator {
            modulator_id: modulator.id.to_string(),
            name: modulator.name.clone(),
            settings: modulator_info(&container),
        });
    }

    let count = |number: usize| u32::try_from(number).map_err(|_| DescribeGenomeFileError::TooLarge);
    counts.areas = count(areas.len())?;
    counts.regions = count(regions.len())?;
    counts.connections = count(mappings.len() + memory_inputs.len() + learned_mappings.len())?;
    counts.rules = count(saved.rules.len())?;
    counts.modulators = count(modulators.len())?;

    Ok(GenomeDescription {
        description_version: DESCRIPTION_VERSION,
        file: DescribedFile {
            schema: GENOME_FILE_SCHEMA,
            size_bytes,
        },
        counts,
        refresh_rate_hz: saved.target_frequency.tick_frequency(),
        regions,
        areas,
        rules: saved.rules.iter().map(|rule| morphology_definition(&rule.container)).collect(),
        mappings,
        memory_inputs,
        learned_mappings,
        modulators,
        structure_hash: structure_hash(saved)?,
    })
}

/// SHA-256 of the areas, rules, connections and modulators as saved, with names, texts, places, drawing and entry IDs
/// left out. The refresh rate is left out too: it says how fast a brain runs, not what it is made of
fn structure_hash<FIQ: FeagiIndexQuantization>(mut saved: GenomeStorageSaved<FIQ>) -> Result<StructureHash, DescribeGenomeFileError> {
    // Regions only group areas, so neither they nor which of them an area is in count
    let root = saved.root_region.id;
    let drivers = saved.modulators.iter_mut().filter_map(|modulator| {
        modulator.name.clear();
        match &mut modulator.driver {
            SavedModulatorDriver::Own(area) => Some(area),
            _ => None,
        }
    });
    for area in saved.areas.iter_mut().chain(drivers) {
        area.metadata = GenomeObjectMetadata::new(String::new(), String::new());
        area.positioning = GenomeObjectPositioning::default();
        area.parent = root;
        area.visible = true;
        area.sub_group = None;
    }
    for rule in saved.rules.iter_mut() {
        if let Some(metadata) = rule.container.edit_metadata() {
            *metadata = GenomeObjectMetadata::new(String::new(), String::new());
        }
    }
    // Entry IDs are random, so entries are told apart and ordered by what they hold
    let mut mappings = Vec::with_capacity(saved.mappings.len());
    for mapping in saved.mappings.iter_mut() {
        mapping.entry = MappingEntryID::from_id_bytes([0; 8]);
        mappings.push(postcard::to_allocvec(mapping).map_err(DescribeGenomeFileError::Encode)?);
    }
    mappings.sort_unstable();
    let content = postcard::to_allocvec(&(
        &saved.areas,
        &saved.rules,
        &mappings,
        &saved.memory_inputs,
        &saved.learned_mappings,
        &saved.modulators,
    ))
    .map_err(DescribeGenomeFileError::Encode)?;
    let sha256 = Sha256::digest(&content).iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(StructureHash {
        version: STRUCTURE_HASH_VERSION,
        sha256,
    })
}

//region Tests

#[cfg(test)]
mod tests {
    use super::super::tests::made_up_genome;
    use super::*;
    use crate::genome_worker::genome_server::response_processing::cortical_area::neuron_count_of;
    use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;

    type Fiq = FeagiIndexQuantizationLegacy;

    fn file() -> Vec<u8> {
        made_up_genome().to_file_bytes().unwrap()
    }

    /// The made up file with its saved form changed, under a matching checksum
    fn changed(change: impl FnOnce(&mut GenomeStorageSaved<Fiq>)) -> Vec<u8> {
        let bytes = file();
        let mut saved = GenomeStorageSaved::<Fiq>::read(&bytes).unwrap();
        change(&mut saved);
        with_content(&bytes, &postcard::to_allocvec(&saved).unwrap())
    }

    fn with_content(bytes: &[u8], content: &[u8]) -> Vec<u8> {
        let mut bytes = bytes[..CHECKSUM_OFFSET].to_vec();
        bytes.extend_from_slice(&crc32fast::hash(content).to_le_bytes());
        bytes.extend_from_slice(content);
        bytes
    }

    #[test]
    fn a_description_says_what_the_loaded_genome_holds() {
        let description = describe_genome_file::<Fiq>(&file()).unwrap();
        check_genome_file::<Fiq>(&file()).unwrap();
        let GenomeStorageLiteOrFull::Lite(genome) = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&file()).unwrap() else {
            panic!("lite")
        };

        assert_eq!(description.counts.areas as usize, genome.cortical_areas.len());
        assert_eq!(description.counts.regions as usize, genome.inner_brain_regions.len() + 1);
        assert_eq!(
            u64::from(description.counts.neurons),
            genome.cortical_areas.values().map(neuron_count_of).sum::<u64>()
        );
        assert_eq!(description.counts.neurons_by_area_type.values().sum::<u32>(), description.counts.neurons);
        for (id, container) in &genome.cortical_areas {
            let described = description.areas.iter().find(|area| area.cortical_id == id.to_base_64()).unwrap();
            let info = area_info::<Fiq>(id, container);
            assert_eq!(described.cortical_name, container.metadata.name);
            assert_eq!(
                (
                    described.cortical_dimensions,
                    described.neuron_fire_threshold,
                    described.neuron_post_synaptic_potential,
                    described.neuron_leak_coefficient
                ),
                (
                    info.cortical_dimensions,
                    info.neuron_fire_threshold,
                    info.neuron_post_synaptic_potential,
                    info.neuron_leak_coefficient
                )
            );
        }
        let entries: usize = genome.mappings_voxel_to_voxel.values().map(|mapping| mapping.get_mappings().len()).sum();
        assert_eq!(description.mappings.len(), entries);
        assert_eq!(description.memory_inputs.len(), genome.memory_inputs.len());
        assert_eq!(description.learned_mappings.len(), genome.learned_mappings.len());
        assert_eq!(description.modulators.len(), genome.modulators.len());
        assert!((description.refresh_rate_hz - 37.5).abs() < 1e-6);
        assert!(serde_json::to_string(&description).is_ok());
        assert_eq!(supported_genome_schemas(), [GENOME_FILE_SCHEMA]);
    }

    #[test]
    fn the_structure_hash_follows_settings_and_not_names_or_places() {
        let hash = |bytes: Vec<u8>| describe_genome_file::<Fiq>(&bytes).unwrap().structure_hash.sha256;
        let original = hash(file());
        assert_eq!(original, hash(file()));
        let renamed = changed(|saved| {
            saved.areas[0].metadata.name = "Another".to_string();
            saved.areas[0].positioning = GenomeObjectPositioning::default();
            saved.areas[0].visible = !saved.areas[0].visible;
            saved.modulators[0].name = "Another".to_string();
            saved.root_region.metadata.name = "Another".to_string();
            for rule in saved.rules.iter_mut() {
                if let Some(metadata) = rule.container.edit_metadata() {
                    metadata.name = "Another".to_string();
                }
            }
        });
        assert_eq!(original, hash(renamed));
        let other_entry_ids = changed(|saved| {
            for (number, mapping) in saved.mappings.iter_mut().rev().enumerate() {
                mapping.entry = MappingEntryID::from_id_bytes([number as u8 + 1; 8]);
            }
            saved.mappings.reverse();
        });
        assert_eq!(original, hash(other_entry_ids));
        assert_ne!(original, hash(changed(|saved| saved.mappings[0].delay = SynapticDelay::new(9).unwrap())));
        assert_ne!(original, hash(changed(|saved| _ = saved.areas.pop())));
    }

    /// `DAMAGED_FILES` says how many, to run more than the default
    #[test]
    fn damaged_files_with_a_matching_checksum_never_panic() {
        let runs: u64 = std::env::var("DAMAGED_FILES").ok().and_then(|text| text.parse().ok()).unwrap_or(20_000);
        let bytes = file();
        let content = &bytes[GENOME_FILE_HEADER_LENGTH..];
        // xorshift, so that a failure can be run again
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = move |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % below as u64) as usize
        };
        for run in 0..runs {
            let mut damaged = content.to_vec();
            for _ in 0..=next(4) {
                let at = next(damaged.len());
                match next(4) {
                    0 => damaged[at] ^= 1 << next(8),
                    1 => damaged[at] = 0xFF,
                    2 => damaged.truncate(at.max(1)),
                    // A large length or number
                    _ => _ = damaged.splice(at..at, [0xFF, 0xFF, 0xFF, 0xFF, 0x0F]),
                }
            }
            let damaged = with_content(&bytes, &damaged);
            let outcome = std::panic::catch_unwind(|| {
                _ = describe_genome_file::<Fiq>(&damaged);
                _ = check_genome_file::<Fiq>(&damaged);
            });
            assert!(outcome.is_ok(), "run {run} panicked");
        }
    }

    #[test]
    fn a_file_over_the_limit_is_refused() {
        let mut bytes = file();
        bytes.resize(MAX_GENOME_FILE_BYTES + 1, 0);
        assert!(matches!(describe_genome_file::<Fiq>(&bytes), Err(DescribeGenomeFileError::TooLarge)));
        assert!(matches!(check_genome_file::<Fiq>(&bytes), Err(DescribeGenomeFileError::TooLarge)));
    }

    #[test]
    fn a_file_with_only_regions_is_refused_by_the_check_and_still_described() {
        let mut builder = GenomeBuilder::<Fiq>::init_void(
            GenomeObjectMetadata::new("Root".to_string(), String::new()),
            TargetFrequency::new_from_frequency(1.0).unwrap(),
            BrainRegionIDBuilder::default(),
        );
        let root = *builder.get_root_region_id();
        builder
            .add_brain_region(
                GenomeObjectMetadata::new("Inner".to_string(), String::new()),
                GenomeObjectPositioning::default(),
                root,
                BrainRegionIDBuilder::default(),
            )
            .unwrap();
        let bytes = GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite())
            .to_file_bytes()
            .unwrap();
        assert!(matches!(check_genome_file::<Fiq>(&bytes), Err(DescribeGenomeFileError::NoCorticalAreas)));
        assert_eq!(describe_genome_file::<Fiq>(&bytes).unwrap().counts.regions, 2);
    }
}

//endregion
