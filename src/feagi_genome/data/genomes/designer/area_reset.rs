//! Putting areas to rest while the brain runs: ordinary areas lose what they hold, memory areas their memories

use super::*;
use crate::feagi_genome::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::{ConnectomeEditAreaReset, ConnectomeEditResultantAreaReset};
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{
    ConnectomeReshapeResultantMemoriesForget, ConnectomeReshapeStepMemoriesForget, ConnectomeReshapeStepResultantEnum,
};

#[derive(Debug, thiserror::Error)]
pub(in crate::feagi_genome) enum AreaResetError<FIQ: FeagiIndexQuantization> {
    #[error("Cortical area of ID {0} does not exist")]
    CorticalAreaNotFound(CorticalIdentifier),
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    #[error(transparent)]
    Connectome(#[from] GenomeConnectomeEditError<FIQ>),
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Resets the areas in one pause, and gives for each how many neurons were put to rest, or memories forgotten. All areas are looked up
    /// first. If a step fails after that, the areas already reset stay reset, and the log names them and the rest
    pub(in crate::feagi_genome) async fn reset_areas(&mut self, areas: &[CorticalIdentifier]) -> Result<Vec<u64>, AreaResetError<FIQ>> {
        if self.is_engine_damaged {
            return Err(AreaResetError::EngineDamaged);
        }
        let mut found = Vec::with_capacity(areas.len());
        for area in areas {
            let (_, context) = self.cortical_areas.get(area).ok_or(AreaResetError::CorticalAreaNotFound(*area))?;
            found.push((context.cortical_area_index, CSTProcessingMemory::owns_cortical_identifier(area)));
        }
        let edit_paused = self.edit_will_pause();
        let reset = self.reset_found(&found).await;
        let resumed = self.resume_after_edit(edit_paused).await;
        let counts = match reset {
            Ok(counts) => counts,
            Err((counts, error)) => {
                let (done, left): (Vec<_>, Vec<_>) = areas.iter().zip(&counts).partition(|(_, count)| count.is_some());
                let ids = |areas: Vec<(&CorticalIdentifier, &Option<u64>)>| areas.iter().map(|(id, _)| format!("{id}")).collect::<Vec<_>>().join(" ");
                feagi_warn!(
                    component::GENOME,
                    "Resetting areas failed. {error}. Reset: [{}]. Not reset: [{}]",
                    ids(done),
                    ids(left)
                );
                return Err(error.into());
            }
        };
        resumed?;
        Ok(counts.into_iter().flatten().collect())
    }

    /// Ordinary areas first, sent ahead, as their edit only writes values. Memory areas reshape it, so they follow one at a time.
    /// On a failure gives the counts of the areas that were reset, and the first error. Does not resume the connectome
    async fn reset_found(
        &mut self,
        found: &[(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, bool)],
    ) -> Result<Vec<Option<u64>>, (Vec<Option<u64>>, GenomeConnectomeEditError<FIQ>)> {
        let mut counts = vec![None; found.len()];
        let ordinary: Vec<usize> = (0..found.len()).filter(|&place| !found[place].1).collect();
        let answers = self
            .request_edits_ahead(ordinary.len(), |edit| {
                ConnectomeEditAreaReset {
                    area: found[ordinary[edit]].0,
                }
                .into()
            })
            .await;
        let mut first_error = None;
        for (&place, answer) in ordinary.iter().zip(answers) {
            match answer {
                Ok(ConnectomeEditResultantEnum::AreaReset(ConnectomeEditResultantAreaReset { neurons })) => {
                    counts[place] = Some(neurons.quant_to_usize() as u64);
                }
                Ok(_) => first_error = first_error.or(Some(FeagiRequestResponseError::UnexpectedResponse.into())),
                Err(error) => first_error = first_error.or(Some(error)),
            }
        }
        if let Some(error) = first_error {
            return Err((counts, error));
        }
        for (place, &(memory_area, is_memory)) in found.iter().enumerate() {
            if !is_memory {
                continue;
            }
            match self.request_edit(ConnectomeReshapeStepMemoriesForget { memory_area }.into()).await {
                Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::MemoriesForget(
                    ConnectomeReshapeResultantMemoriesForget { memories },
                ))) => counts[place] = Some(u64::from(memories)),
                Ok(_) => return Err((counts, FeagiRequestResponseError::UnexpectedResponse.into())),
                Err(error) => return Err((counts, error)),
            }
        }
        Ok(counts)
    }
}
