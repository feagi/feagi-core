//! Editing memory areas while the brain runs

use super::*;
use feagi_connectome::connectome_burst::burst_basis::connectome_editing::{ConnectomeEditQueryMemoryArea, MemoryAreaReport};

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Asks the connectome, without pausing it, what a memory area holds. `None` if the area doesn't exist or is not a memory area
    pub(crate) async fn query_memory_area(&mut self, area: &CorticalIdentifier) -> Result<Option<MemoryAreaReport>, GenomeConnectomeEditError<FIQ>> {
        let Some((_, context)) = self.cortical_areas.get(area) else {
            return Ok(None);
        };
        let ConnectomeEditResultantEnum::QueryMemoryArea(answer) =
            self.request_edit(ConnectomeEditQueryMemoryArea { area: context.cortical_area_index }.into()).await?
        else {
            return Err(FeagiRequestResponseError::UnexpectedResponse.into());
        };
        Ok(answer.0)
    }
}
