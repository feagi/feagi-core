use crate::basis::brain_region::BrainRegionID;
use crate::basis::cortical_area::CorticalTypedSpawningValidated;
use crate::genome::containers::{GenomeObjectMetadata, GenomeObjectPositioning};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_burst::burst_basis::connectome_editing::{ConnectomeEditNothing, ConnectomeEditStep};
use feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::ConnectomeReshapeStepCorticalAreaAdd;
use brain_region::*;
use cortical_area::*;

/// One step of editing the genome, with or without connectome consequences
pub(crate) trait GenomeEditCommandStep<FIQ: FeagiIndexQuantization>: {

    /// What Edit should be ran
    type ConnectomeStep: ConnectomeEditStep<FIQ>;

    fn spawn_connectome_step(&self) -> Self::ConnectomeStep;

    fn apply_command_to_storage_genome(self, storage_genome: ());

    fn apply_command_to_designer_genome(self, connectome_response: <Self::ConnectomeStep as ConnectomeEditStep<FIQ>>::Resultant,  designer_genome: ());

    // TODO add to genomes (specific types, with or without connectome result)
}

pub(crate) enum GenomeEditCommandStepEnum<FIQ: FeagiIndexQuantization> {
    BrainRegionAdd(GenomeEditCommandStepBrainRegionAdd),
    //BrainRegionEditmetadata
    //BrainRegionEditParent
    //BrainRegionDeleteEmpty
    CorticalAreaAdd(GenomeEditCommandStepCorticalAreaAdd<FIQ>),
    //CorticalAreaEditMetaData
    //CorticalAreaEditPropertiesInPlace
    //CorticalAreaEditPropertiesAllocating
    //CorticalAreaDelete
    ConnectivityRuleAdd()
    //Mappings renable...
}

/// Commands related to brain regions
pub(crate) mod brain_region {
    use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
    use feagi_connectome::connectome_burst::burst_basis::connectome_editing::{ConnectomeEditNothing, ConnectomeEditStep};
    use crate::basis::brain_region::BrainRegionID;
    use crate::genome::containers::{GenomeObjectMetadata, GenomeObjectPositioning};
    use crate::genome::editing::genome_edit_commands::GenomeEditCommandStep;

    //region Brain Region Add
    /// Command for adding an empty brain region to an existing genome
    #[derive(Clone, Debug)]
    pub(crate) struct GenomeEditCommandStepBrainRegionAdd {
        pub metadata: GenomeObjectMetadata,
        pub positioning: GenomeObjectPositioning,
        pub this_id: BrainRegionID,
        pub parent_region_id: BrainRegionID,
    }

    impl<FIQ: FeagiIndexQuantization> GenomeEditCommandStep<FIQ> for GenomeEditCommandStepBrainRegionAdd {
        type ConnectomeStep = ConnectomeEditNothing<FIQ>;

        fn spawn_connectome_step(&self) -> Self::ConnectomeStep {
            ConnectomeEditNothing::new()
        }

        fn apply_command_to_storage_genome(self, storage_genome: ()) {
            todo!()
        }

        fn apply_command_to_designer_genome(self, connectome_response: <Self::ConnectomeStep as ConnectomeEditStep<FIQ>>::Resultant, designer_genome: ()) {
            todo!()
        }
    }

    //endregion
    
}

/// Commands related to cortical areas
pub(crate) mod cortical_area {

    //region Cortical Area Add

    use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
    use feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditStep;
    use feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::ConnectomeReshapeStepCorticalAreaAdd;
    use crate::basis::brain_region::BrainRegionID;
    use crate::basis::cortical_area::CorticalTypedSpawningValidated;
    use crate::genome::containers::{GenomeObjectMetadata, GenomeObjectPositioning};
    use crate::genome::editing::genome_edit_commands::GenomeEditCommandStep;

    /// Command for adding a cortical area to an existing brain region
    #[derive(Clone, Debug)]
    pub struct GenomeEditCommandStepCorticalAreaAdd<FIQ: FeagiIndexQuantization> {
        pub metadata: GenomeObjectMetadata,
        pub positioning: GenomeObjectPositioning,
        pub parent_region: BrainRegionID,
        pub spawner: CorticalTypedSpawningValidated<FIQ>
    }

    impl<FIQ: FeagiIndexQuantization> GenomeEditCommandStep<FIQ> for GenomeEditCommandStepCorticalAreaAdd<FIQ> {
        type ConnectomeStep = ConnectomeReshapeStepCorticalAreaAdd<FIQ>;

        fn spawn_connectome_step(&self) -> Self::ConnectomeStep {
            todo!()
        }

        fn apply_command_to_storage_genome(self, storage_genome: ()) {
            todo!()
        }

        fn apply_command_to_designer_genome(self, connectome_response: <Self::ConnectomeStep as ConnectomeEditStep<FIQ>>::Resultant, designer_genome: ()) {
            todo!()
        }
    }

    //endregion
    
}

pub(crate) mod connectivity_rules {
    use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
    use feagi_connectome::connectome_burst::burst_basis::connectome_editing::{ConnectomeEditNothing, ConnectomeEditStep};
    use crate::basis::connectivity_rule::UserDefinedConnectivityRuleEnum;
    use crate::genome::containers::GenomeObjectMetadata;
    use crate::genome::editing::genome_edit_commands::GenomeEditCommandStep;

    /// Command for adding a user defined connectivity rule
    #[derive(Clone, Debug)]
    pub struct GenomeEditCommandStepUserDefinedConnectivityRuleAdd<FIQ: FeagiIndexQuantization> {
        pub metadata: GenomeObjectMetadata,
        pub rule: UserDefinedConnectivityRuleEnum<FIQ>,
    }

    impl<FIQ: FeagiIndexQuantization> GenomeEditCommandStep<FIQ> for GenomeEditCommandStepUserDefinedConnectivityRuleAdd<FIQ> {
        type ConnectomeStep = ConnectomeEditNothing<FIQ>;

        fn spawn_connectome_step(&self) -> Self::ConnectomeStep {
            ConnectomeEditNothing::new()
        }

        fn apply_command_to_storage_genome(self, storage_genome: ()) {
            todo!()
        }

        fn apply_command_to_designer_genome(self, connectome_response: <Self::ConnectomeStep as ConnectomeEditStep<FIQ>>::Resultant, designer_genome: ()) {
            todo!()
        }
    }
    
}



