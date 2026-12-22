//! Brain regions: hierarchical groupings of cortical areas (and child regions), with their
//! layout coordinates and IO designations. Converted from the old `region` endpoints.

use feagi_basis::feagi_basis_proc_common::define_request_message_category;
use std::collections::HashMap;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use super::cortical_area::ModulatorsWithoutDriver;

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
    /// Cortical area IDs acting as region inputs
    pub inputs: Vec<String>,
    /// Cortical area IDs acting as region outputs
    pub outputs: Vec<String>,
    /// Cortical area IDs explicitly designated as region inputs
    pub designated_inputs: Vec<String>,
    /// Cortical area IDs explicitly designated as region outputs
    pub designated_outputs: Vec<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "name")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "coordinates_2d")]
    pub coordinate_2d: Option<[i32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "coordinates_3d")]
    pub coordinate_3d: Option<[i32; 3]>,
    /// Every other key. The genome can't hold any of them, so they are refused
    #[serde(flatten)]
    pub others: HashMap<String, serde_json::Value>,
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
}

/// A property of regions of the old core that the genome can't hold
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, thiserror::Error)]
pub enum UnsupportedRegionField {
    #[error("designated_inputs")]
    DesignatedInputs,
    #[error("designated_outputs")]
    DesignatedOutputs,
    #[error("port_encoding")]
    PortEncoding,
    #[error("A field other than title, description, coordinate_2d and coordinate_3d")]
    Other,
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

    fn kind(&self) -> feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageErrorKind {
        use feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageErrorKind as Kind;
        match self {
            Self::NoRegionToDelete => Kind::NotFound,
            Self::AreaUsedByAgent => Kind::Conflict,
            Self::EngineDamaged => Kind::Internal,
            Self::ConnectomeEditFailed => Kind::Internal,
            _ => Kind::Invalid,
        }
    }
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

    fn kind(&self) -> feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageErrorKind {
        use feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageErrorKind as Kind;
        match self {
            Self::RegionNotFound => Kind::NotFound,
            _ => Kind::Invalid,
        }
    }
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
            description: "Get all brain regions with their member cortical areas and child regions",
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
            },
            error: ReadRegionFeagiRequestMessageError,
        },
    },
    create: {
        "Region": {
            path: "region",
            description: "Create a new brain region, and move cortical areas and regions into it",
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
                source_region_id: String, "ID of the region to clone (alias: region_id)",
                region_name: String, "Title for the clone (alias: title)",
            },
            response: {
                message: String,
                amalgamation_id: String, "ID of the queued amalgamation",
                circuit_size: [i32; 3], "Size of the cloned circuit",
            },
            error: {
                RegionNotFound: "No brain region has that ID",
                RootRegionNotCloneable: "The root region cannot be cloned",
                AmalgamationAlreadyPending: "An amalgamation is already pending; cancel it first",
            },
        },
    },
    edit: {
        "Region": {
            path: "region",
            description: "Change the title, the description or the position of a brain region",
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
                relocated: MembersRelocated, "message and region_ids",
            },
            error: EditRegionError,
        },
        "ChangeRegionParent": {
            path: "change_region_parent",
            description: "Change the parent of a brain region",
            alloc_only: true,
            response: {
                message: String,
            },
        },
        "ChangeCorticalAreaRegion": {
            path: "change_cortical_area_region",
            description: "Change the region association of a cortical area",
            alloc_only: true,
            response: {
                message: String,
            },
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
// create Region: the old code took any other key as a property of the region; they are ignored here. It also answered inputs and outputs.
// edit Region: the old code took any key; those the genome can't hold are refused here.
// RelocateMembers: the old code also answered notices and violations about inputs and outputs, which the genome doesn't have.
// PUT change_region_parent: unimplemented stub, payload unknown; response only had `message`.
// PUT change_cortical_area_region: unimplemented stub, payload unknown; response only had `message`.
