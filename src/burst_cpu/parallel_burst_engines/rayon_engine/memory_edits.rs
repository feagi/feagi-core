//! What can be asked about memory areas and changed in them between bursts, with every array left as it is

use crate::burst_cpu::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::connectome::RayonConnectome;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::memory::{count_as_reported, RayonMemoryModel};
use crate::burst_basis::connectome_editing::{
    ConnectomeEditError, ConnectomeEditHandler, ConnectomeEditQueryMemoryArea, ConnectomeEditResultantQueryMemoryArea, ConnectomeEditStep,
    MemoryAreaReport,
};
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantKind;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;

type Area<FIQ> = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;

impl<FIQ: FeagiIndexQuantization> RayonConnectome<FIQ> {
    /// None if there is no such area, or it is not a memory area
    pub(super) fn memory_area_report(&self, area: Area<FIQ>) -> Option<MemoryAreaReport> {
        match self.memory_areas.kind_of(area)? {
            NMFeagiLegacyMemoryQuantKind::Standard32Bit(_) => self.memory_area_report_of::<NMFeagiLegacyMemoryQuantStandard32Bit>(area),
        }
    }

    /// The area must be of the quantization `NM`, as `kind_of` says
    fn memory_area_report_of<NM: RayonMemoryModel>(&self, area: Area<FIQ>) -> Option<MemoryAreaReport> {
        let (area, counters, is_learning_frozen) = self.memory_saved::<NM>(area)?;
        Some(MemoryAreaReport {
            memories: count_as_reported(counters.in_use),
            long_term: count_as_reported(counters.long_term),
            // An area with more slots than this can't be added
            slots: area.slots as u32,
            evicted: counters.evicted,
            no_room: counters.no_room,
            blocked: counters.blocked,
            matched: counters.matched,
            is_learning_frozen,
        })
    }
}

/// Answers what one memory area holds. Changes nothing
impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditQueryMemoryArea<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditQueryMemoryArea<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeEditQueryMemoryArea<FIQ> as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        Ok(ConnectomeEditResultantQueryMemoryArea(data.memory_area_report(edit.area)))
    }
}
