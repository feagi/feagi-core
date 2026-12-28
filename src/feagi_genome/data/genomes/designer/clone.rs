//! Copying a cortical area of the genome, with its mappings

use super::modulators::LeftOut;
use super::board::BoardArea;
use super::mapping_edit::PreparedRules;
use super::{BoardRuleError, CreateMemoryInputError, GenomeConnectomeEditError, GenomeDesigner, ReplaceMappingError};
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNGSTD;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierParseError};
use crate::feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::feagi_genome::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::feagi_genome::basis::cortical_area::CorticalSubType;
use crate::feagi_genome::basis::cortical_mapping::learned_mapping::{CorticalMappingLearnedMapping, CorticalMappingLearnedMappingIdentifier};
use crate::feagi_genome::basis::cortical_mapping::memory_input::CorticalMappingMemoryInputIdentifier;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::CorticalMappingVoxelToVoxelIdentifier;
use crate::feagi_genome::data::containers::cortical_area::CorticalAreaContainer;
use crate::feagi_genome::data::containers::{GenomeObjectMetadata, GenomeObjectPositioning};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::replay::MOST_REPLAY_TWINS;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;

/// Why an area could not be copied. After each except `Connectome` the genome is as it was
#[derive(Debug, thiserror::Error)]
pub(in crate::feagi_genome) enum CloneCorticalAreaError<FIQ: FeagiIndexQuantization> {
    #[error("Cortical area of ID {0} does not exist")]
    CorticalAreaNotFound(CorticalIdentifier),
    /// The others are of a kind of which there can't be a second one, or are held together with other areas
    #[error("Cortical area {0} is not a custom or memory area")]
    NotCustomArea(CorticalIdentifier),
    /// The copy would be connected across the edge of a region without being a port of it
    #[error(transparent)]
    BoardRule(#[from] BoardRuleError),
    /// A twin is written by its memory area only
    #[error("Cortical area {0} plays back a memory, and that connection can't be copied")]
    MemoryInputNotCloneable(CorticalIdentifier),
    #[error(transparent)]
    InvalidCorticalID(#[from] CorticalIdentifierParseError),
    #[error("The new ID {0} is taken")]
    CollidingCorticalID(CorticalIdentifier),
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    #[error("The connectome did not add the area: {0}")]
    AreaRefused(GenomeConnectomeEditError<FIQ>),
    #[error("The mappings can't be copied: {0}")]
    MappingsRefused(ReplaceMappingError<FIQ>),
    #[error("The memory connections can't be copied: {0}")]
    MemoryInputRefused(CreateMemoryInputError<FIQ>),
    #[error(transparent)]
    Connectome(#[from] GenomeConnectomeEditError<FIQ>),
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Clones a custom or memory area with settings, modulators and connections (memory inputs get own twins); learned data is not copied.
    /// No memory is forgotten, the copy goes again if connections are refused, and the connectome is paused once.
    pub(in crate::feagi_genome) async fn clone_cortical_area(
        &mut self,
        source: CorticalIdentifier,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        with_mappings: bool,
        id: Option<CorticalIdentifier>,
    ) -> Result<CorticalIdentifier, CloneCorticalAreaError<FIQ>> {
        let result = self.clone_cortical_area_edit(source, metadata, positioning, with_mappings, id).await;
        self.refresh_ports();
        result
    }

    async fn clone_cortical_area_edit(
        &mut self,
        source: CorticalIdentifier,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        with_mappings: bool,
        id: Option<CorticalIdentifier>,
    ) -> Result<CorticalIdentifier, CloneCorticalAreaError<FIQ>> {
        use CloneCorticalAreaError as Error;
        if self.is_engine_damaged {
            return Err(Error::EngineDamaged);
        }
        let (area, _) = self.cortical_areas.get(&source).ok_or(Error::CorticalAreaNotFound(source))?;
        let is_memory = CSTProcessingMemory::owns_cortical_identifier(&source);
        if !is_memory && !CSTProcessingInterconnect::owns_cortical_identifier(&source) {
            return Err(Error::NotCustomArea(source));
        }
        if with_mappings && self.memory_inputs.values().any(|input| input.twin == Some(source)) {
            return Err(Error::MemoryInputNotCloneable(source));
        }
        let copy_id = match (id, is_memory) {
            (Some(id), _) => id,
            (None, true) => CSTProcessingMemory::wrap_cortical_identifier_from_data_and_context((), &CorticalIDInnerRNGSTD)?,
            (None, false) => CSTProcessingInterconnect::wrap_cortical_identifier_from_data_and_context((), &CorticalIDInnerRNGSTD)?,
        };
        if self.contains_cortical_area_id(&copy_id) {
            return Err(Error::CollidingCorticalID(copy_id));
        }
        let board_copy = BoardArea {
            region: area.parent_region,
            name: metadata.name.clone(),
        };
        let mut copy = CorticalAreaContainer::new(
            metadata,
            positioning,
            area.parent_region,
            area.neurogenesis.copy_neurogenesis_as_generator(),
            None,
            area.modulators.clone(),
        );
        copy.visible = area.visible;
        copy.sub_group = area.sub_group.clone();
        let has_modulators = !copy.modulators.is_empty();
        let (inputs, learned) = match with_mappings {
            true => (
                self.memory_inputs_of_copy(source, copy_id)?,
                self.learned_mappings_of_copy(source, copy_id),
            ),
            false => (Vec::new(), Vec::new()),
        };
        let learned_lists = learned.iter().filter(|(_, mapping)| !mapping.modulators.is_empty()).count();
        self.check_lists_fit(usize::from(has_modulators) + learned_lists)?;
        let mappings = match with_mappings {
            true => self.prepare_mappings_of_copy(source, copy_id).map_err(Error::MappingsRefused)?,
            false => Vec::new(),
        };

        // The copy is on no list of ports, so what it is connected to across an edge is refused before it is made. The twins the copy
        // gets are not judged, as making a twin never is
        let wires: Vec<(CorticalIdentifier, CorticalIdentifier)> = mappings
            .iter()
            .filter(|(_, rules)| !rules.is_empty())
            .map(|(pair, _)| (pair.source, pair.destination))
            .chain(inputs.iter().map(|id| (id.source, id.memory)))
            .chain(learned.iter().map(|(pair, _)| (pair.source, pair.destination)))
            .collect();
        let mut board = self.board();
        board.areas.insert(copy_id, board_copy);
        board.check_new_wires(&wires)?;

        let edit_paused = self.edit_will_pause();
        let result = match self.insert_cortical_area(copy_id, copy).await {
            Err(error) => Err(Error::AreaRefused(error)),
            Ok(()) => {
                let mut connected = self.connect_copy(mappings, inputs, learned).await;
                if connected.is_ok() && (has_modulators || learned_lists > 0) {
                    connected = self.send_modulators().await.map_err(Error::Connectome);
                }
                match connected {
                    Ok(()) => Ok(()),
                    Err(error) => match self.is_engine_damaged {
                        true => Err(Error::EngineDamaged),
                        false => self.take_copy_away(copy_id).await.and(Err(error)),
                    },
                }
            }
        };
        let resumed = self.resume_after_edit(edit_paused).await;
        result?;
        resumed?;
        Ok(copy_id)
    }

    /// The memory inputs of the copy, from those the area is the source or the memory area of. A memory area that would need one twin
    /// too many is refused here
    fn memory_inputs_of_copy(
        &self,
        area: CorticalIdentifier,
        copy: CorticalIdentifier,
    ) -> Result<Vec<CorticalMappingMemoryInputIdentifier>, CloneCorticalAreaError<FIQ>> {
        let mut inputs = Vec::new();
        for (id, input) in &self.memory_inputs {
            if id.memory == area {
                inputs.push(CorticalMappingMemoryInputIdentifier {
                    source: id.source,
                    memory: copy,
                });
            }
            if id.source == area {
                let twins = self
                    .memory_inputs
                    .iter()
                    .filter(|(other, input)| other.memory == id.memory && input.twin.is_some())
                    .count();
                if input.twin.is_some() && twins >= usize::from(MOST_REPLAY_TWINS) {
                    return Err(CloneCorticalAreaError::MemoryInputRefused(CreateMemoryInputError::TooManyTwins(
                        id.memory,
                    )));
                }
                inputs.push(CorticalMappingMemoryInputIdentifier {
                    source: copy,
                    memory: id.memory,
                });
            }
        }
        inputs.sort_by_key(|id| (id.source.to_bytes(), id.memory.to_bytes()));
        Ok(inputs)
    }

    /// Every learned mapping from or to the area, for the copy. One of the area to itself becomes one of the copy to itself
    fn learned_mappings_of_copy(
        &self,
        area: CorticalIdentifier,
        copy: CorticalIdentifier,
    ) -> Vec<(CorticalMappingLearnedMappingIdentifier, CorticalMappingLearnedMapping)> {
        let instead = |id: CorticalIdentifier| if id == area { copy } else { id };
        let mut learned: Vec<_> = self
            .learned_mappings
            .iter()
            .filter(|(pair, _)| pair.source == area || pair.destination == area)
            .map(|(pair, mapping)| {
                let of_copy = CorticalMappingLearnedMappingIdentifier {
                    source: instead(pair.source),
                    destination: instead(pair.destination),
                };
                (of_copy, mapping.clone())
            })
            .collect();
        learned.sort_by_key(|(pair, _)| (pair.source.to_bytes(), pair.destination.to_bytes()));
        learned
    }

    /// Makes the connections of a copy that is in the genome: mappings, then memory inputs, then learned mappings
    async fn connect_copy(
        &mut self,
        mappings: Vec<(CorticalMappingVoxelToVoxelIdentifier, PreparedRules<FIQ>)>,
        inputs: Vec<CorticalMappingMemoryInputIdentifier>,
        learned: Vec<(CorticalMappingLearnedMappingIdentifier, CorticalMappingLearnedMapping)>,
    ) -> Result<(), CloneCorticalAreaError<FIQ>> {
        use CloneCorticalAreaError as Error;
        if !mappings.is_empty() {
            self.rebuild_mappings(mappings)
                .await
                .map_err(Error::MappingsRefused)?
                .map_err(Error::Connectome)?;
        }
        for id in inputs {
            self.create_memory_input(id.source, id.memory, None).await.map_err(Error::MemoryInputRefused)?;
        }
        for (pair, mapping) in learned {
            self.insert_learned_mapping(pair, mapping).await?;
        }
        Ok(())
    }

    /// Removes a copy that could not be connected. Its memory inputs go first, as that takes their twins too
    async fn take_copy_away(&mut self, copy: CorticalIdentifier) -> Result<(), CloneCorticalAreaError<FIQ>> {
        let has_modulators = self.has_modulators(LeftOut::Areas(&[copy]));
        // The connectome removes nothing that still has a list of modulators
        let mut removed = self.leave_out_modulators(LeftOut::Areas(&[copy])).await.map_err(CloneCorticalAreaError::from);
        if removed.is_ok() {
            removed = self.remove_copy(copy).await;
        }
        if removed.is_err() && has_modulators {
            // What stays of the copy gets its lists again, or the engine is damaged
            let _ = self.restore_modulators().await;
        }
        removed
    }

    async fn remove_copy(&mut self, copy: CorticalIdentifier) -> Result<(), CloneCorticalAreaError<FIQ>> {
        let inputs: Vec<CorticalMappingMemoryInputIdentifier> = self
            .memory_inputs
            .keys()
            .filter(|id| id.source == copy || id.memory == copy)
            .copied()
            .collect();
        for id in inputs {
            if self.remove_memory_input(id).await.is_err() {
                // The twin would stay without an owner
                self.is_engine_damaged = true;
                return Err(CloneCorticalAreaError::EngineDamaged);
            }
        }
        Ok(self.delete_one_cortical_area(&copy).await?)
    }
}
