//! Brain regions: hierarchical groupings of cortical areas (and child regions), with their
//! layout coordinates and IO designations. Converted from the old `region` endpoints.

use crate::basis::error_words::ErrorWords;
use feagi_basis::feagi_basis_proc_common::define_request_message_category;
use std::collections::{BTreeMap, HashMap};
use crate::basis::brain_region_ports::PortKind;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use feagi_io_units::{Frames, Placement};
use super::cortical_area::ModulatorsWithoutDriver;
use crate::genome_worker::genome_server::requests::unread::{Unread, UnknownKeys};

/// Summary of one brain region and its members, as listed by `RegionsMembers`
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct RegionMembersEntry {
    /// Display name of the region
    pub title: String,
    /// Region description (currently always empty)
    pub description: String,
    /// ID of the parent region, None for the root region
    pub parent_region_id: Option<String>,
    /// 2D layout coordinate
    pub coordinate_2d: [i32; 2],
    /// 3D layout coordinate
    pub coordinate_3d: [i32; 3],
    /// IDs of member cortical areas
    pub areas: Vec<CorticalIdentifierBase64>,
    /// IDs of child regions
    pub regions: Vec<String>,
    /// Member areas that a connection from another region reaches, worked out from the connections
    pub inputs: Vec<String>,
    /// Member areas that connect to an area of another region, worked out from the connections
    pub outputs: Vec<String>,
    /// Input ports: areas marked as inputs of the region, its own or exported by a direct child, in the order they were declared
    pub designated_inputs: Vec<String>,
    /// Output ports, as `designated_inputs`
    pub designated_outputs: Vec<String>,
    /// What each port carries, by area ID. That of an exported port is read from the child region that owns it
    pub port_encoding: BTreeMap<String, PortEncodingEntry>,
    /// Always false: the core has no classifiers yet
    pub classifier_circuit: bool,
}

/// What a port carries. A field that is null is not known
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PortEncodingEntry {
    pub kind: Option<PortKind>,
    pub signed: Option<bool>,
    pub frame: Option<Frames>,
    pub positioning: Option<Placement>,
    pub source: PortEncodingSource,
}

/// `wiring`: worked out from the sensor and motor areas wired to the port. `author`: stated by a person
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PortEncodingSource {
    Wiring,
    Author,
}

/// One value of a request about ports, kept as it came if it is of the wrong type, so that the refusal can name it
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum PortWord {
    Text(String),
    Flag(bool),
    Whole(i64),
    /// A whole number above what `Whole` holds
    Large(u64),
    Decimal(f64),
    Other(Unread),
}

/// A list of port areas, as base64 cortical area IDs
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum PortAreaList {
    Areas(Vec<PortWord>),
    Other(Unread),
}

/// The signal type a request states for one port. What is left out or null is not known
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct PortEntryBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<PortWord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed: Option<PortWord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<PortWord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub positioning: Option<PortWord>,
    /// Only an entry of a new region can have it
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub source: Option<PortWord>,
    #[serde(flatten)]
    pub others: UnknownKeys,
}

/// An entry, or anything else: null takes a stated signal type back
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum PortChangeBody {
    Entry(PortEntryBody),
    Other(Unread),
}

/// The `port_encoding` of a request: what changes, by area ID. Ports that are not named keep their entry
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum PortEncodingBody {
    Changes(BTreeMap<String, PortChangeBody>),
    Other(Unread),
}

/// Reads a field that was given, also as null, which is then refused and not taken as left out
fn given<'de, D: serde::Deserializer<'de>, T: serde::Deserialize<'de>>(deserializer: D) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

/// Where a region or a cortical area goes, used by `RelocateMembers`. What isn't given stays as it is
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct RegionRelocation {
    /// New 2D layout coordinate
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "coordinates_2d")]
    pub coordinate_2d: Option<[i32; 2]>,
    /// New 3D layout coordinate
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "coordinates_3d")]
    pub coordinate_3d: Option<[i32; 3]>,
    /// ID of the region it goes into
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_region_id: Option<String>,
}

/// What goes where, by the ID of the region or the base64 ID of the cortical area. Programs send it both ways
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum RegionRelocations {
    Named(RegionRelocationsNamed),
    Bare(HashMap<String, RegionRelocation>),
}

impl RegionRelocations {
    pub fn by_id(&self) -> &HashMap<String, RegionRelocation> {
        match self {
            Self::Named(RegionRelocationsNamed { regions }) => regions,
            Self::Bare(regions) => regions,
        }
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegionRelocationsNamed {
    pub regions: HashMap<String, RegionRelocation>,
}

/// A brain region to make
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct NewRegion {
    #[serde(alias = "name")]
    pub title: String,
    /// Made up if not given
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_id: Option<String>,
    /// The root region if not given
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_region_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_type: Option<RegionType>,
    #[serde(alias = "coordinates_2d")]
    pub coordinate_2d: [i32; 2],
    #[serde(alias = "coordinates_3d")]
    pub coordinate_3d: [i32; 3],
    /// Cortical areas to move into the region
    #[serde(default)]
    pub areas: Vec<CorticalIdentifierBase64>,
    /// Regions to move into the region
    #[serde(default)]
    pub regions: Vec<String>,
    /// Areas marked as input ports of the region. One that is no port of it once the members are in is dropped
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub designated_inputs: Option<PortAreaList>,
    /// Output ports, as `designated_inputs`
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub designated_outputs: Option<PortAreaList>,
    /// Signal types of member ports, by area ID. `source` may be left out; an entry of source wiring is worked out again
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub port_encoding: Option<PortEncodingBody>,
}

/// A brain region that was made
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct CreatedRegion {
    pub region_id: String,
    pub title: String,
    pub parent_region_id: String,
    pub coordinate_2d: [i32; 2],
    pub coordinate_3d: [i32; 3],
    pub areas: Vec<CorticalIdentifierBase64>,
    pub regions: Vec<String>,
    /// What moving the members did to ports, in plain words. Left out if nothing
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<String>,
    /// Members that a connection from another region reaches. Left out if none
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<String>,
    /// Members that connect to another region. Left out if none
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<String>,
}

/// The type of a brain region. There is only one, which programs send
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RegionType {
    #[serde(alias = "undefined")]
    Undefined,
}

/// Changes to a brain region. What isn't given stays as it is
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct RegionEdit {
    pub region_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "name", alias = "region_title")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "coordinates_2d")]
    pub coordinate_2d: Option<[i32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "coordinates_3d")]
    pub coordinate_3d: Option<[i32; 3]>,
    /// Accepted and ignored: there is only one type of region
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_type: Option<Unread>,
    /// Replaces the list of input ports
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub designated_inputs: Option<PortAreaList>,
    /// Replaces the list of output ports
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub designated_outputs: Option<PortAreaList>,
    /// Signal types to state, by area ID; null takes a stated one back. Only for member ports
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub port_encoding: Option<PortEncodingBody>,
    /// Every other key. The genome can't hold any of them, so they are refused
    #[serde(flatten)]
    pub others: UnknownKeys,
}

/// A brain region, as the body `{"region_id": ...}`
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct RegionIdOnly {
    #[serde(alias = "id")]
    pub region_id: String,
}

/// What changing or deleting a brain region answers
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct RegionChanged {
    pub message: String,
    pub region_id: String,
}

/// What deleting a brain region with its members answers
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct RegionAndMembersDeleted {
    pub message: String,
    pub region_id: String,
    /// The modulators that watched an area of the region. Left out if there are none
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modulators_without_driver: Option<ModulatorsWithoutDriver>,
}

/// What `RelocateMembers` answers
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct MembersRelocated {
    pub message: String,
    /// The IDs of what was moved, regions and cortical areas alike, separated by ", "
    pub region_ids: String,
    /// Ports that were dropped or marked, in plain words
    pub notices: Vec<String>,
    /// Connections that cross a region edge outside its ports. All were there before the move
    pub violations: Vec<BoardViolation>,
}

/// A connection that crosses the edge of a region without going through a port of it
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BoardViolation {
    pub source_area: String,
    pub destination_area: String,
    pub region_id: String,
    /// "output": the source is no output port of the region. "input": the destination is no input port of it
    pub side: String,
    pub message: String,
}

/// Which region goes into which, as the old interface read it: the first of the names of each that is given
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct RegionParentChange {
    #[serde(default)]
    pub region_id: Option<String>,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub parent_region_id: Option<String>,
    #[serde(default)]
    pub new_parent_region_id: Option<String>,
    #[serde(default)]
    pub new_parent_id: Option<String>,
}

/// Which cortical area goes into which region, as the old interface read it
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct AreaRegionChange {
    #[serde(default)]
    pub cortical_area_id: Option<String>,
    #[serde(default)]
    pub cortical_id: Option<String>,
    #[serde(default)]
    pub area_id: Option<String>,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub region_id: Option<String>,
    #[serde(default)]
    pub new_region_id: Option<String>,
    #[serde(default)]
    pub parent_region_id: Option<String>,
}

/// What moving one region or cortical area answers
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct MembershipChanged {
    pub message: String,
    pub notices: Vec<String>,
    pub violations: Vec<BoardViolation>,
}

/// A field a request has to have
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, thiserror::Error)]
pub enum RequiredRegionField {
    #[error("region_id")]
    RegionId,
    #[error("parent_region_id")]
    ParentRegionId,
    #[error("cortical_area_id")]
    CorticalAreaId,
}

/// A property of regions of the old core that the genome can't hold
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, thiserror::Error)]
pub enum UnsupportedRegionField {
    #[error("A field other than title, description, coordinate_2d, coordinate_3d, designated_inputs, designated_outputs, port_encoding and region_type")]
    Other,
}

/// Why a brain region was not cloned. Written by hand
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, thiserror::Error)]
pub enum CreateCloneFeagiRequestMessageError {
    #[error("This function is not implemented!")]
    NotImplemented,
    #[error("source_region_id required")]
    SourceRegionRequired,
    #[error("region_name required")]
    RegionNameRequired,
    #[error("No brain region has that ID")]
    RegionNotFound,
    #[error("Root region cannot be cloned. Only non-root regions are cloneable.")]
    RootRegionNotCloneable,
    #[error("Amalgamation already pending; cancel it first via /v1/genome/amalgamation_cancellation")]
    AmalgamationAlreadyPending,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for CreateCloneFeagiRequestMessageError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

/// Why a brain region could not be made, changed, moved or deleted. Written by hand, as all of these calls share it
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, thiserror::Error)]
pub enum EditRegionError {
    #[error("This function is not implemented!")]
    NotImplemented,
    #[error("The title is blank")]
    BlankTitle,
    #[error("The given region_id is not a valid region ID")]
    InvalidRegionId,
    #[error("There is a brain region with that region_id already")]
    RegionIdTaken,
    #[error("No brain region has that ID")]
    RegionNotFound,
    /// As `RegionNotFound`, of a call that deletes, which the old core answered otherwise
    #[error("No brain region has that ID")]
    NoRegionToDelete,
    #[error("No brain region has the ID given as parent_region_id")]
    ParentRegionNotFound,
    #[error("The root region can't be moved or deleted")]
    RootRegion,
    #[error("A cortical area does not exist")]
    CorticalAreaNotFound,
    #[error("No brain region or cortical area has one of the IDs")]
    MemberNotFound,
    #[error("Cortical area {0} can't be in the root region. Move it to another region first, or delete the region with its members")]
    AreaNotAllowedInRoot(CorticalIdentifierBase64),
    #[error("Cortical area {0} can only be in the root region")]
    AreaOnlyAllowedInRoot(CorticalIdentifierBase64),
    #[error("A region would be inside itself")]
    RegionInsideItself,
    /// The words of the board rule, which name the connections
    #[error("{0}")]
    BoardRule(ErrorWords),
    /// A value about ports that can't be read
    #[error("{0}")]
    InvalidPorts(ErrorWords),
    /// Ports or signal types the region can't have
    #[error("{0}")]
    PortRefused(ErrorWords),
    #[error("{0} required")]
    FieldRequired(RequiredRegionField),
    #[error("Request cannot be empty")]
    EmptyRequest,
    #[error("An entry has none of parent_region_id, coordinate_2d and coordinate_3d")]
    NothingToChange,
    #[error("The genome can't hold this yet: {0}")]
    FieldNotSupported(UnsupportedRegionField),
    #[error("An area of the region plays back a memory area outside of it")]
    TwinBelongsToMemory,
    #[error("Cortical area {area} was made by a modulator to start it, and {users} others outside of the region use that modulator")]
    ModulatorUsedOutside { area: CorticalIdentifierBase64, users: u32 },
    #[error("Something connected to the brain uses an area of the region")]
    AreaUsedByAgent,
    #[error("The connectome refuses to remove an area of the region")]
    EngineRefusedRemoval,
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    #[error("The connectome failed while it deleted the areas of the region")]
    ConnectomeEditFailed,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for EditRegionError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

/// Errors of reading one region. Written by hand, as generated errors have no kind of their own
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum ReadRegionFeagiRequestMessageError {
    #[error("No brain region has that ID")]
    RegionNotFound,
    #[error("This function is not implemented!")]
    NotImplemented,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for ReadRegionFeagiRequestMessageError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

define_request_message_category! {
    category_name: "Region",
    base_path: "v1/region",
    category_description: "Brain regions: hierarchical groupings of cortical areas and child regions",
    read: {
        "RegionsMembers": {
            path: "regions_members",
            path_item_descriptions: {
                regions: "Every brain region, keyed by region ID",
            },
            description: "Get all brain regions with their member cortical areas, child regions and ports",
            alloc_only: true,
            flatten: true,
            response: {
                regions: HashMap<String, RegionMembersEntry>,
            },
        },
        "Regions": {
            path: "regions",
            description: "Get the IDs of all brain regions",
            alloc_only: true,
            response: {
                region_ids: Vec<String>,
            },
        },
        "RegionTitles": {
            path: "region_titles",
            description: "Get a mapping of brain region IDs to titles",
            alloc_only: true,
            response: {
                titles: HashMap<String, String>, "Region ID to title",
            },
        },
        "Region": {
            path: "region/:region_id<String>",
            path_item_descriptions: {
                region_id: "ID of the brain region",
            },
            description: "Get detailed properties of a brain region",
            alloc_only: true,
            response: {
                title: String, "Display name",
                description: String,
                coordinate_2d: [i32; 2], "2D layout coordinate",
                coordinate_3d: [i32; 3], "3D layout coordinate",
                areas: Vec<String>, "IDs of member cortical areas",
                regions: Vec<String>, "IDs of child regions",
                parent_region_id: Option<String>, "ID of the parent region, None for the root region",
                port_encoding: BTreeMap<String, PortEncodingEntry>, "What each port carries, by area ID: kind, signed, frame, positioning, and source (wiring or author)",
            },
            error: ReadRegionFeagiRequestMessageError,
        },
    },
    create: {
        "Region": {
            path: "region",
            description: "Create a new brain region, move cortical areas and regions into it, and mark its ports",
            alloc_only: true,
            flatten: true,
            payload: {
                region: NewRegion, "The new region, each field at the top level",
            },
            response: {
                region: CreatedRegion, "The region as it is now, each field at the top level",
            },
            error: EditRegionError,
        },
        "Clone": {
            path: "clone",
            description: "Clone a non-root brain region; queues an amalgamation of the exported region",
            alloc_only: true,
            payload: {
                source_region_id: Option<String>, "ID of the region to clone",
                region_id: Option<String>, "Read if source_region_id is not given",
                region_name: Option<String>, "Title for the clone",
                title: Option<String>, "Read if region_name is not given",
            },
            response: {
                message: String,
                amalgamation_id: String, "ID of the queued amalgamation",
                circuit_size: [i32; 3], "Size of the cloned circuit",
            },
            error: CreateCloneFeagiRequestMessageError,
        },
    },
    edit: {
        "Region": {
            path: "region",
            description: "Change the title, the description, the position or the ports of a brain region. All or nothing",
            alloc_only: true,
            flatten: true,
            payload: {
                edit: RegionEdit, "region_id and the properties to change, each at the top level",
            },
            response: {
                edited: RegionChanged, "message and region_id",
            },
            error: EditRegionError,
        },
        "RelocateMembers": {
            path: "relocate_members",
            description: "Move brain regions and cortical areas to other regions, to other positions, or both",
            alloc_only: true,
            flatten: true,
            payload: {
                relocations: RegionRelocations, "Where each goes, by ID. At the top level, or in a field named regions",
            },
            response: {
                relocated: MembersRelocated, "message, region_ids, notices about ports and earlier violations",
            },
            error: EditRegionError,
        },
        "ChangeRegionParent": {
            path: "change_region_parent",
            description: "Move a brain region into another. Refused if connections would newly cross an edge outside its ports",
            alloc_only: true,
            flatten: true,
            payload: {
                change: RegionParentChange, "region_id (or id) and parent_region_id (or new_parent_region_id, new_parent_id)",
            },
            response: {
                moved: MembershipChanged, "message, notices about ports and earlier violations",
            },
            error: EditRegionError,
        },
        "ChangeCorticalAreaRegion": {
            path: "change_cortical_area_region",
            description: "Move a cortical area into another brain region. Refused if connections would newly cross an edge outside its ports",
            alloc_only: true,
            flatten: true,
            payload: {
                change: AreaRegionChange, "cortical_area_id (or cortical_id, area_id, id) and region_id (or new_region_id, parent_region_id)",
            },
            response: {
                moved: MembershipChanged, "message, notices about ports and earlier violations",
            },
            error: EditRegionError,
        },
    },
    delete: {
        "Region": {
            path: "region",
            description: "Delete a brain region. Its cortical areas and regions go to the region it is in",
            alloc_only: true,
            flatten: true,
            payload: {
                region: RegionIdOnly, "ID of the region to delete, as region_id or id",
            },
            response: {
                deleted: RegionChanged, "message and region_id",
            },
            error: EditRegionError,
        },
        "RegionAndMembers": {
            path: "region_and_members",
            description: "Delete a brain region with all cortical areas and regions in it",
            alloc_only: true,
            flatten: true,
            payload: {
                region: RegionIdOnly, "ID of the region to delete, as region_id or id",
            },
            response: {
                deleted: RegionAndMembersDeleted, "message and region_id, and modulators_without_driver if there are any",
            },
            error: EditRegionError,
        },
    },
}

// NOTES:
// RegionsMembers: old response was a bare map of region ID -> object; wrapped in `regions`.
// Regions / RegionTitles: old responses were a bare array / bare map; wrapped in `region_ids` / `titles`.
// Coordinates typed as i32 arrays (guessed; old code passed raw JSON arrays through).
// create Region: the old code took any other key as a property of the region; they are ignored here, but for the ports.
// edit Region: the old code took any key; those the genome can't hold are refused here.
