//! Puts who asks into the edit calls, for the record of changes. A value a client sent never counts

use feagi_genome::genome_worker::genome_server::requests::categories::burst_engine::BurstEngineRequests;
use feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::CorticalAreaRequests;
use feagi_genome::genome_worker::genome_server::requests::categories::prelude::CorticalMappingRequests;
use feagi_genome::genome_worker::genome_server::requests::categories::prelude::ModulatorRequests;
use feagi_genome::genome_worker::genome_server::requests::categories::prelude::MorphologyRequests;
use feagi_genome::genome_worker::genome_server::requests::categories::region::RegionRequests;
use feagi_genome::genome_worker::genome_server::requests::change_author::ChangeAuthorId;

pub(super) fn burst_engine(request: &mut BurstEngineRequests, author: Option<ChangeAuthorId>) {
    match request {
        BurstEngineRequests::CreateSimulationTimestep(m) => m.change_agent_id = author,
        BurstEngineRequests::EditConfig(m) => m.change_agent_id = author,
        _ => {}
    }
}

pub(super) fn cortical_area(request: &mut CorticalAreaRequests, author: Option<ChangeAuthorId>) {
    match request {
        CorticalAreaRequests::CreateCorticalArea(m) => m.change_agent_id = author,
        CorticalAreaRequests::CreateCustomCorticalArea(m) => m.change_agent_id = author,
        CorticalAreaRequests::CreateClone(m) => m.change_agent_id = author,
        CorticalAreaRequests::CreateMoveGroups(m) => m.change_agent_id = author,
        CorticalAreaRequests::DeleteCorticalArea(m) => m.change_agent_id = author,
        CorticalAreaRequests::DeleteMultiCorticalArea(m) => m.change_agent_id = author,
        CorticalAreaRequests::EditCorticalArea(m) => m.author.change_agent_id = author,
        CorticalAreaRequests::EditMultiCorticalArea(m) => m.author.change_agent_id = author,
        _ => {}
    }
}

pub(super) fn cortical_mapping(request: &mut CorticalMappingRequests, author: Option<ChangeAuthorId>) {
    match request {
        CorticalMappingRequests::EditMappingProperties(m) => m.change_agent_id = author,
        CorticalMappingRequests::DeleteMapping(m) => m.change_agent_id = author,
        _ => {}
    }
}

pub(super) fn morphology(request: &mut MorphologyRequests, author: Option<ChangeAuthorId>) {
    match request {
        MorphologyRequests::CreateMorphology(m) => m.change_agent_id = author,
        MorphologyRequests::EditMorphology(m) => m.change_agent_id = author,
        MorphologyRequests::EditRename(m) => m.change_agent_id = author,
        MorphologyRequests::DeleteMorphology(m) => m.change_agent_id = author,
        _ => {}
    }
}

pub(super) fn modulator(request: &mut ModulatorRequests, author: Option<ChangeAuthorId>) {
    match request {
        ModulatorRequests::EditModulatorRename(m) => m.change_agent_id = author,
        ModulatorRequests::DeleteModulator(m) => m.change_agent_id = author,
        ModulatorRequests::CreateModulator(m) => m.author.change_agent_id = author,
        ModulatorRequests::EditModulator(m) => m.author.change_agent_id = author,
        _ => {}
    }
}

pub(super) fn region(request: &mut RegionRequests, author: Option<ChangeAuthorId>) {
    match request {
        RegionRequests::CreateRegion(m) => m.author.change_agent_id = author,
        RegionRequests::EditRegion(m) => m.author.change_agent_id = author,
        RegionRequests::EditRelocateMembers(m) => m.author.change_agent_id = author,
        RegionRequests::EditChangeRegionParent(m) => m.author.change_agent_id = author,
        RegionRequests::EditChangeCorticalAreaRegion(m) => m.author.change_agent_id = author,
        RegionRequests::DeleteRegion(m) => m.author.change_agent_id = author,
        RegionRequests::DeleteRegionAndMembers(m) => m.author.change_agent_id = author,
        _ => {}
    }
}
