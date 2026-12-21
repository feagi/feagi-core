//! What can be asked about memory areas and changed in them between bursts, with every array left as it is

use crate::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::parallel_burst_engines::rayon_engine::connectome::RayonConnectome;
use burst_basis::connectome_editing::{
    ConnectomeEditError, ConnectomeEditHandler, ConnectomeEditQueryMemoryArea, ConnectomeEditResultantQueryMemoryArea, ConnectomeEditStep,
    MemoryAreaReport,
};
use connectome_basis::quantization_levels::FeagiIndexQuantization;

/// Answers what one memory area holds. Changes nothing
impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditQueryMemoryArea<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditQueryMemoryArea<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeEditQueryMemoryArea<FIQ> as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        let report = data
            .memory_areas
            .areas
            .iter()
            .find(|area| area.cortical_index == edit.area)
            .and_then(|area| {
                let saved = &data
                    .cortical_model_data
                    .memory_fire_hashing_32_bit
                    .get(area.cortical_quant_index)?
                    .internal;
                let counters = &saved.counters;
                Some(MemoryAreaReport {
                    memories: counters.in_use(),
                    long_term: counters.long_term(),
                    // An area with more slots than this can't be added
                    slots: area.slots as u32,
                    evicted: counters.evicted(),
                    no_room: counters.no_room(),
                    blocked: counters.blocked(),
                    matched: counters.matched(),
                    is_learning_frozen: saved.is_learning_frozen,
                })
            });
        Ok(ConnectomeEditResultantQueryMemoryArea(report))
    }
}
