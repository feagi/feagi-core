//! Removes axon bundles: cuts synapses, frees slots, unlists them, redoes input slots and output counts. Checked by `bundle_removal_tests`.

use crate::burst_cpu::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::connectome::RayonConnectome;
use crate::burst_basis::connectome_editing::AxonBundleRemovalRefusal;
use crate::burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeResultantAxonBundleRemove, ConnectomeReshapeStep, ConnectomeReshapeStepAxonBundleRemove, ConnectomeReshapeStepHandler,
};
use crate::connectome_basis::modulation::ModulatorListIndex;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::EngineAxonBundleIndex;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepAxonBundleRemove<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_reshape(
        &mut self,
        step: ConnectomeReshapeStepAxonBundleRemove<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeReshapeStepAxonBundleRemove<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {
        // Before the first change
        for bundle in &step.bundles {
            if let Some(refusal) = self.bundle_removal_refusal(bundle, data) {
                return Err(ConnectomeReshapeError::from_bundle_removal_refusal(*bundle, refusal));
            }
        }
        let mut places = step.bundles.clone();
        places.sort_unstable_by_key(|bundle| bundle.quant_to_usize());
        if let Some(twice) = places.windows(2).find(|pair| pair[0] == pair[1]) {
            return Err(ConnectomeReshapeError::RemoveAxonBundleNamedTwice(twice[0]));
        }
        self.remove_bundles(&step.bundles, data)
    }
}

impl<FIQ: FeagiIndexQuantization> RayonConnectomeAllocator<FIQ> {
    /// Why the axon bundle can't be removed, if it can't. Changes nothing. The step and the check that asks before it ask this
    pub(super) fn bundle_removal_refusal(
        &self,
        bundle: &EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>,
        data: &RayonConnectome<FIQ>,
    ) -> Option<AxonBundleRemovalRefusal> {
        if self.axon_bundles.get(bundle.quant_to_usize()).and_then(Option::as_ref).is_none() {
            return Some(AxonBundleRemovalRefusal::Missing);
        }
        let Some(table) = data.table_axon_bundle.axon_bundle_lookups.get(*bundle) else {
            return Some(AxonBundleRemovalRefusal::Missing);
        };
        if table.modulation != ModulatorListIndex::NONE {
            return Some(AxonBundleRemovalRefusal::HasMappingList);
        }
        None
    }

    /// Everything was checked, so only a damaged connectome fails from here on
    fn remove_bundles(
        &mut self,
        bundles: &[EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>],
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<ConnectomeReshapeResultantAxonBundleRemove, ConnectomeReshapeError<FIQ>> {
        let cuts = self.cut_synapses(bundles, data)?;
        self.free_bundles(&cuts, data)?;
        // One lay-out per destination and one count per source. A removal leaves fewer inputs, so a plan can't fail
        for destination in each_once::<FIQ>(cuts.iter().map(|cut| cut.destination)) {
            let plan = self.plan_input_slots(&destination, data)?;
            self.lay_out_input_slots(&destination, plan, data)?;
        }
        for source in each_once::<FIQ>(cuts.iter().map(|cut| cut.source)) {
            self.recount_outgoing_connections(&source, data)?;
        }
        Ok(ConnectomeReshapeResultantAxonBundleRemove)
    }
}

/// The areas of the list, each once, by their index
fn each_once<FIQ: FeagiIndexQuantization>(
    areas: impl Iterator<Item = EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>>,
) -> Vec<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>> {
    let mut areas: Vec<_> = areas.collect();
    areas.sort_unstable_by_key(|area| area.quant_to_usize());
    areas.dedup();
    areas
}
