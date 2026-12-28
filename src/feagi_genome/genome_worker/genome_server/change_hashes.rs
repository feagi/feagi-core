//! One number for each part of the genome that programs keep a copy of. It is another one once that part reads differently, so
//! a program sees that something else edited the genome, and what it has to read again

use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::data::genomes::designer::GenomeDesigner;
use crate::feagi_genome::genome_worker::genome_server::response_processing::cortical_area::cortical_area_info;
use crate::feagi_genome::genome_worker::genome_server::response_processing::morphology::morphology_definition;
use crate::feagi_genome::genome_worker::genome_server::response_processing::region::region_entries;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use serde::Serialize;
use std::hash::{DefaultHasher, Hasher};

/// Programs that read JSON numbers as 64 bit floating point ones keep the first 53 bits
const BITS_KEPT_IN_JSON: u64 = (1 << 53) - 1;

/// Made from what the calls that read the genome answer. What a mapping learned isn't in there, nor how the engine is doing
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChangeHashes {
    /// Names, parents, positions and members
    pub brain_regions: u64,
    /// Everything of the areas that isn't in the other ones
    pub cortical_areas: u64,
    /// Positions and sizes of the areas
    pub brain_geometry: u64,
    pub morphologies: u64,
    /// Of every kind, with their rules
    pub cortical_mappings: u64,
}

impl ChangeHashes {
    pub(in crate::feagi_genome) fn of<FIQ: FeagiIndexQuantization>(genome: &GenomeDesigner<FIQ>) -> Self {
        let mut brain_regions = PartHash::default();
        for (id, mut region) in region_entries(genome) {
            // They come out of sets, in any order
            region.areas.sort_by(|a, b| a.as_str().cmp(b.as_str()));
            region.regions.sort();
            brain_regions.add(&(id, region));
        }

        let mut cortical_areas = PartHash::default();
        let mut brain_geometry = PartHash::default();
        let mut cortical_mappings = PartHash::default();
        let ids: Vec<CorticalIdentifier> = genome.get_cortical_areas().keys().copied().collect();
        for id in ids {
            let Some(mut area) = cortical_area_info(genome, &id) else { continue };
            for (destination, rules) in core::mem::take(&mut area.properties.cortical_mapping_dst) {
                cortical_mappings.add(&(&area.cortical_id, destination, rules));
            }
            let coordinates = (core::mem::take(&mut area.coordinates_2d), core::mem::take(&mut area.coordinates_3d));
            let sizes = (
                core::mem::take(&mut area.cortical_dimensions),
                area.cortical_dimensions_per_device.take(),
                area.dev_count.take(),
            );
            brain_geometry.add(&(&area.cortical_id, coordinates, sizes));
            // These follow from the size, the mappings and the regions
            area.neuron_count = 0;
            area.synapse_count = 0;
            area.incoming_synapse_count = 0;
            area.outgoing_synapse_count = 0;
            area.parent_region_id = None;
            // Learned counts change by themselves, and maps have no order. The twins are hashed with the memory inputs
            area.properties.memory_twin_areas = None;
            area.properties.associative_mappings = None;
            cortical_areas.add(&area);
        }
        // Forgetting or adding an agent changes nothing else, and has to be saved too
        for (agent, record) in genome.owner_records() {
            cortical_areas.add(&(agent, &record.label, &record.units));
        }
        for memory_input in &genome.memory_inputs {
            cortical_mappings.add(&memory_input);
        }
        for learned_mapping in &genome.learned_mappings {
            cortical_mappings.add(&learned_mapping);
        }

        let mut morphologies = PartHash::default();
        for (rule, _) in genome.get_connectivity_rules().values() {
            morphologies.add(&morphology_definition(rule));
        }

        Self {
            brain_regions: brain_regions.finish(),
            cortical_areas: cortical_areas.finish(),
            brain_geometry: brain_geometry.finish(),
            morphologies: morphologies.finish(),
            cortical_mappings: cortical_mappings.finish(),
        }
    }
}

/// The sum of the hashes of the items, so their order doesn't matter. Every change number of the health check is made with it
#[derive(Default)]
pub struct PartHash(u64);

impl PartHash {
    pub fn add(&mut self, item: &impl Serialize) {
        // As text, since numbers with a fraction have no hash. An item that can't be written can't be read by a program either
        if let Ok(text) = serde_json::to_vec(item) {
            let mut hasher = DefaultHasher::new();
            hasher.write(&text);
            self.0 = self.0.wrapping_add(hasher.finish());
        }
    }

    /// Never 0, which programs take for "not known yet"
    pub fn finish(self) -> u64 {
        (self.0 & BITS_KEPT_IN_JSON).max(1)
    }
}
