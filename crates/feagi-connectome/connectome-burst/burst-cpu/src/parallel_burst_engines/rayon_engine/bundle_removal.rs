//! Removing one axon bundle. The synapses are cut out of every array, the slots are freed, and the bundle leaves the lists of its two
//! areas. The destination's input slots are laid out again and the source's outgoing connections counted again. These are the functions
//! that removing an area uses. `bundle_removal_tests` compares a brain after a removal with one that was made without the bundle

use crate::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::parallel_burst_engines::rayon_engine::connectome::RayonConnectome;
use burst_basis::connectome_editing::AxonBundleRemovalRefusal;
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeResultantAxonBundleRemove, ConnectomeReshapeStep, ConnectomeReshapeStepAxonBundleRemove, ConnectomeReshapeStepHandler,
};
use connectome_basis::modulation::MappingModulationIndex;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::synapse_models::voxel_to_voxel::EngineAxonBundleIndex;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepAxonBundleRemove<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_reshape(
        &mut self,
        step: ConnectomeReshapeStepAxonBundleRemove<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeReshapeStepAxonBundleRemove<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {
        // Before the first change
        if let Some(refusal) = self.bundle_removal_refusal(&step.bundle, data) {
            return Err(ConnectomeReshapeError::from_bundle_removal_refusal(step.bundle, refusal));
        }
        self.remove_bundle(step.bundle, data)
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
        if table.modulation != MappingModulationIndex::NONE {
            return Some(AxonBundleRemovalRefusal::HasMappingList);
        }
        None
    }

    /// Everything was checked, so only a damaged connectome fails from here on
    fn remove_bundle(
        &mut self,
        bundle: EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<ConnectomeReshapeResultantAxonBundleRemove, ConnectomeReshapeError<FIQ>> {
        let cuts = self.cut_synapses(&[bundle], data)?;
        let cut = cuts.first().ok_or(ConnectomeReshapeError::UnknownFailure)?;
        let (source, destination) = (cut.source, cut.destination);
        self.free_bundles(&cuts, data)?;
        // One lay-out and one count, also for a bundle from an area to itself. A removal leaves fewer inputs, so the plan can't fail
        let plan = self.plan_input_slots(&destination, None, data)?;
        self.lay_out_input_slots(&destination, plan, data)?;
        self.recount_outgoing_connections(&source, data)?;
        Ok(ConnectomeReshapeResultantAxonBundleRemove)
    }
}
