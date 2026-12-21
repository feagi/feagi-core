//! Copying a cortical area of the genome, with its mappings

use super::{GenomeConnectomeEditError, GenomeDesigner, ReplaceMappingError};
use crate::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNGSTD;
use crate::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierParseError};
use crate::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::basis::cortical_area::CorticalSubType;
use crate::data::containers::cortical_area::CorticalAreaContainer;
use crate::data::containers::{GenomeObjectMetadata, GenomeObjectPositioning};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;

/// Why an area could not be copied. After each except `Connectome` the genome is as it was
#[derive(Debug, thiserror::Error)]
pub(crate) enum CloneCorticalAreaError<FIQ: FeagiIndexQuantization> {
    #[error("Cortical area of ID {0} does not exist")]
    CorticalAreaNotFound(CorticalIdentifier),
    /// The others are of a kind of which there can't be a second one, or are held together with other areas
    #[error("Cortical area {0} is not a custom area")]
    NotCustomArea(CorticalIdentifier),
    /// A copy of the input would need a twin of its own, which is not made here
    #[error("Cortical area {0} is connected to a memory area, and that connection can't be copied")]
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
    #[error(transparent)]
    Connectome(#[from] GenomeConnectomeEditError<FIQ>),
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Makes a second custom area with the size, the neuron settings, the leak and the modulators of another one, in the same region. With its
    /// mappings, the copy is connected as the other one is, by the same modulators too, so that no copy of a gated mapping is open. What those
    /// mappings learned is not copied, and no modulator watches the copy. Everything known is checked first, and the copy
    /// goes again if the connectome refuses its mappings. The connectome is paused once for all of it
    pub(crate) async fn clone_cortical_area(
        &mut self,
        source: CorticalIdentifier,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        with_mappings: bool,
    ) -> Result<CorticalIdentifier, CloneCorticalAreaError<FIQ>> {
        use CloneCorticalAreaError as Error;
        if self.is_engine_damaged {
            return Err(Error::EngineDamaged);
        }
        let (area, _) = self.cortical_areas.get(&source).ok_or(Error::CorticalAreaNotFound(source))?;
        if !CSTProcessingInterconnect::owns_cortical_identifier(&source) {
            return Err(Error::NotCustomArea(source));
        }
        if with_mappings
            && self
                .memory_inputs
                .iter()
                .any(|(id, input)| id.source == source || input.twin == Some(source))
        {
            return Err(Error::MemoryInputNotCloneable(source));
        }
        let copy_id = CSTProcessingInterconnect::wrap_cortical_identifier_from_data_and_context((), &CorticalIDInnerRNGSTD)?;
        if self.contains_cortical_area_id(&copy_id) {
            return Err(Error::CollidingCorticalID(copy_id));
        }
        let copy = CorticalAreaContainer::new(
            metadata,
            positioning,
            area.parent_region,
            area.neurogenesis.copy_neurogenesis_as_generator(),
            None,
            area.leak,
            area.modulators.clone(),
        );
        let has_modulators = !copy.modulators.is_empty();
        self.check_lists_fit(usize::from(has_modulators))?;
        let mappings = match with_mappings {
            true => self.prepare_mappings_of_copy(source, copy_id).map_err(Error::MappingsRefused)?,
            false => Vec::new(),
        };

        let edit_paused = self.edit_will_pause();
        let result = match self.insert_cortical_area(copy_id, copy).await {
            Err(error) => Err(Error::AreaRefused(error)),
            Ok(()) if mappings.is_empty() => Ok(()),
            Ok(()) => match self.rebuild_mappings(mappings).await {
                Ok(resumed) => resumed.map_err(Error::Connectome),
                Err(error) => match self.is_engine_damaged {
                    true => Err(Error::EngineDamaged),
                    false => self
                        .delete_one_cortical_area(&copy_id)
                        .await
                        .map_err(Error::Connectome)
                        .and(Err(Error::MappingsRefused(error))),
                },
            },
        };
        let result = match result {
            Ok(()) if has_modulators => self.restore_modulators().await.map_err(Error::Connectome),
            other => other,
        };
        let resumed = self.resume_after_edit(edit_paused).await;
        result?;
        resumed?;
        Ok(copy_id)
    }
}
