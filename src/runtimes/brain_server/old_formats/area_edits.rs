//! The two edit calls of cortical areas as the old interface took them: with other names for some settings, and with values sent back
//! as they were read. They are turned into the edit of the genome here: an old name becomes the new one, and a value that can't be set
//! is left out if the area has it already. The genome knows nothing of either

use core::fmt;
use std::collections::HashMap;

use crate::basis::feagi_basis_proc_common::define_request_message_category;
use crate::basis::feagi_message::request::feagi_request_message_category::FeagiCategoryRequester;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::{
    CorticalAreaChanges, CorticalAreaEdit, CorticalAreaEdited, CorticalAreaIdList, CorticalAreaIdOnly, CorticalAreaInfo,
    CorticalAreaRequestCategory, CreateCorticalAreaPropertiesFeagiRequestMessage, CreateMultiCorticalAreaPropertiesFeagiRequestMessage,
    EditCorticalAreaFeagiRequestMessage as GenomeAreaEdit, EditCorticalAreaFeagiRequestMessageError,
    EditMultiCorticalAreaFeagiRequestMessage as GenomeMultiAreaEdit, MultiCorticalAreaEdit, MultiCorticalAreaEdited, OwnCorticalAreaChanges,
    PerAreaEntry, KEYS_NOT_OF_MEMORY_AREAS, MEMORY_AREA_KEYS,
};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::MappingRule;
use crate::feagi_genome::genome_worker::genome_server::requests::unread::{Unread, UnknownKeys};
use serde::de::value::StringDeserializer;
use serde::de::{DeserializeSeed, Deserializer, MapAccess, Visitor};
use serde::{Deserialize, Serialize};

use super::area_words;
use super::old_leak::{asked_of_area, given, OldLeakBlock, RateLeakChange, OLD_LEAK};

/// The requester of the genome's cortical areas, which the edits are sent on with
pub type CorticalAreas = FeagiCategoryRequester<CorticalAreaRequestCategory, FeagiRequestResponseChannelsAllocBackend>;

/// The old names of settings, each with the name it has now
const OLD_NAMES: [(&str, &str); 31] = [
    ("name", "cortical_name"),
    ("coordinate_3d", "coordinates_3d"),
    ("coordinates", "coordinates_3d"),
    ("position", "coordinates_3d"),
    ("dimensions", "cortical_dimensions"),
    ("cortical_neuron_per_vox_count", "neurons_per_voxel"),
    ("per_voxel_neuron_cnt", "neurons_per_voxel"),
    ("neuron_density", "neurons_per_voxel"),
    ("coordinate_2d", "coordinates_2d"),
    ("firing_threshold", "neuron_fire_threshold"),
    ("firing_threshold_increment", "neuron_fire_threshold_increment"),
    ("firing_threshold_limit", "neuron_firing_threshold_limit"),
    ("refractory_period", "neuron_refractory_period"),
    ("refrac", "neuron_refractory_period"),
    ("leak_coefficient", "neuron_leak_coefficient"),
    ("leak", "neuron_leak_coefficient"),
    ("leak_variability", "neuron_leak_variability"),
    ("consecutive_fire_cnt_max", "neuron_consecutive_fire_count"),
    ("consecutive_fire_count", "neuron_consecutive_fire_count"),
    ("snooze_length", "neuron_snooze_period"),
    ("snooze_period", "neuron_snooze_period"),
    ("mp_charge_accumulation", "neuron_mp_charge_accumulation"),
    ("excitability", "neuron_excitability"),
    ("postsynaptic_current", "neuron_post_synaptic_potential"),
    ("postsynaptic_current_max", "neuron_post_synaptic_potential_max"),
    ("degeneration", "neuron_degeneracy_coefficient"),
    ("psp_uniform_distribution", "neuron_psp_uniform_distribution"),
    ("mp_driven_psp", "neuron_mp_driven_psp"),
    ("init_lifespan", "neuron_init_lifespan"),
    ("lifespan_growth_rate", "neuron_lifespan_growth_rate"),
    ("longterm_mem_threshold", "neuron_longterm_mem_threshold"),
];

define_request_message_category! {
    category_name: "OldAreaEdit",
    base_path: "v1/cortical_area",
    category_description: "Editing cortical areas as the old interface did",
    edit: {
        "CorticalArea": {
            path: "cortical_area",
            description: "Update properties of a cortical area",
            alloc_only: true,
            flatten: true,
            payload: {
                edit: OldAreaEdit, "`cortical_id`, and whichever properties to change",
            },
            response: {
                result: CorticalAreaEdited,
            },
            error: EditCorticalAreaFeagiRequestMessageError,
        },
        "MultiCorticalArea": {
            path: "multi/cortical_area",
            description: "Update several cortical areas at once",
            alloc_only: true,
            flatten: true,
            payload: {
                edit: OldMultiAreaEdit, "`cortical_id_list`, the changes to all of them, and under the ID of any of them the changes to only it",
            },
            response: {
                result: MultiCorticalAreaEdited,
            },
            error: EditCorticalAreaFeagiRequestMessageError,
        },
    },
}

//region The bodies

/// The body of an edit of one area, with old names already turned into the new ones
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SentAreaEdit {
    cortical_id: CorticalIdentifierBase64,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    rate_modulated_leak: Option<Option<RateLeakChange>>,
    #[serde(flatten)]
    changes: CorticalAreaChanges,
    /// Every key that is not a setting. Must be the last field, as it takes whatever keys are left
    #[serde(flatten)]
    others: HashMap<String, SentValue>,
}

/// As [`SentAreaEdit`], of several areas
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SentMultiAreaEdit {
    cortical_id_list: Vec<CorticalIdentifierBase64>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    rate_modulated_leak: Option<Option<RateLeakChange>>,
    #[serde(flatten)]
    shared: CorticalAreaChanges,
    /// Every key that is not a setting, among them the IDs of the areas with changes of their own. Must be the last field
    #[serde(flatten)]
    others: HashMap<String, SentValue>,
}

/// The changes to only one area of a [`SentMultiAreaEdit`]
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SentOwnChanges {
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    rate_modulated_leak: Option<Option<RateLeakChange>>,
    #[serde(flatten)]
    changes: CorticalAreaChanges,
    #[serde(flatten)]
    others: HashMap<String, SentValue>,
}

/// The value of a key that is not a setting, in the forms in which reading an area gives one
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
#[allow(clippy::large_enum_variant)] // An edit holds few values
pub enum SentValue {
    Flag(bool),
    Number(f64),
    Text(String),
    Numbers(Vec<f64>),
    Coding(SentCodingOptions),
    Properties(SentProperties),
    /// The changes to one area, under its ID. Only in an edit of several
    Own(OldOwnChanges),
    /// Null, or anything no area holds
    Other(Unread),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentCodingOptions {
    signage_options: Vec<String>,
    behavior_options: Vec<String>,
    coding_type_options: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentProperties {
    cortical_mapping_dst: HashMap<CorticalIdentifierBase64, Vec<MappingRule>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    modulators: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rate_modulated_leak: Option<OldLeakBlock>,
}

/// A body as sent, read with every old name turned into the new one. A setting given under both is then there twice, and is refused
/// as such
#[derive(Clone, Debug, Serialize)]
#[serde(transparent)]
pub struct OldNamed<Sent>(Sent);

impl<'de, Sent: Deserialize<'de>> Deserialize<'de> for OldNamed<Sent> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Sent::deserialize(Renamed(deserializer)).map(Self)
    }
}

pub type OldAreaEdit = OldNamed<SentAreaEdit>;
pub type OldMultiAreaEdit = OldNamed<SentMultiAreaEdit>;
pub type OldOwnChanges = OldNamed<SentOwnChanges>;

/// Reads a map, giving each old name as the new one
struct Renamed<D>(D);

impl<'de, D: Deserializer<'de>> Deserializer<'de> for Renamed<D> {
    type Error = D::Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.0.deserialize_map(RenamedVisitor(visitor))
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option unit unit_struct newtype_struct seq
        tuple tuple_struct map struct enum identifier ignored_any
    }
}

struct RenamedVisitor<V>(V);

impl<'de, V: Visitor<'de>> Visitor<'de> for RenamedVisitor<V> {
    type Value = V::Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.expecting(formatter)
    }

    fn visit_map<Fields: MapAccess<'de>>(self, fields: Fields) -> Result<Self::Value, Fields::Error> {
        self.0.visit_map(RenamedFields(fields))
    }
}

struct RenamedFields<Fields>(Fields);

impl<'de, Fields: MapAccess<'de>> MapAccess<'de> for RenamedFields<Fields> {
    type Error = Fields::Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>, Self::Error> {
        let Some(key) = self.0.next_key::<String>()? else {
            return Ok(None);
        };
        let name = OLD_NAMES.iter().find(|(old, _)| *old == key).map(|(_, new)| new.to_string()).unwrap_or(key);
        seed.deserialize(StringDeserializer::new(name)).map(Some)
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, Self::Error> {
        self.0.next_value_seed(seed)
    }
}

//endregion

//region Leaving out what the area has

/// Runs `$op` on the field of the setting `$key` names, of those that only some kinds of area have and that reading an area gives.
/// The other such settings are never left out
macro_rules! for_setting {
    ($key:expr, $op:ident) => {
        match $key {
            "neuron_init_lifespan" => $op!(neuron_init_lifespan),
            "neuron_lifespan_growth_rate" => $op!(neuron_lifespan_growth_rate),
            "neuron_longterm_mem_threshold" => $op!(neuron_longterm_mem_threshold),
            "temporal_depth" => $op!(temporal_depth),
            "memory_neuron_cap" => $op!(memory_neuron_cap),
            "ltm_eviction" => $op!(ltm_eviction),
            "neuron_fire_threshold_increment" => $op!(neuron_fire_threshold_increment),
            "neuron_leak_coefficient" => $op!(neuron_leak_coefficient),
            "neuron_leak_variability" => $op!(neuron_leak_variability),
            "neuron_mp_charge_accumulation" => $op!(neuron_mp_charge_accumulation),
            "neuron_excitability" => $op!(neuron_excitability),
            "neuron_post_synaptic_potential_max" => $op!(neuron_post_synaptic_potential_max),
            "neuron_degeneracy_coefficient" => $op!(neuron_degeneracy_coefficient),
            _ => {}
        }
    };
}

/// The settings `for_setting` knows, as the area has them
fn held_settings(info: &CorticalAreaInfo) -> CorticalAreaChanges {
    let growth = info.neuron_lifespan_growth_rate;
    CorticalAreaChanges {
        neuron_init_lifespan: Some(info.neuron_init_lifespan),
        // A rate that is not a whole number is not what any change asks for
        neuron_lifespan_growth_rate: (f64::from(growth as u32) == growth).then_some(growth as u32),
        neuron_longterm_mem_threshold: Some(info.neuron_longterm_mem_threshold),
        temporal_depth: info.temporal_depth,
        memory_neuron_cap: info.memory_neuron_cap,
        ltm_eviction: info.ltm_eviction,
        neuron_fire_threshold_increment: Some(info.neuron_fire_threshold_increment),
        neuron_leak_coefficient: Some(info.neuron_leak_coefficient),
        neuron_leak_variability: Some(info.neuron_leak_variability),
        neuron_mp_charge_accumulation: Some(info.neuron_mp_charge_accumulation),
        neuron_excitability: Some(info.neuron_excitability),
        neuron_post_synaptic_potential_max: Some(info.neuron_post_synaptic_potential_max),
        neuron_degeneracy_coefficient: Some(info.neuron_degeneracy_coefficient),
        ..CorticalAreaChanges::default()
    }
}

/// The settings the kind of area doesn't have
fn not_of_this_kind(info: &CorticalAreaInfo) -> &'static [&'static str] {
    if info.cortical_type == "memory" {
        &KEYS_NOT_OF_MEMORY_AREAS
    } else {
        &MEMORY_AREA_KEYS
    }
}

/// Whether `changes` gives a setting that not every kind of area has
fn gives_setting_of_some_kinds(changes: &CorticalAreaChanges) -> bool {
    let mut given = false;
    for key in MEMORY_AREA_KEYS.iter().chain(&KEYS_NOT_OF_MEMORY_AREAS) {
        macro_rules! note {
            ($field:ident) => {
                given |= changes.$field.is_some()
            };
        }
        for_setting!(*key, note);
    }
    given
}

/// Leaves out the settings that the kind of area doesn't have and that ask for what the area holds
fn drop_held_settings(changes: &mut CorticalAreaChanges, info: &CorticalAreaInfo) {
    let held = held_settings(info);
    for key in not_of_this_kind(info) {
        macro_rules! drop_held {
            ($field:ident) => {
                if changes.$field.is_some() && changes.$field == held.$field {
                    changes.$field = None;
                }
            };
        }
        for_setting!(*key, drop_held);
    }
}

/// The value of a key that is not a setting, as reading the area gives it. None if it gives none
fn held_value(info: &CorticalAreaInfo, key: &str) -> Option<SentValue> {
    use SentValue::{Flag, Number, Numbers, Text};
    let text = |value: &Option<String>| value.clone().map(Text);
    match key {
        "cortical_id" => Some(Text(info.cortical_id.to_string())),
        "cortical_id_s" => Some(Text(info.cortical_id_s.clone())),
        "cortical_idx" => Some(Number(f64::from(info.cortical_idx))),
        "area_type" => Some(Text(info.area_type.clone())),
        "cortical_group" => Some(Text(info.cortical_group.clone())),
        "cortical_type" => Some(Text(info.cortical_type.clone())),
        "neuron_count" => Some(Number(info.neuron_count as f64)),
        "synapse_count" => Some(Number(info.synapse_count as f64)),
        "incoming_synapse_count" => Some(Number(info.incoming_synapse_count as f64)),
        "outgoing_synapse_count" => Some(Number(info.outgoing_synapse_count as f64)),
        "neuron_plasticity_constant" => Some(Number(info.neuron_plasticity_constant)),
        "neuron_burst_engine_active" => Some(Flag(info.neuron_burst_engine_active)),
        "mp_learning_enabled" => info.mp_learning_enabled.map(Flag),
        // There is only the one mode
        "mp_change_mode" => info.mp_change_mode.map(|_| Text("none".to_string())),
        "properties" => Some(SentValue::Properties(SentProperties {
            cortical_mapping_dst: info.properties.cortical_mapping_dst.clone(),
            modulators: info.properties.modulators.clone(),
            rate_modulated_leak: OldLeakBlock::of(info),
        })),
        "cortical_subtype" => text(&info.cortical_subtype),
        "encoding_type" => text(&info.encoding_type),
        "encoding_format" => text(&info.encoding_format),
        "unit_id" => info.unit_id.map(|unit| Number(f64::from(unit))),
        "subunit_id" => info.subunit_id.map(|subunit| Number(f64::from(subunit))),
        "coding_signage" => text(&info.coding_signage),
        "coding_behavior" => text(&info.coding_behavior),
        "coding_type" => text(&info.coding_type),
        "coding_options" => info.coding_options.as_ref().map(|options| {
            SentValue::Coding(SentCodingOptions {
                signage_options: options.signage_options.clone(),
                behavior_options: options.behavior_options.clone(),
                coding_type_options: options.coding_type_options.clone(),
            })
        }),
        "parent_region_id" => text(&info.parent_region_id),
        "visualization_voxel_granularity" => info.visualization_voxel_granularity.map(|size| Numbers(size.map(f64::from).to_vec())),
        _ => None,
    }
}

/// If the value sent is the value held. 1 is the same as 1.0, as the Brain Visualizer writes every number as a fraction
fn is_held(sent: &SentValue, held: &SentValue) -> bool {
    use SentValue::{Coding, Flag, Number, Numbers, Properties, Text};
    match (sent, held) {
        (Flag(sent), Flag(held)) => sent == held,
        (Number(sent), Number(held)) => sent == held,
        (Text(sent), Text(held)) => sent == held,
        (Numbers(sent), Numbers(held)) => sent == held,
        (Coding(sent), Coding(held)) => sent == held,
        (Properties(sent), Properties(held)) => sent == held,
        _ => false,
    }
}

/// Whether the key asks for nothing whatever the area holds
fn asks_nothing(key: &str, value: &SentValue) -> bool {
    // Which agent asks changes nothing: an area in use doesn't move, whoever asks
    key == "requester_agent_id" || matches!(value, SentValue::Other(Unread::Null))
}

/// The keys to send on, which the genome refuses by name
fn refused_keys<'a>(keys: impl Iterator<Item = (&'a String, &'a SentValue)>, areas: &[&CorticalAreaInfo]) -> UnknownKeys {
    let held_by_all = |key: &str, sent: &SentValue| !areas.is_empty() && areas.iter().all(|info| held_value(info, key).is_some_and(|held| is_held(sent, &held)));
    UnknownKeys(keys.filter(|(key, value)| !asks_nothing(key, value) && !held_by_all(key, value)).map(|(key, _)| (key.clone(), Unread::Given)).collect())
}

//endregion

//region Answering

/// Sends the edit of an old call on to the genome, and gives its answer
pub async fn answer(genome: &mut CorticalAreas, request: OldAreaEditRequests) -> OldAreaEditResponses {
    match request {
        OldAreaEditRequests::EditCorticalArea(message) => OldAreaEditResponses::EditCorticalArea(
            edit_area(genome, message.edit.0).await.map(|result| EditCorticalAreaFeagiRequestMessageResponse { result }),
        ),
        OldAreaEditRequests::EditMultiCorticalArea(message) => OldAreaEditResponses::EditMultiCorticalArea(
            edit_areas(genome, message.edit.0).await.map(|result| EditMultiCorticalAreaFeagiRequestMessageResponse { result }),
        ),
        OldAreaEditRequests::Nothing => OldAreaEditResponses::Nothing,
    }
}

async fn edit_area(genome: &mut CorticalAreas, sent: SentAreaEdit) -> Result<CorticalAreaEdited, EditCorticalAreaFeagiRequestMessageError> {
    let SentAreaEdit { cortical_id, rate_modulated_leak, changes, others } = sent;
    let (own, is_readable) = for_genome(genome, cortical_id, SentOwnChanges { rate_modulated_leak, changes, others }).await;
    if !is_readable && own.others.0.is_empty() {
        return Err(EditCorticalAreaFeagiRequestMessageError::InvalidInput);
    }
    let edit = CorticalAreaEdit { cortical_id, changes: own.changes, others: own.others };
    // The request only fails if the genome's worker is gone
    let response = genome.request(GenomeAreaEdit::new(edit)).await.map_err(|_| EditCorticalAreaFeagiRequestMessageError::ConnectomeEditFailed)?;
    response.map(|response| response.result)
}

/// The recorded edit of an area, to be repeated. The genome refuses an old leak that can't be read by its name
pub(super) async fn to_repeat(genome: &mut CorticalAreas, cortical_id: CorticalIdentifierBase64, sent: OldOwnChanges) -> OwnCorticalAreaChanges {
    let (mut own, is_readable) = for_genome(genome, cortical_id, sent.0).await;
    if !is_readable {
        own.others.0.insert(OLD_LEAK.to_string(), Unread::Given);
    }
    own
}

/// The changes to one area in the genome's words. False if the old leak can't be read
async fn for_genome(genome: &mut CorticalAreas, cortical_id: CorticalIdentifierBase64, sent: SentOwnChanges) -> (OwnCorticalAreaChanges, bool) {
    let SentOwnChanges { rate_modulated_leak, mut changes, others } = sent;
    // The area is only read if something may have to be left out. If it can't be read, the edit goes on as sent, and the genome says why
    let read = others.iter().any(|(key, value)| !asks_nothing(key, value)) || gives_setting_of_some_kinds(&changes) || matches!(rate_modulated_leak, Some(Some(_)));
    let mut info = if read {
        let message = CreateCorticalAreaPropertiesFeagiRequestMessage::new(CorticalAreaIdOnly { cortical_id });
        genome.request(message).await.ok().and_then(Result::ok).map(|response| response.info)
    } else {
        None
    };
    // Old programs send back what they read, in their words
    if let Some(info) = &mut info {
        area_words::of_area(info);
    }
    if let Some(info) = &info {
        drop_held_settings(&mut changes, info);
    }
    let mut others = refused_keys(others.iter(), info.as_ref().as_slice());
    let blocks: Vec<_> = rate_modulated_leak.iter().collect();
    let is_readable = take_old_leak(&blocks, info.as_ref(), None, &mut changes, &mut others);
    (OwnCorticalAreaChanges { changes, others }, is_readable)
}

async fn edit_areas(genome: &mut CorticalAreas, sent: SentMultiAreaEdit) -> Result<MultiCorticalAreaEdited, EditCorticalAreaFeagiRequestMessageError> {
    let SentMultiAreaEdit { cortical_id_list, rate_modulated_leak, mut shared, others } = sent;
    let (own_entries, shared_others): (Vec<_>, Vec<_>) =
        others.into_iter().partition(|(key, _)| cortical_id_list.iter().any(|id| id.as_str() == key.as_str()));
    let mut own: HashMap<String, Result<SentOwnChanges, Unread>> = own_entries
        .into_iter()
        .map(|(key, value)| match value {
            SentValue::Own(changes) => (key, Ok(changes.0)),
            SentValue::Other(unread) => (key, Err(unread)),
            _ => (key, Err(Unread::Given)),
        })
        .collect();

    let read = shared_others.iter().any(|(key, value)| !asks_nothing(key, value))
        || gives_setting_of_some_kinds(&shared)
        || matches!(rate_modulated_leak, Some(Some(_)))
        || own.values().flatten().any(|own| matches!(own.rate_modulated_leak, Some(Some(_))))
        || own.values().flatten().any(|own| own.others.iter().any(|(key, value)| !asks_nothing(key, value)) || gives_setting_of_some_kinds(&own.changes));
    let infos = if read {
        let message = CreateMultiCorticalAreaPropertiesFeagiRequestMessage::new(CorticalAreaIdList { cortical_id_list: cortical_id_list.clone() });
        genome.request(message).await.ok().and_then(Result::ok).map(|response| response.areas)
    } else {
        None
    };
    let mut infos = infos.unwrap_or_default();
    infos.values_mut().for_each(area_words::of_area);

    for (id, info) in &infos {
        if let Some(Ok(own)) = own.get_mut(id.as_str()) {
            drop_held_settings(&mut own.changes, info);
        }
    }
    leave_out_shared(&mut shared, &mut own, &cortical_id_list, &infos);
    // Each area gets what the shared block and then its own make of the leak it has
    if rate_modulated_leak.is_some() {
        for id in &cortical_id_list {
            own.entry(id.as_str().to_string()).or_insert_with(|| Ok(SentOwnChanges::default()));
        }
    }

    // A shared key is left out only if every listed area that exists holds it. The genome refuses the edit if one doesn't exist
    let listed: Vec<&CorticalAreaInfo> = cortical_id_list.iter().filter_map(|id| infos.get(id)).collect();
    let shared_refused = refused_keys(shared_others.iter().map(|(key, value)| (key, value)), &listed);
    let mut per_area_changes: HashMap<String, PerAreaEntry> =
        shared_refused.0.into_keys().map(|key| (key, PerAreaEntry::Other(Unread::Given))).collect();
    let mut has_invalid_leak = false;
    for (key, entry) in own {
        let entry = match entry {
            Ok(mut own) => {
                let info = infos.iter().find(|(id, _)| id.as_str() == key).map(|(_, info)| info);
                let mut others = refused_keys(own.others.iter(), info.as_slice());
                let blocks: Vec<_> = rate_modulated_leak.iter().chain(&own.rate_modulated_leak).collect();
                has_invalid_leak |= !take_old_leak(&blocks, info, Some(&shared), &mut own.changes, &mut others);
                PerAreaEntry::Own(OwnCorticalAreaChanges { changes: own.changes, others })
            }
            Err(unread) => PerAreaEntry::Other(unread),
        };
        per_area_changes.insert(key, entry);
    }
    // Another fault is what the genome names
    if has_invalid_leak && !per_area_changes.values().any(has_fault) && cortical_id_list.iter().all(|id| infos.contains_key(id)) {
        return Err(EditCorticalAreaFeagiRequestMessageError::InvalidInput);
    }

    let edit = MultiCorticalAreaEdit { cortical_id_list, shared_changes: shared, per_area_changes };
    let response = genome.request(GenomeMultiAreaEdit::new(edit)).await.map_err(|_| EditCorticalAreaFeagiRequestMessageError::ConnectomeEditFailed)?;
    response.map(|response| response.result)
}

/// Puts what the old blocks ask of an area into its changes, and what of them is to be refused into the other keys. An edit that gives
/// this leak under both names has the old one refused. False for a block that can't be read, whose name is not among the refused then
fn take_old_leak(
    blocks: &[&Option<RateLeakChange>],
    info: Option<&CorticalAreaInfo>,
    shared: Option<&CorticalAreaChanges>,
    changes: &mut CorticalAreaChanges,
    others: &mut UnknownKeys,
) -> bool {
    if !blocks.is_empty() && (changes.neuron_leak_homeostat.is_some() || shared.is_some_and(|shared| shared.neuron_leak_homeostat.is_some())) {
        others.0.insert(OLD_LEAK.to_string(), Unread::Given);
        return true;
    }
    let asked = asked_of_area(blocks, info);
    others.0.extend(asked.refused.into_iter().map(|name| (name, Unread::Given)));
    changes.neuron_leak_homeostat = changes.neuron_leak_homeostat.or(asked.change);
    !asked.is_invalid
}

/// Whether the genome is sure to refuse the entry
fn has_fault(entry: &PerAreaEntry) -> bool {
    match entry {
        PerAreaEntry::Own(own) => own.others.0.values().any(|value| *value == Unread::Given),
        PerAreaEntry::Other(value) => *value == Unread::Given,
    }
}

/// A shared setting that some of the areas don't have, and all of those hold already, is taken out of the shared changes and given to
/// the others as their own, unless they give it themselves
fn leave_out_shared(
    shared: &mut CorticalAreaChanges,
    own: &mut HashMap<String, Result<SentOwnChanges, Unread>>,
    cortical_id_list: &[CorticalIdentifierBase64],
    infos: &HashMap<CorticalIdentifierBase64, CorticalAreaInfo>,
) {
    for key in MEMORY_AREA_KEYS.iter().chain(&KEYS_NOT_OF_MEMORY_AREAS) {
        macro_rules! leave_out {
            ($field:ident) => {
                if shared.$field.is_some() {
                    let without: Vec<&CorticalAreaInfo> =
                        cortical_id_list.iter().filter_map(|id| infos.get(id)).filter(|info| not_of_this_kind(info).contains(key)).collect();
                    if !without.is_empty() && without.iter().all(|info| held_settings(info).$field == shared.$field) {
                        let value = shared.$field.take();
                        for id in cortical_id_list {
                            if infos.get(id).is_some_and(|info| !not_of_this_kind(info).contains(key)) {
                                let entry = own
                                    .entry(id.as_str().to_string())
                                    .or_insert_with(|| Ok(SentOwnChanges::default()));
                                if let Ok(own) = entry {
                                    own.changes.$field = own.changes.$field.or(value);
                                }
                            }
                        }
                    }
                }
            };
        }
        for_setting!(*key, leave_out);
    }
}

//endregion
