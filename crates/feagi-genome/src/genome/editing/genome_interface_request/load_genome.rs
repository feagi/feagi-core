use crate::basis::brain_region::{BrainRegionAncestryID, BrainRegionID};
use crate::basis::cortical_area::cortical_identifiers::FauxCorticalIdentifier;
use crate::basis::cortical_area::CorticalTypedSpawningRequest;
use crate::genome::genome_object::{GenomeObjectMetadata, GenomeObjectPositioning};
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use serde::{Deserialize, Serialize};











/// Edit Request for loading a genome, replacing whatever was currently loaded
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct GenomeEditRequestLoadGenome<FIQ: FeagiIndexQuantization> {
    root_region_id: BrainRegionID,
    root_ancestry_id: BrainRegionAncestryID,
    genome_metadata: GenomeObjectMetadata,
    target_burst_rate: TargetFrequency,
    steps: Vec<GenomeEditRequestLoadGenomeSteps<FIQ>>,
}

impl<FIQ: FeagiIndexQuantization> GenomeEditRequestLoadGenome<FIQ> {
    pub(crate) fn new(
        root_region_id: BrainRegionID,
        root_ancestry_id: BrainRegionAncestryID,
        genome_metadata: GenomeObjectMetadata,
        target_burst_rate: TargetFrequency,
        steps: Vec<GenomeEditRequestLoadGenomeSteps<FIQ>>,
    ) -> Self {
        Self {
            root_region_id,
            root_ancestry_id,
            genome_metadata,
            target_burst_rate,
            steps,
        }
    }

    // TODO potentially make this one private, we may not want to allow building void genomes but this is a good start point
    /// Builds a new request to reset to a void empty genome, with nothing but the root
    /// brain region. No Cortical areas, No Mappings, No Connectivity Rules
    pub fn new_void_genome(genome_metadata: GenomeObjectMetadata, target_burst_rate: TargetFrequency) -> Self {
        let root_region_id = BrainRegionID::new_now();
        let root_ancestry_id = root_region_id.clone().into();

        Self {
            root_region_id,
            root_ancestry_id,
            genome_metadata,
            target_burst_rate,
            steps: vec![],
        }
    }

    // TODO from storage genome
}

/// A step for loading a genome
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub(crate) enum GenomeEditRequestLoadGenomeSteps<FIQ: FeagiIndexQuantization> {
    AddBrainRegion {
        parent_id: BrainRegionID,
        id: BrainRegionID,
        ancestry_id: BrainRegionAncestryID,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
    },
    AddCorticalArea {
        parent_id: BrainRegionID,
        faux_id: FauxCorticalIdentifier,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        spawner: CorticalTypedSpawningRequest<FIQ>,
    },
    //AddConnectivityRule(),
    //AddCorticalMapping(),
}

