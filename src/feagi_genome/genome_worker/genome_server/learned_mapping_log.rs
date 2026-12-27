//! Warns once for each learned mapping that ran full, querying the engine only when its count changes, never inside a burst.

use crate::feagi_genome::basis::cortical_mapping::learned_mapping::CorticalMappingLearnedMappingIdentifier;
use crate::feagi_genome::data::genomes::designer::GenomeDesigner;
use crate::basis::feagi_warn;
use crate::basis::observability::component;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::collections::HashSet;

/// A learned mapping that ran full, as the log names it
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::feagi_genome) struct FullLearnedMapping {
    pub(in crate::feagi_genome) source_name: String,
    pub(in crate::feagi_genome) destination_name: String,
    /// The most links it holds
    pub(in crate::feagi_genome) most_links: u32,
}

/// What the genome manager remembers of the learned mappings it has named
#[derive(Debug, Default)]
pub(in crate::feagi_genome) struct LearnedMappingLog {
    /// How many mappings were ever full in the newest metrics at the last look, which is none for a brain that was just loaded
    pub(in crate::feagi_genome) last_filled: u32,
    /// The mappings that were named. Once per mapping while the brain is loaded: one that is removed and made again is new
    pub(in crate::feagi_genome) named: HashSet<CorticalMappingLearnedMappingIdentifier>,
}

impl LearnedMappingLog {
    /// Call on every genome manager pass with `learned_mappings_filled`; warns once per newly full mapping and returns those.
    pub(in crate::feagi_genome) async fn look<FIQ: FeagiIndexQuantization>(
        &mut self,
        filled: Option<u32>,
        designer: &mut GenomeDesigner<FIQ>,
    ) -> Vec<FullLearnedMapping> {
        let full = self.find_full(filled, designer).await;
        for mapping in &full {
            feagi_warn!(
                component::GENOME,
                "The learned mapping from {} to {} is full at {} links, so it makes no new links. The links it has go on working and learning",
                mapping.source_name,
                mapping.destination_name,
                mapping.most_links
            );
        }
        full
    }

    /// The mappings to write about, and notes them as named
    async fn find_full<FIQ: FeagiIndexQuantization>(&mut self, filled: Option<u32>, designer: &mut GenomeDesigner<FIQ>) -> Vec<FullLearnedMapping> {
        // A mapping that is gone is forgotten, so that one made again with the same ends is new
        if !self.named.is_empty() {
            self.named.retain(|id| designer.get_learned_mappings().contains_key(id));
        }
        let Some(filled) = filled else { return Vec::new() };
        if filled == self.last_filled {
            return Vec::new();
        }
        self.last_filled = filled;

        // In the order of their IDs, so that the lines are always in the same order
        let mut asked: Vec<(Vec<u8>, CorticalMappingLearnedMappingIdentifier)> = designer
            .get_learned_mappings()
            .keys()
            .filter(|id| !self.named.contains(*id))
            .filter_map(|id| id.sort_key().ok().map(|key| (key, *id)))
            .collect();
        asked.sort_by(|left, right| left.0.cmp(&right.0));
        let mut full = Vec::new();
        for (_, id) in asked {
            let Ok(Some(report)) = designer.query_learned_mapping(id.source, id.destination).await else {
                continue;
            };
            if !report.was_ever_full {
                continue;
            }
            let name_of = |area| {
                designer
                    .get_cortical_area(&area)
                    .map_or_else(|| area.to_string(), |(container, _)| container.metadata.name.clone())
            };
            full.push(FullLearnedMapping {
                source_name: name_of(id.source),
                destination_name: name_of(id.destination),
                most_links: report.most_links,
            });
            self.named.insert(id);
        }
        full
    }
}
