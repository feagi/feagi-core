use crate::basis::brain_region::BrainRegionID;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::data::containers::brain_region::{BrainRegionContainer, BrainRegionHierarchyContextInner, BrainRegionHierarchyContextRoot};
use crate::data::containers::cortical_area::CorticalAreaContainer;
use crate::data::containers::{ContainerWithContext, GenomeObjectMetadata};
use crate::data::genomes::Genome;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use sealed::{GenesisDensityGeneratorOnly, GenesisDensityStorageOrGenerator};
use std::collections::HashMap;
use feagi_connectome::connectome_models::neuron_models::models::exclusive_power::quantizations::NMExclusivePowerQuantKind;
use feagi_connectome::connectome_models::neuron_models::models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use feagi_connectome::connectome_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use crate::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNGSTD;
use crate::basis::cortical_area::{CorticalSubType, CorticalSubTypeNM};
use crate::basis::cortical_area::foundation::power::CSTFoundationPower;
// TODO naming disagreements with team, settle this asap!

/// A storage genome that cannot store per element data. Light on memory but cannot hold trained
/// data
pub type GenomeStorageLite<FIQ: FeagiIndexQuantization> = GenomeStorage<FIQ, GenesisDensityGeneratorOnly>;

/// A storage genome that has the ability to hold per element data. Can hold trained data
pub type GenomeStorageFull<FIQ: FeagiIndexQuantization> = GenomeStorage<FIQ, GenesisDensityStorageOrGenerator>;

/// Enum covering either Lite or Full Storage Genome
pub enum GenomeStorageLiteOrFull<FIQ: FeagiIndexQuantization> {
    Lite(GenomeStorageLite<FIQ>),
    Full(GenomeStorageFull<FIQ>)
}

/// A genome that is meant to be exported and saved, and importable again. It prioritizes size over
/// speed.
pub struct GenomeStorage<FIQ: FeagiIndexQuantization, Density: sealed::GenesisDensity> {
    pub(crate) target_frequency: TargetFrequency,
    pub(crate) root_brain_region: ContainerWithContext<BrainRegionContainer<BrainRegionHierarchyContextRoot>, ()>,
    pub(crate) inner_brain_regions: HashMap<BrainRegionID, ContainerWithContext<BrainRegionContainer<BrainRegionHierarchyContextInner>, ()>>,
    pub(crate) cortical_areas: HashMap<CorticalIdentifier, ContainerWithContext<CorticalAreaContainer<FIQ, Density::NeurogenesisTag<FIQ>>, ()>>,
}

impl<FIQ: FeagiIndexQuantization, Density: sealed::GenesisDensity> GenomeStorage<FIQ, Density> {

    pub fn new_void_genome_now( // TODO maybe dont expose this public, have essentials instead exposed
        root_region_metadata: GenomeObjectMetadata,
        starting_freq: TargetFrequency) -> Self {

        let root_id = BrainRegionID::new_now();
        let ancestry_id = root_id.clone().into();

        let root = BrainRegionContainer::new_root(
            ancestry_id,
            root_region_metadata,
            root_id
        );

        Self {
            target_frequency: starting_freq,
            root_brain_region: ContainerWithContext::new(root, ()),
            inner_brain_regions: HashMap::new(),
            cortical_areas: HashMap::new(),
        }

    }
}

impl<FIQ: FeagiIndexQuantization> GenomeStorage<FIQ, GenesisDensityGeneratorOnly> {
    pub fn new_essentials_genome_now(
        starting_freq: TargetFrequency
    ) -> Self {

        let root_metadata = GenomeObjectMetadata {
            name: "The Essentials Genome 2".to_string(),
            description: "https://www.youtube.com/watch?v=wAGcb4IuVVw".to_string(),
        };

        let mut void = Self::new_void_genome_now(root_metadata, starting_freq);
        let root_id = void.get_root_brain_region_id();
        // Add Power

        {
            let request = CSTFoundationPower::new_default_spawning_request_for::<FIQ, NMExclusivePowerQuantFloat32>(());
            let cortical_id = request.roll_valid_cortical_identifier(&CorticalIDInnerRNGSTD).unwrap();
            let neurogenesis = request.copy_neurogenesis_as_generator();


            let container = ContainerWithContext::new(
                CorticalAreaContainer::new(
                    GenomeObjectMetadata {
                        name: "Power".to_string(),
                        description: "".to_string()
                    },
                    Default::default(),
                    root_id.clone(),
                    neurogenesis
                ),
                ()
            );
            void.cortical_areas.insert(
                cortical_id, container
            );
        }
        void
    }
}

impl<FIQ: FeagiIndexQuantization, Density: sealed::GenesisDensity> Genome<FIQ> for GenomeStorage<FIQ, Density> {
    type BrainRegionContext = ();
    type CorticalAreaContext = ();
    type NeurogenesisTag = Density::NeurogenesisTag<FIQ>;

    fn get_root_brain_region(&self) -> &ContainerWithContext<BrainRegionContainer<BrainRegionHierarchyContextRoot>, ()> {
        &self.root_brain_region
    }

    fn get_inner_brain_regions(&self) -> &HashMap<BrainRegionID, ContainerWithContext<BrainRegionContainer<BrainRegionHierarchyContextInner>, ()>> {
        &self.inner_brain_regions
    }

    fn get_cortical_areas(&self) -> &HashMap<CorticalIdentifier, ContainerWithContext<CorticalAreaContainer<FIQ, Self::NeurogenesisTag>, ()>> {
        &self.cortical_areas
    }
}



// TODO this seems redudant?
pub(crate) mod sealed {
    use feagi_connectome::connectome_models::neuron_models::models::NMNeurogenesisTagType;
    use feagi_connectome::connectome_models::neuron_models::models::{NMNeurogenesisGeneratorTag, NMNeurogenesisStorageOrGeneratorTag};
    use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;

    /// Defines the forms of neurogenesis allowed, as the tag selecting them
    pub trait GenesisDensity {
        type NeurogenesisTag<FIQ: FeagiIndexQuantization>: NMNeurogenesisTagType<FIQ>;
    }
    
    /// Allows the use of storage or generator types (storage being a full replica but very large in memory)
    pub struct GenesisDensityStorageOrGenerator;
    
    impl GenesisDensity for GenesisDensityStorageOrGenerator {
        type NeurogenesisTag<FIQ: FeagiIndexQuantization> = NMNeurogenesisStorageOrGeneratorTag<FIQ>;
    }

    /// Allows only the use of generator representations, which recreates data from parameters but
    /// is less memory intensive
    pub struct GenesisDensityGeneratorOnly;

    impl GenesisDensity for GenesisDensityGeneratorOnly {
        type NeurogenesisTag<FIQ: FeagiIndexQuantization> = NMNeurogenesisGeneratorTag<FIQ>;
    }
}

