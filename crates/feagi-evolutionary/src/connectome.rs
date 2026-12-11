// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

//! # FEAGI Connectome I/O
//!
//! File I/O and serialization for connectome snapshots.
//! Types are defined in `feagi-npu-neural::types::connectome`.
//!
//! This module provides:
//! - File I/O (`save_connectome`, `load_connectome`)
//! - Future: Network transport (ZMQ, WebSocket) for connectome transfer
//!
//! ## Usage
//! ```ignore
//! use feagi_services::connectome::{load_connectome, save_connectome};
//! use feagi_npu_neural::types::connectome::ConnectomeSnapshot;
//!
//! // Save connectome
//! let snapshot = ConnectomeSnapshot { /* ... */ };
//! save_connectome(&snapshot, "brain.connectome")?;
//!
//! // Load connectome
//! let snapshot = load_connectome("brain.connectome")?;
//! ```

use feagi_npu_neural::types::connectome::{ConnectomeSnapshot, SerializableChangeRecord};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use thiserror::Error;

use crate::brain_artifact::ArtifactVersionComponent;

/// Metadata tag holding associative class-channel weights outside schema v1 bincode.
const LTM_CLASS_CHANNEL_WEIGHTS_TAG: &str = "ltm_class_channel_weights_v1";

/// Metadata tag holding id-independent change records of change-encoded long-term memory
/// neurons outside schema v1 bincode.
const LTM_CHANGE_RECORDS_TAG: &str = "ltm_change_records_v1";

/// Metadata tag holding the ordered member lists of episode neurons outside schema v1 bincode.
const LTM_EPISODE_MEMBERS_TAG: &str = "ltm_episode_members_v1";

/// Metadata tag holding per-synapse modulation groups outside schema v1 bincode.
const SYNAPSE_MODULATION_GROUPS_TAG: &str = "synapse_modulation_groups_v1";

/// Metadata tag holding the non-zero per-neuron constant leaks outside schema v1 bincode.
const NEURON_CONSTANT_LEAKS_TAG: &str = "neuron_constant_leaks_v1";

/// Metadata tag holding the learning-freeze switches outside schema v1 bincode.
const LEARNING_FREEZE_TAG: &str = "learning_freeze_v1";

/// JSON record of the learning-freeze switches (base64 cortical IDs).
#[derive(Debug, Default, Serialize, Deserialize)]
struct LearningFreezeRecord {
    #[serde(default)]
    memory_areas: Vec<String>,
    #[serde(default)]
    mappings: Vec<(String, String)>,
}

#[derive(Debug, Serialize, Deserialize)]
struct ClassChannelWeightRecord {
    neuron_id: u32,
    weights: Vec<(u32, f32)>,
}

#[derive(Debug, Serialize, Deserialize)]
struct ChangeRecordEntry {
    neuron_id: u32,
    record: SerializableChangeRecord,
}

#[derive(Debug, Serialize, Deserialize)]
struct ModulationGroupRecord {
    index: u64,
    group: u16,
}

/// Sparse record of one neuron's non-zero constant leak.
#[derive(Debug, Serialize, Deserialize)]
struct ConstantLeakRecord {
    index: u64,
    leak: f32,
}

/// Connectome I/O errors
#[derive(Error, Debug)]
pub enum ConnectomeError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Serialization error: {0}")]
    Serialization(String),

    #[error("Deserialization error: {0}")]
    Deserialization(String),

    #[error("Version mismatch: file version {file_version}, expected {expected_version}")]
    VersionMismatch {
        file_version: u32,
        expected_version: u32,
    },

    #[error("Invalid magic number: expected FEAGI, got {0:?}")]
    InvalidMagic([u8; 5]),

    #[error("Checksum mismatch: file may be corrupted")]
    ChecksumMismatch,

    #[error("Compression error: {0}")]
    Compression(String),

    #[error("Brain artifact compatibility error: {0}")]
    BrainArtifact(String),

    /// The embedded genome names a feature (for example a modulator type) this build does not
    /// read. Distinct from a corrupt artifact: a newer build reads it, so upgrading the reader
    /// is the remedy.
    #[error("Brain artifact uses a feature this build does not read: {context}: {feature}")]
    UnknownFeature {
        /// Where in the genome it was found.
        context: String,
        /// The unknown feature.
        feature: feagi_structures::genomic::UnknownFeature,
    },

    /// The artifact was written by a newer build than this one. Distinct from a corrupt or
    /// invalid artifact: upgrading the reader is the remedy, not repairing the file.
    #[error(
        "Brain artifact {component} v{artifact_version} is newer than supported v{supported_version}"
    )]
    UnsupportedArtifactVersion {
        component: ArtifactVersionComponent,
        artifact_version: u32,
        supported_version: u32,
    },
}

pub type Result<T> = std::result::Result<T, ConnectomeError>;

/// Magic number for connectome files: "FEAGI"
const MAGIC: &[u8; 5] = b"FEAGI";

/// Current format version (increment when format changes)
/// Version 1: Original format without compression
/// Version 2: Added flags byte for compression support
/// Version 3: Added the artifact manifest to the envelope ahead of the body
///
/// Single source of truth for the container version, also used by brain artifact validation.
pub(crate) const CURRENT_CONTAINER_VERSION: u32 = 3;

/// Return the manifest JSON stored in a container-v3 envelope, or `None` for containers that
/// predate envelope manifests (v1, v2). Reads only the header; the body is never touched.
pub(crate) fn connectome_envelope_manifest(bytes: &[u8]) -> Result<Option<&str>> {
    let version = connectome_container_version(bytes)?;
    if version < 3 {
        return Ok(None);
    }
    // Header layout before the manifest: magic, version, flags (1), uncompressed size (8), length (4).
    let length_offset = MAGIC.len() + std::mem::size_of::<u32>() + 1 + std::mem::size_of::<u64>();
    let manifest_offset = length_offset + std::mem::size_of::<u32>();
    let truncated = || ConnectomeError::BrainArtifact("connectome header is truncated".to_string());
    let length_bytes: [u8; 4] = bytes
        .get(length_offset..manifest_offset)
        .ok_or_else(truncated)?
        .try_into()
        .map_err(|_| truncated())?;
    let manifest_len = u32::from_le_bytes(length_bytes) as usize;
    let manifest_end = manifest_offset
        .checked_add(manifest_len)
        .ok_or_else(truncated)?;
    let manifest_bytes = bytes
        .get(manifest_offset..manifest_end)
        .ok_or_else(truncated)?;
    std::str::from_utf8(manifest_bytes)
        .map(Some)
        .map_err(|error| {
            ConnectomeError::BrainArtifact(format!("artifact manifest is not UTF-8: {error}"))
        })
}

/// Return the binary container format version without deserializing its body.
pub fn connectome_container_version(bytes: &[u8]) -> Result<u32> {
    if bytes.len() < MAGIC.len() + std::mem::size_of::<u32>() {
        return Err(ConnectomeError::BrainArtifact(
            "connectome header is truncated".to_string(),
        ));
    }
    if &bytes[..MAGIC.len()] != MAGIC {
        let mut actual = [0u8; 5];
        actual.copy_from_slice(&bytes[..MAGIC.len()]);
        return Err(ConnectomeError::InvalidMagic(actual));
    }
    let mut version = [0u8; 4];
    version.copy_from_slice(&bytes[MAGIC.len()..MAGIC.len() + 4]);
    Ok(u32::from_le_bytes(version))
}

/// Save a connectome to a file with optional LZ4 compression
///
/// # Arguments
/// * `snapshot` - The connectome snapshot to save
/// * `path` - File path to write to
///
/// # Format
/// ```text
/// [Header]
/// - Magic: "FEAGI" (5 bytes)
/// - Version: u32 (4 bytes)
/// - Flags: u8 (1 byte) - bit 0: compressed
/// - Uncompressed Size: u64 (8 bytes, original size before compression)
/// - Checksum: u64 (8 bytes, CRC64 of data)
/// [Data]
/// - Bincode-serialized ConnectomeSnapshot (optionally LZ4 compressed)
/// ```
pub fn save_connectome<P: AsRef<Path>>(snapshot: &ConnectomeSnapshot, path: P) -> Result<()> {
    let mut file = File::create(path)?;
    write_connectome_to_writer(snapshot, &mut file)
}

/// Serialize a connectome into `.connectome` binary bytes.
pub fn save_connectome_to_bytes(snapshot: &ConnectomeSnapshot) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    write_connectome_to_writer(snapshot, &mut bytes)?;
    Ok(bytes)
}

fn write_connectome_to_writer<W: Write>(
    snapshot: &ConnectomeSnapshot,
    writer: &mut W,
) -> Result<()> {
    let mut export_snapshot = snapshot.clone();
    crate::brain_artifact::embed_manifest_for_current_export(&mut export_snapshot)?;
    persist_class_channel_weights_for_schema_v1(&mut export_snapshot)?;
    persist_change_records_for_schema_v1(&mut export_snapshot)?;
    persist_episode_members_for_schema_v1(&mut export_snapshot)?;
    persist_modulation_groups_for_schema_v1(&mut export_snapshot)?;
    persist_constant_leaks_for_schema_v1(&mut export_snapshot)?;
    persist_learning_freeze_for_schema_v1(&mut export_snapshot)?;
    let manifest = crate::brain_artifact::encoded_manifest(&export_snapshot)?;
    let manifest_bytes = manifest.as_bytes();
    let manifest_len = u32::try_from(manifest_bytes.len()).map_err(|_| {
        ConnectomeError::BrainArtifact("artifact manifest exceeds maximum length".to_string())
    })?;

    // Write header
    writer.write_all(MAGIC)?;
    writer.write_all(&CURRENT_CONTAINER_VERSION.to_le_bytes())?;

    // Serialize data
    let data = bincode::serialize(&export_snapshot)
        .map_err(|e| ConnectomeError::Serialization(e.to_string()))?;

    // Compress if feature enabled
    #[cfg(feature = "connectome-compression")]
    let (final_data, flags, uncompressed_size) = {
        let original_size = data.len();
        let compressed = lz4::block::compress(&data, None, false)
            .map_err(|e| ConnectomeError::Compression(e.to_string()))?;
        (compressed, 1u8, original_size as u64) // Flag bit 0 = compressed
    };

    #[cfg(not(feature = "connectome-compression"))]
    let (final_data, flags, uncompressed_size) = (data, 0u8, 0u64);

    // Write flags
    writer.write_all(&[flags])?;

    // Write uncompressed size (only meaningful if compressed)
    writer.write_all(&uncompressed_size.to_le_bytes())?;

    // Container v3 stores compatibility metadata before the opaque bincode body
    // so readers can select an immutable historical DTO before deserialization.
    writer.write_all(&manifest_len.to_le_bytes())?;
    writer.write_all(manifest_bytes)?;

    // Calculate checksum
    let checksum = calculate_checksum(&final_data);
    writer.write_all(&checksum.to_le_bytes())?;

    // Write data
    writer.write_all(&final_data)?;

    Ok(())
}

/// Load a connectome from a file with automatic LZ4 decompression
///
/// # Arguments
/// * `path` - File path to read from
///
/// # Returns
/// The deserialized connectome snapshot
pub fn load_connectome<P: AsRef<Path>>(path: P) -> Result<ConnectomeSnapshot> {
    let mut file = File::open(path)?;
    load_connectome_from_reader(&mut file)
}

/// Load a connectome from an in-memory `.connectome` file payload.
pub fn load_connectome_from_bytes(bytes: &[u8]) -> Result<ConnectomeSnapshot> {
    load_connectome_from_reader(&mut std::io::Cursor::new(bytes))
}

fn load_connectome_from_reader<R: Read>(reader: &mut R) -> Result<ConnectomeSnapshot> {
    // Read and verify magic number
    let mut magic = [0u8; 5];
    reader.read_exact(&mut magic)?;
    if &magic != MAGIC {
        return Err(ConnectomeError::InvalidMagic(magic));
    }

    // Read and verify version
    let mut version_bytes = [0u8; 4];
    reader.read_exact(&mut version_bytes)?;
    let version = u32::from_le_bytes(version_bytes);

    // Versions 1 and 2 are legacy containers. Version 3 adds a manifest
    // before the opaque serialized body.
    if version != 1 && version != 2 && version != 3 {
        return Err(ConnectomeError::VersionMismatch {
            file_version: version,
            expected_version: CURRENT_CONTAINER_VERSION,
        });
    }

    // Read flags (versions 2 and 3)
    let (is_compressed, uncompressed_size) = if version >= 2 {
        let mut flags = [0u8; 1];
        reader.read_exact(&mut flags)?;
        let compressed = (flags[0] & 1) != 0;

        // Read uncompressed size
        let mut size_bytes = [0u8; 8];
        reader.read_exact(&mut size_bytes)?;
        let size = u64::from_le_bytes(size_bytes);

        (compressed, size as usize)
    } else {
        (false, 0) // Version 1 files are never compressed
    };

    let envelope_manifest = if version == 3 {
        let mut manifest_len_bytes = [0u8; 4];
        reader.read_exact(&mut manifest_len_bytes)?;
        let manifest_len = u32::from_le_bytes(manifest_len_bytes) as usize;
        let mut manifest_bytes = vec![0u8; manifest_len];
        reader.read_exact(&mut manifest_bytes)?;
        Some(String::from_utf8(manifest_bytes).map_err(|error| {
            ConnectomeError::BrainArtifact(format!("artifact manifest is not UTF-8: {error}"))
        })?)
    } else {
        None
    };

    // Read checksum
    let mut checksum_bytes = [0u8; 8];
    reader.read_exact(&mut checksum_bytes)?;
    let expected_checksum = u64::from_le_bytes(checksum_bytes);

    // Read data
    let mut compressed_data = Vec::new();
    reader.read_to_end(&mut compressed_data)?;

    // Verify checksum
    let actual_checksum = calculate_checksum(&compressed_data);
    if actual_checksum != expected_checksum {
        return Err(ConnectomeError::ChecksumMismatch);
    }

    // Decompress if needed
    let data = if is_compressed {
        #[cfg(feature = "connectome-compression")]
        {
            lz4::block::decompress(&compressed_data, Some(uncompressed_size as i32))
                .map_err(|e| ConnectomeError::Compression(format!("Decompression failed: {}", e)))?
        }
        #[cfg(not(feature = "connectome-compression"))]
        {
            return Err(ConnectomeError::Compression(
                "File is compressed but compression feature is not enabled".to_string(),
            ));
        }
    } else {
        compressed_data
    };

    // Deserialize
    let mut snapshot = decode_snapshot_body(&data)?;
    restore_class_channel_weights_for_schema_v1(&mut snapshot)?;
    restore_change_records_for_schema_v1(&mut snapshot)?;
    restore_episode_members_for_schema_v1(&mut snapshot)?;
    restore_modulation_groups_for_schema_v1(&mut snapshot)?;
    restore_constant_leaks_for_schema_v1(&mut snapshot)?;
    restore_learning_freeze_for_schema_v1(&mut snapshot)?;

    if let Some(envelope_manifest) = envelope_manifest {
        let snapshot_manifest = crate::brain_artifact::encoded_manifest(&snapshot)?;
        if snapshot_manifest != envelope_manifest {
            return Err(ConnectomeError::BrainArtifact(
                "envelope manifest does not match serialized snapshot manifest".to_string(),
            ));
        }
    }

    Ok(snapshot)
}

/// Calculate a simple checksum (CRC64-like)
pub(crate) fn calculate_checksum(data: &[u8]) -> u64 {
    // Simple FNV-1a hash for now (can upgrade to proper CRC64 later)
    const FNV_OFFSET: u64 = 14695981039346656037;
    const FNV_PRIME: u64 = 1099511628211;

    let mut hash = FNV_OFFSET;
    for &byte in data {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

/// JSON record of one episode neuron's ordered member list.
#[derive(Debug, Serialize, Deserialize)]
struct EpisodeMembersRecord {
    neuron_id: u32,
    members: Vec<u32>,
}

/// Keep episode member lists out of the schema v1 neuron record (positional and immutable).
fn persist_episode_members_for_schema_v1(snapshot: &mut ConnectomeSnapshot) -> Result<()> {
    let records: Vec<EpisodeMembersRecord> = snapshot
        .long_term_memory_neurons
        .iter()
        .filter(|neuron| !neuron.episode_members.is_empty())
        .map(|neuron| EpisodeMembersRecord {
            neuron_id: neuron.neuron_id,
            members: neuron.episode_members.clone(),
        })
        .collect();
    if records.is_empty() {
        snapshot.metadata.tags.remove(LTM_EPISODE_MEMBERS_TAG);
        return Ok(());
    }
    let encoded = serde_json::to_string(&records).map_err(|error| {
        ConnectomeError::Serialization(format!(
            "failed to encode long-term memory episode member lists: {error}"
        ))
    })?;
    snapshot
        .metadata
        .tags
        .insert(LTM_EPISODE_MEMBERS_TAG.to_string(), encoded);
    Ok(())
}

fn restore_episode_members_for_schema_v1(snapshot: &mut ConnectomeSnapshot) -> Result<()> {
    let Some(encoded) = snapshot.metadata.tags.get(LTM_EPISODE_MEMBERS_TAG) else {
        return Ok(());
    };
    let records: Vec<EpisodeMembersRecord> = serde_json::from_str(encoded).map_err(|error| {
        ConnectomeError::BrainArtifact(format!(
            "long-term memory episode member lists tag is invalid: {error}"
        ))
    })?;
    let mut by_id: std::collections::HashMap<u32, Vec<u32>> = std::collections::HashMap::new();
    for record in records {
        if by_id.insert(record.neuron_id, record.members).is_some() {
            return Err(ConnectomeError::BrainArtifact(format!(
                "duplicate episode member list for long-term memory neuron {}",
                record.neuron_id
            )));
        }
    }
    for neuron in &mut snapshot.long_term_memory_neurons {
        if let Some(members) = by_id.remove(&neuron.neuron_id) {
            neuron.episode_members = members;
        }
    }
    if !by_id.is_empty() {
        let mut missing: Vec<u32> = by_id.into_keys().collect();
        missing.sort_unstable();
        return Err(ConnectomeError::BrainArtifact(format!(
            "episode member lists refer to unknown long-term memory neurons: {missing:?}"
        )));
    }
    Ok(())
}

/// Keep associative class-channel weights out of the schema v1 neuron record.
///
/// Published connectome readers still use that positional layout. An extra
/// field is read as the next neuron and fails with an invalid option tag.
fn persist_class_channel_weights_for_schema_v1(snapshot: &mut ConnectomeSnapshot) -> Result<()> {
    let mut seen_ids = HashSet::new();
    let mut records = Vec::new();
    for neuron in &snapshot.long_term_memory_neurons {
        if neuron.class_channel_weights.is_empty() {
            continue;
        }
        if !seen_ids.insert(neuron.neuron_id) {
            return Err(ConnectomeError::Serialization(format!(
                "duplicate long-term memory neuron id {} in class channel weights",
                neuron.neuron_id
            )));
        }
        records.push(ClassChannelWeightRecord {
            neuron_id: neuron.neuron_id,
            weights: neuron.class_channel_weights.clone(),
        });
    }
    if records.is_empty() {
        snapshot.metadata.tags.remove(LTM_CLASS_CHANNEL_WEIGHTS_TAG);
        return Ok(());
    }
    let encoded = serde_json::to_string(&records).map_err(|error| {
        ConnectomeError::Serialization(format!(
            "failed to encode long-term memory class channel weights: {error}"
        ))
    })?;
    snapshot
        .metadata
        .tags
        .insert(LTM_CLASS_CHANNEL_WEIGHTS_TAG.to_string(), encoded);
    Ok(())
}

fn restore_class_channel_weights_for_schema_v1(snapshot: &mut ConnectomeSnapshot) -> Result<()> {
    let Some(encoded) = snapshot.metadata.tags.get(LTM_CLASS_CHANNEL_WEIGHTS_TAG) else {
        return Ok(());
    };
    let records: Vec<ClassChannelWeightRecord> =
        serde_json::from_str(encoded).map_err(|error| {
            ConnectomeError::BrainArtifact(format!(
                "long-term memory class channel weights tag is invalid: {error}"
            ))
        })?;
    let mut by_id = std::collections::HashMap::new();
    for record in records {
        if record.weights.is_empty() {
            return Err(ConnectomeError::BrainArtifact(format!(
                "long-term memory neuron {} has an empty class channel weight record",
                record.neuron_id
            )));
        }
        if by_id.insert(record.neuron_id, record.weights).is_some() {
            return Err(ConnectomeError::BrainArtifact(format!(
                "duplicate class channel weight record for long-term memory neuron {}",
                record.neuron_id
            )));
        }
    }
    for neuron in &mut snapshot.long_term_memory_neurons {
        if let Some(weights) = by_id.remove(&neuron.neuron_id) {
            neuron.class_channel_weights = weights;
        }
    }
    if !by_id.is_empty() {
        let mut missing: Vec<u32> = by_id.into_keys().collect();
        missing.sort_unstable();
        return Err(ConnectomeError::BrainArtifact(format!(
            "class channel weights refer to unknown long-term memory neurons: {missing:?}"
        )));
    }
    Ok(())
}

/// Keep change records out of the positional schema v1 neuron record, like class-channel
/// weights. Records of neurons that are not long-term memory are not written.
fn persist_change_records_for_schema_v1(snapshot: &mut ConnectomeSnapshot) -> Result<()> {
    let records: Vec<ChangeRecordEntry> = snapshot
        .long_term_memory_neurons
        .iter()
        .filter(|neuron| neuron.is_longterm_memory)
        .filter_map(|neuron| {
            neuron
                .change_record
                .as_ref()
                .map(|record| ChangeRecordEntry {
                    neuron_id: neuron.neuron_id,
                    record: record.clone(),
                })
        })
        .collect();
    if records.is_empty() {
        snapshot.metadata.tags.remove(LTM_CHANGE_RECORDS_TAG);
        return Ok(());
    }
    let encoded = serde_json::to_string(&records).map_err(|error| {
        ConnectomeError::Serialization(format!(
            "failed to encode long-term memory change records: {error}"
        ))
    })?;
    snapshot
        .metadata
        .tags
        .insert(LTM_CHANGE_RECORDS_TAG.to_string(), encoded);
    Ok(())
}

fn restore_change_records_for_schema_v1(snapshot: &mut ConnectomeSnapshot) -> Result<()> {
    let Some(encoded) = snapshot.metadata.tags.get(LTM_CHANGE_RECORDS_TAG) else {
        return Ok(());
    };
    let records: Vec<ChangeRecordEntry> = serde_json::from_str(encoded).map_err(|error| {
        ConnectomeError::BrainArtifact(format!(
            "long-term memory change records tag is invalid: {error}"
        ))
    })?;
    let mut by_id = std::collections::HashMap::new();
    for entry in records {
        if by_id.insert(entry.neuron_id, entry.record).is_some() {
            return Err(ConnectomeError::BrainArtifact(format!(
                "duplicate change record for long-term memory neuron {}",
                entry.neuron_id
            )));
        }
    }
    for neuron in &mut snapshot.long_term_memory_neurons {
        if let Some(record) = by_id.remove(&neuron.neuron_id) {
            neuron.change_record = Some(record);
        }
    }
    if !by_id.is_empty() {
        let mut missing: Vec<u32> = by_id.into_keys().collect();
        missing.sort_unstable();
        return Err(ConnectomeError::BrainArtifact(format!(
            "change records refer to unknown long-term memory neurons: {missing:?}"
        )));
    }
    Ok(())
}

fn persist_modulation_groups_for_schema_v1(snapshot: &mut ConnectomeSnapshot) -> Result<()> {
    let records: Vec<ModulationGroupRecord> = snapshot
        .synapses
        .modulation_groups
        .iter()
        .enumerate()
        .filter(|(_, group)| **group != 0)
        .map(|(index, group)| ModulationGroupRecord {
            index: index as u64,
            group: *group,
        })
        .collect();
    if records.is_empty() {
        snapshot.metadata.tags.remove(SYNAPSE_MODULATION_GROUPS_TAG);
        return Ok(());
    }
    let encoded = serde_json::to_string(&records).map_err(|error| {
        ConnectomeError::Serialization(format!(
            "failed to encode synapse modulation groups: {error}"
        ))
    })?;
    snapshot
        .metadata
        .tags
        .insert(SYNAPSE_MODULATION_GROUPS_TAG.to_string(), encoded);
    Ok(())
}

fn restore_modulation_groups_for_schema_v1(snapshot: &mut ConnectomeSnapshot) -> Result<()> {
    let Some(encoded) = snapshot.metadata.tags.get(SYNAPSE_MODULATION_GROUPS_TAG) else {
        return Ok(());
    };
    let records: Vec<ModulationGroupRecord> = serde_json::from_str(encoded).map_err(|error| {
        ConnectomeError::BrainArtifact(format!("synapse modulation groups tag is invalid: {error}"))
    })?;
    let count = snapshot.synapses.count;
    let mut groups = vec![0u16; count];
    for record in records {
        if record.group == 0 {
            return Err(ConnectomeError::BrainArtifact(
                "synapse modulation group 0 is not stored".to_string(),
            ));
        }
        let index = usize::try_from(record.index).map_err(|_| {
            ConnectomeError::BrainArtifact(format!(
                "synapse modulation group index {} does not fit this platform",
                record.index
            ))
        })?;
        if index >= count {
            return Err(ConnectomeError::BrainArtifact(format!(
                "synapse modulation group index {index} is outside synapse count {count}"
            )));
        }
        if groups[index] != 0 {
            return Err(ConnectomeError::BrainArtifact(format!(
                "duplicate synapse modulation group at index {index}"
            )));
        }
        groups[index] = record.group;
    }
    snapshot.synapses.modulation_groups = groups;
    Ok(())
}

/// Decode the bincode body: schema v1 first, then the interim layout once.
///
/// A build that briefly wrote `constant_leaks` positionally at the end of the neuron array
/// produced bodies that schema v1 cannot read. They are accepted only when the interim layout
/// consumes every byte and the snapshot validates; otherwise the schema v1 error is returned.
fn decode_snapshot_body(data: &[u8]) -> Result<ConnectomeSnapshot> {
    match bincode::deserialize::<ConnectomeSnapshot>(data) {
        Ok(snapshot) => Ok(snapshot),
        Err(v1_error) => match decode_interim_snapshot_body(data) {
            Some(snapshot) => {
                tracing::info!(
                    "connectome body is not schema v1; decoded it with the interim layout \
                     (constant_leaks stored in the neuron array); the next save writes schema v1"
                );
                Ok(snapshot)
            }
            None => Err(ConnectomeError::Deserialization(v1_error.to_string())),
        },
    }
}

fn decode_interim_snapshot_body(data: &[u8]) -> Option<ConnectomeSnapshot> {
    let mut cursor = std::io::Cursor::new(data);
    let interim: InterimSnapshotBody = bincode::deserialize_from(&mut cursor).ok()?;
    if cursor.position() != data.len() as u64 {
        return None;
    }
    let snapshot = interim.into_snapshot();
    snapshot.validate().ok()?;
    Some(snapshot)
}

/// Neuron array of the interim layout: the schema v1 fields followed by `constant_leaks`.
/// Private and frozen; never used to write.
#[derive(Deserialize)]
struct InterimNeuronArray {
    count: usize,
    capacity: usize,
    membrane_potentials: Vec<f32>,
    thresholds: Vec<f32>,
    leak_coefficients: Vec<f32>,
    resting_potentials: Vec<f32>,
    neuron_types: Vec<i32>,
    refractory_periods: Vec<u16>,
    refractory_countdowns: Vec<u16>,
    excitabilities: Vec<f32>,
    cortical_areas: Vec<u32>,
    coordinates: Vec<u32>,
    valid_mask: Vec<bool>,
    threshold_limits: Vec<f32>,
    consecutive_fire_counts: Vec<u16>,
    consecutive_fire_limits: Vec<u16>,
    snooze_periods: Vec<u16>,
    mp_charge_accumulation: Vec<bool>,
    constant_leaks: Vec<f32>,
}

/// Snapshot body of the interim layout (schema v1 with the interim neuron array).
#[derive(Deserialize)]
struct InterimSnapshotBody {
    version: u32,
    neurons: InterimNeuronArray,
    synapses: feagi_npu_neural::types::connectome::SerializableSynapseArray,
    cortical_area_names: ahash::AHashMap<u32, String>,
    burst_count: u64,
    power_amount: f32,
    fire_ledger_window: usize,
    metadata: feagi_npu_neural::types::connectome::ConnectomeMetadata,
    persist_mode: feagi_npu_neural::types::connectome::ConnectomePersistMode,
    genome_json: Option<String>,
    memory_area_ids: Vec<String>,
    plastic_mappings: Vec<(String, String)>,
    brain_region_ids: Vec<String>,
    long_term_memory_neurons:
        Vec<feagi_npu_neural::types::connectome::SerializableLongTermMemoryNeuron>,
    long_term_memory_replay_frames: Vec<(
        u32,
        Vec<feagi_npu_neural::types::connectome::SerializableMemoryReplayFrame>,
    )>,
    lite_synapses: Vec<feagi_npu_neural::types::connectome::SerializableSemanticSynapse>,
}

impl InterimSnapshotBody {
    fn into_snapshot(self) -> ConnectomeSnapshot {
        use feagi_npu_neural::types::connectome::SerializableNeuronArray;
        let n = self.neurons;
        ConnectomeSnapshot {
            version: self.version,
            neurons: SerializableNeuronArray {
                count: n.count,
                capacity: n.capacity,
                membrane_potentials: n.membrane_potentials,
                thresholds: n.thresholds,
                leak_coefficients: n.leak_coefficients,
                resting_potentials: n.resting_potentials,
                neuron_types: n.neuron_types,
                refractory_periods: n.refractory_periods,
                refractory_countdowns: n.refractory_countdowns,
                excitabilities: n.excitabilities,
                cortical_areas: n.cortical_areas,
                coordinates: n.coordinates,
                valid_mask: n.valid_mask,
                threshold_limits: n.threshold_limits,
                consecutive_fire_counts: n.consecutive_fire_counts,
                consecutive_fire_limits: n.consecutive_fire_limits,
                snooze_periods: n.snooze_periods,
                mp_charge_accumulation: n.mp_charge_accumulation,
                constant_leaks: n.constant_leaks,
            },
            synapses: self.synapses,
            cortical_area_names: self.cortical_area_names,
            burst_count: self.burst_count,
            power_amount: self.power_amount,
            fire_ledger_window: self.fire_ledger_window,
            metadata: self.metadata,
            persist_mode: self.persist_mode,
            genome_json: self.genome_json,
            memory_area_ids: self.memory_area_ids,
            plastic_mappings: self.plastic_mappings,
            brain_region_ids: self.brain_region_ids,
            long_term_memory_neurons: self.long_term_memory_neurons,
            long_term_memory_replay_frames: self.long_term_memory_replay_frames,
            lite_synapses: self.lite_synapses,
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
        }
    }
}

/// Keep the per-neuron constant leaks out of the positional schema v1 neuron record.
///
/// Only non-zero leaks are stored, as sparse `(index, leak)` records. The tag is omitted when
/// every leak is zero.
fn persist_constant_leaks_for_schema_v1(snapshot: &mut ConnectomeSnapshot) -> Result<()> {
    let mut records = Vec::new();
    for (index, leak) in snapshot.neurons.constant_leaks.iter().enumerate() {
        if *leak == 0.0 {
            continue;
        }
        if !leak.is_finite() {
            return Err(ConnectomeError::Serialization(format!(
                "constant leak of neuron {index} is not finite"
            )));
        }
        records.push(ConstantLeakRecord {
            index: index as u64,
            leak: *leak,
        });
    }
    if records.is_empty() {
        snapshot.metadata.tags.remove(NEURON_CONSTANT_LEAKS_TAG);
        return Ok(());
    }
    let encoded = serde_json::to_string(&records).map_err(|error| {
        ConnectomeError::Serialization(format!("failed to encode neuron constant leaks: {error}"))
    })?;
    snapshot
        .metadata
        .tags
        .insert(NEURON_CONSTANT_LEAKS_TAG.to_string(), encoded);
    Ok(())
}

fn restore_constant_leaks_for_schema_v1(snapshot: &mut ConnectomeSnapshot) -> Result<()> {
    let Some(encoded) = snapshot.metadata.tags.get(NEURON_CONSTANT_LEAKS_TAG) else {
        return Ok(());
    };
    let records: Vec<ConstantLeakRecord> = serde_json::from_str(encoded).map_err(|error| {
        ConnectomeError::BrainArtifact(format!("neuron constant leaks tag is invalid: {error}"))
    })?;
    let count = snapshot.neurons.count;
    let mut leaks = vec![0.0f32; count];
    let mut seen = HashSet::new();
    for record in records {
        let index = usize::try_from(record.index).map_err(|_| {
            ConnectomeError::BrainArtifact(format!(
                "neuron constant leak index {} does not fit this platform",
                record.index
            ))
        })?;
        if index >= count {
            return Err(ConnectomeError::BrainArtifact(format!(
                "neuron constant leak index {index} is outside neuron count {count}"
            )));
        }
        if !seen.insert(index) {
            return Err(ConnectomeError::BrainArtifact(format!(
                "duplicate neuron constant leak at index {index}"
            )));
        }
        if !record.leak.is_finite() {
            return Err(ConnectomeError::BrainArtifact(format!(
                "neuron constant leak at index {index} is not finite"
            )));
        }
        leaks[index] = record.leak;
    }
    snapshot.neurons.constant_leaks = leaks;
    Ok(())
}

/// Keep the learning-freeze switches out of the positional schema v1 body.
///
/// The snapshot fields are `serde(skip)`; appending them to the bincode body would make
/// every older file fail to decode with an unexpected end of file.
fn persist_learning_freeze_for_schema_v1(snapshot: &mut ConnectomeSnapshot) -> Result<()> {
    if snapshot.learning_frozen_memory_areas.is_empty()
        && snapshot.learning_frozen_mappings.is_empty()
    {
        snapshot.metadata.tags.remove(LEARNING_FREEZE_TAG);
        return Ok(());
    }
    let record = LearningFreezeRecord {
        memory_areas: snapshot.learning_frozen_memory_areas.clone(),
        mappings: snapshot.learning_frozen_mappings.clone(),
    };
    let encoded = serde_json::to_string(&record).map_err(|error| {
        ConnectomeError::Serialization(format!("failed to encode learning freeze state: {error}"))
    })?;
    snapshot
        .metadata
        .tags
        .insert(LEARNING_FREEZE_TAG.to_string(), encoded);
    Ok(())
}

fn restore_learning_freeze_for_schema_v1(snapshot: &mut ConnectomeSnapshot) -> Result<()> {
    let Some(encoded) = snapshot.metadata.tags.get(LEARNING_FREEZE_TAG) else {
        return Ok(());
    };
    let record: LearningFreezeRecord = serde_json::from_str(encoded).map_err(|error| {
        ConnectomeError::BrainArtifact(format!("learning freeze tag is invalid: {error}"))
    })?;
    snapshot.learning_frozen_memory_areas = record.memory_areas;
    snapshot.learning_frozen_mappings = record.mappings;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use feagi_npu_neural::types::connectome::{
        ConnectomeMetadata, SerializableLongTermMemoryNeuron, SerializableMemoryReplayFrame,
        SerializableNeuronArray, SerializableNeuronReference, SerializableSemanticSynapse,
        SerializableSynapseArray,
    };
    use serde::Serialize;
    use tempfile::NamedTempFile;

    #[test]
    fn pre_modulator_synapse_layout_deserializes() {
        #[derive(Serialize)]
        struct LegacySynapseArray {
            count: usize,
            capacity: usize,
            source_neurons: Vec<u32>,
            target_neurons: Vec<u32>,
            weights: Vec<f32>,
            postsynaptic_potentials: Vec<f32>,
            types: Vec<u8>,
            delay_bursts: Vec<u8>,
            valid_mask: Vec<bool>,
            source_index: ahash::AHashMap<u32, Vec<usize>>,
            edge_flags: Vec<u8>,
            eligibility_traces: Vec<f32>,
        }

        let legacy = LegacySynapseArray {
            count: 1,
            capacity: 1,
            source_neurons: vec![1],
            target_neurons: vec![2],
            weights: vec![0.5],
            postsynaptic_potentials: vec![1.0],
            types: vec![0],
            delay_bursts: vec![1],
            valid_mask: vec![true],
            source_index: ahash::AHashMap::new(),
            edge_flags: vec![0],
            eligibility_traces: vec![0.0],
        };
        let bytes = bincode::serialize(&legacy).unwrap();
        let loaded: SerializableSynapseArray = bincode::deserialize(&bytes).unwrap();
        assert_eq!(loaded.count, 1);
        assert!(loaded.modulation_groups.is_empty());
    }

    #[test]
    fn modulation_groups_roundtrip_outside_schema_v1_layout() {
        let mut snapshot = ConnectomeSnapshot {
            version: 1,
            neurons: SerializableNeuronArray::default(),
            synapses: SerializableSynapseArray {
                count: 2,
                ..SerializableSynapseArray::default()
            },
            cortical_area_names: ahash::AHashMap::new(),
            burst_count: 3,
            power_amount: 1.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata::default(),
            persist_mode: feagi_npu_neural::types::connectome::ConnectomePersistMode::Full,
            genome_json: None,
            memory_area_ids: Vec::new(),
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
            plastic_mappings: Vec::new(),
            brain_region_ids: Vec::new(),
            long_term_memory_neurons: Vec::new(),
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: Vec::new(),
        };
        snapshot.synapses.modulation_groups = vec![0, 4];
        let bytes = save_connectome_to_bytes(&snapshot).unwrap();
        let loaded = load_connectome_from_bytes(&bytes).unwrap();
        assert_eq!(loaded.synapses.modulation_groups, vec![0, 4]);
        assert!(loaded
            .metadata
            .tags
            .contains_key(SYNAPSE_MODULATION_GROUPS_TAG));
    }

    #[test]
    fn test_save_load_roundtrip() {
        // Create a minimal snapshot
        let snapshot = ConnectomeSnapshot {
            version: 1,
            neurons: SerializableNeuronArray::default(),
            synapses: SerializableSynapseArray::default(),
            cortical_area_names: ahash::AHashMap::new(),
            burst_count: 42,
            power_amount: 1.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata::default(),
            persist_mode: feagi_npu_neural::types::connectome::ConnectomePersistMode::Full,
            genome_json: None,
            memory_area_ids: Vec::new(),
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
            plastic_mappings: Vec::new(),
            brain_region_ids: Vec::new(),
            long_term_memory_neurons: Vec::new(),
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: Vec::new(),
        };

        // Save to temp file
        let temp_file = NamedTempFile::new().unwrap();
        save_connectome(&snapshot, temp_file.path()).unwrap();

        // Load back
        let loaded = load_connectome(temp_file.path()).unwrap();

        // Verify
        assert_eq!(loaded.version, snapshot.version);
        assert_eq!(loaded.burst_count, snapshot.burst_count);
        assert_eq!(loaded.power_amount, snapshot.power_amount);

        let bytes = std::fs::read(temp_file.path()).unwrap();
        let from_bytes = load_connectome_from_bytes(&bytes).unwrap();
        assert_eq!(from_bytes.burst_count, snapshot.burst_count);
        let serialized = save_connectome_to_bytes(&snapshot).unwrap();
        let from_serialized = load_connectome_from_bytes(&serialized).unwrap();
        assert_eq!(from_serialized.burst_count, snapshot.burst_count);
    }

    /// A learned fractional weight (R-STDP can leave 0.2115 under max_weight 30) must
    /// survive save and load bit-for-bit in both the lite semantic edges and the full
    /// synapse array. Weights are `f32` end to end; there is no quantization.
    #[test]
    fn fractional_synapse_weights_roundtrip_lite_and_full() {
        let weights = [0.2115f32, 30.0, 0.0];
        let reference = |z: u32| SerializableNeuronReference::Regular {
            cortical_id: "csrc0001".to_string(),
            x: 0,
            y: 0,
            z,
            neuron_index: 0,
        };
        let mut snapshot = ConnectomeSnapshot {
            version: 1,
            neurons: SerializableNeuronArray::default(),
            synapses: SerializableSynapseArray::default(),
            cortical_area_names: ahash::AHashMap::new(),
            burst_count: 0,
            power_amount: 1.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata::default(),
            persist_mode: feagi_npu_neural::types::connectome::ConnectomePersistMode::Full,
            genome_json: None,
            memory_area_ids: Vec::new(),
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
            plastic_mappings: Vec::new(),
            brain_region_ids: Vec::new(),
            long_term_memory_neurons: Vec::new(),
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: weights
                .iter()
                .enumerate()
                .map(|(i, &weight)| SerializableSemanticSynapse {
                    source: reference(i as u32),
                    target: reference(10 + i as u32),
                    weight,
                    postsynaptic_potential: 25.0,
                    synapse_type: 0,
                    delay_bursts: 1,
                    edge_flags: 0,
                    eligibility_trace: 0.0,
                })
                .collect(),
        };
        let mut synapses = SerializableSynapseArray::new(3);
        synapses.count = 3;
        synapses.weights = weights.to_vec();
        snapshot.synapses = synapses;

        let loaded =
            load_connectome_from_bytes(&save_connectome_to_bytes(&snapshot).unwrap()).unwrap();
        assert_eq!(&loaded.synapses.weights[..3], &weights);
        let lite: Vec<f32> = loaded.lite_synapses.iter().map(|s| s.weight).collect();
        assert_eq!(lite, weights.to_vec());
    }

    #[test]
    fn test_save_load_roundtrip_lite_with_memory_and_plasticity_payload() {
        let (current_genome, _) =
            crate::migrate_genome_json_to_current(crate::BAREBONES_GENOME_JSON).unwrap();
        let snapshot = ConnectomeSnapshot {
            version: 1,
            neurons: SerializableNeuronArray::default(),
            synapses: SerializableSynapseArray::default(),
            cortical_area_names: ahash::AHashMap::new(),
            burst_count: 0,
            power_amount: 1.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata {
                tags: ahash::AHashMap::from_iter([(
                    feagi_npu_neural::types::connectome::LITE_EDGE_ENCODING_TAG.to_string(),
                    feagi_npu_neural::types::connectome::LITE_EDGE_ENCODING_SEMANTIC_V1.to_string(),
                )]),
                ..ConnectomeMetadata::default()
            },
            persist_mode: feagi_npu_neural::types::connectome::ConnectomePersistMode::Lite,
            genome_json: Some(serde_json::to_string(&current_genome).unwrap()),
            memory_area_ids: vec!["mmem0001".to_string()],
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
            plastic_mappings: vec![("csrc0001".to_string(), "cdst0001".to_string())],
            brain_region_ids: vec!["region-1".to_string()],
            long_term_memory_neurons: vec![SerializableLongTermMemoryNeuron {
                neuron_id: 50_000_000,
                cortical_area_idx: 13,
                cortical_id: Some("bXZpc3VhbO4=".to_string()),
                pattern_hash: Some(0xBEEF),
                is_longterm_memory: true,
                is_active: true,
                lifespan_current: 100,
                lifespan_initial: 20,
                lifespan_growth_rate: 2.0,
                creation_burst: 1,
                last_activation_burst: 2,
                activation_count: 3,
                spatial_signature: None,
                class_channels: Vec::new(),
                class_channel_weights: Vec::new(),
                change_record: None,
                episode_members: Vec::new(),
            }],
            long_term_memory_replay_frames: vec![(
                50_000_000,
                vec![SerializableMemoryReplayFrame {
                    offset: 0,
                    upstream_area_idx: 7,
                    upstream_cortical_id: Some("csrc0001".to_string()),
                    coords: vec![(0, 0, 0)],
                    membrane_potentials: Some(vec![0.42]),
                }],
            )],
            lite_synapses: vec![
                SerializableSemanticSynapse {
                    source: SerializableNeuronReference::Regular {
                        cortical_id: "csrc0001".to_string(),
                        x: 0,
                        y: 0,
                        z: 0,
                        neuron_index: 0,
                    },
                    target: SerializableNeuronReference::Regular {
                        cortical_id: "cdst0001".to_string(),
                        x: 0,
                        y: 0,
                        z: 0,
                        neuron_index: 0,
                    },
                    weight: 0.95,
                    postsynaptic_potential: 1.1,
                    synapse_type: 0,
                    delay_bursts: 1,
                    edge_flags: 1,
                    eligibility_trace: 0.45,
                },
                SerializableSemanticSynapse {
                    source: SerializableNeuronReference::LongTermMemory {
                        snapshot_neuron_id: 50_000_000,
                        cortical_id: "mmem0001".to_string(),
                    },
                    target: SerializableNeuronReference::Regular {
                        cortical_id: "cdst0001".to_string(),
                        x: 0,
                        y: 0,
                        z: 0,
                        neuron_index: 0,
                    },
                    weight: 662.0,
                    postsynaptic_potential: 500.0,
                    synapse_type: 0,
                    delay_bursts: 1,
                    edge_flags: 0,
                    eligibility_trace: 0.0,
                },
            ],
        };

        let temp_file = NamedTempFile::new().unwrap();
        save_connectome(&snapshot, temp_file.path()).unwrap();
        let loaded = load_connectome(temp_file.path()).unwrap();
        assert!(loaded.is_lite_mode());
        assert_eq!(loaded.synapses.count, 0);
        assert_eq!(loaded.lite_synapses.len(), 2);
        assert_eq!(loaded.long_term_memory_neurons.len(), 1);
        assert_eq!(
            loaded.long_term_memory_neurons[0].cortical_id.as_deref(),
            Some("bXZpc3VhbO4=")
        );
        assert_eq!(loaded.long_term_memory_replay_frames.len(), 1);
    }

    #[test]
    fn test_invalid_magic() {
        let temp_file = NamedTempFile::new().unwrap();
        let mut file = File::create(temp_file.path()).unwrap();
        file.write_all(b"WRONG").unwrap();

        let result = load_connectome(temp_file.path());
        assert!(matches!(result, Err(ConnectomeError::InvalidMagic(_))));
    }

    #[test]
    fn test_checksum() {
        let data1 = b"hello world";
        let data2 = b"hello world";
        let data3 = b"hello worlD";

        assert_eq!(calculate_checksum(data1), calculate_checksum(data2));
        assert_ne!(calculate_checksum(data1), calculate_checksum(data3));
    }

    /// Published schema v1 readers do not know `class_channel_weights`.
    /// Neuron id 50_002_623 begins with byte 191, which those readers report
    /// as an invalid option tag when the field is inserted into the record.
    #[test]
    fn class_channel_weights_round_trip_outside_schema_v1_layout() {
        #[derive(Debug, serde::Deserialize)]
        #[allow(dead_code)]
        struct SchemaV1LongTermMemoryNeuron {
            neuron_id: u32,
            cortical_area_idx: u32,
            #[serde(default)]
            cortical_id: Option<String>,
            pattern_hash: Option<u64>,
            is_longterm_memory: bool,
            is_active: bool,
            lifespan_current: u32,
            lifespan_initial: u32,
            lifespan_growth_rate: f32,
            creation_burst: u64,
            last_activation_burst: u64,
            activation_count: u32,
            #[serde(default)]
            spatial_signature: Option<u64>,
            #[serde(default)]
            class_channels: Vec<u32>,
        }

        #[derive(Debug, serde::Deserialize)]
        #[allow(dead_code)]
        struct SchemaV1Snapshot {
            version: u32,
            neurons: SerializableNeuronArray,
            synapses: SerializableSynapseArray,
            cortical_area_names: ahash::AHashMap<u32, String>,
            burst_count: u64,
            power_amount: f32,
            fire_ledger_window: usize,
            metadata: ConnectomeMetadata,
            persist_mode: feagi_npu_neural::types::connectome::ConnectomePersistMode,
            genome_json: Option<String>,
            memory_area_ids: Vec<String>,
            plastic_mappings: Vec<(String, String)>,
            brain_region_ids: Vec<String>,
            long_term_memory_neurons: Vec<SchemaV1LongTermMemoryNeuron>,
            long_term_memory_replay_frames: Vec<(u32, Vec<SerializableMemoryReplayFrame>)>,
            lite_synapses: Vec<SerializableSemanticSynapse>,
        }

        let weights = vec![(4u32, 0.25f32), (9u32, 1.5f32)];
        let snapshot = ConnectomeSnapshot {
            version: 1,
            neurons: SerializableNeuronArray::default(),
            synapses: SerializableSynapseArray::default(),
            cortical_area_names: ahash::AHashMap::new(),
            burst_count: 7,
            power_amount: 1.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata::default(),
            persist_mode: feagi_npu_neural::types::connectome::ConnectomePersistMode::Full,
            genome_json: None,
            memory_area_ids: Vec::new(),
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
            plastic_mappings: Vec::new(),
            brain_region_ids: Vec::new(),
            long_term_memory_neurons: vec![
                SerializableLongTermMemoryNeuron {
                    neuron_id: 50_000_000,
                    cortical_area_idx: 1,
                    cortical_id: Some("bU1OSVNUXyA=".to_string()),
                    pattern_hash: None,
                    is_longterm_memory: true,
                    is_active: true,
                    lifespan_current: 10,
                    lifespan_initial: 10,
                    lifespan_growth_rate: 1.0,
                    creation_burst: 1,
                    last_activation_burst: 1,
                    activation_count: 1,
                    spatial_signature: None,
                    class_channels: Vec::new(),
                    class_channel_weights: Vec::new(),
                    change_record: None,
                    episode_members: Vec::new(),
                },
                SerializableLongTermMemoryNeuron {
                    neuron_id: 50_002_623,
                    cortical_area_idx: 2,
                    cortical_id: Some("bU1OSVNUXx8=".to_string()),
                    pattern_hash: Some(3),
                    is_longterm_memory: true,
                    is_active: true,
                    lifespan_current: 10,
                    lifespan_initial: 10,
                    lifespan_growth_rate: 1.0,
                    creation_burst: 1,
                    last_activation_burst: 2,
                    activation_count: 2,
                    spatial_signature: None,
                    class_channels: vec![4, 9],
                    class_channel_weights: weights.clone(),
                    change_record: None,
                    episode_members: Vec::new(),
                },
            ],
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: Vec::new(),
        };

        let bytes = save_connectome_to_bytes(&snapshot).unwrap();
        let loaded = load_connectome_from_bytes(&bytes).unwrap();
        assert!(loaded
            .metadata
            .tags
            .contains_key(LTM_CLASS_CHANNEL_WEIGHTS_TAG));
        assert_eq!(
            loaded.long_term_memory_neurons[0].class_channel_weights,
            Vec::new()
        );
        assert_eq!(
            loaded.long_term_memory_neurons[1].class_channel_weights,
            weights
        );
        assert_eq!(loaded.long_term_memory_neurons[1].neuron_id, 50_002_623);

        let mut export_snapshot = snapshot.clone();
        persist_class_channel_weights_for_schema_v1(&mut export_snapshot).unwrap();
        let body = bincode::serialize(&export_snapshot).unwrap();
        let legacy: SchemaV1Snapshot = bincode::deserialize(&body).unwrap();
        assert_eq!(legacy.long_term_memory_neurons.len(), 2);
        assert_eq!(legacy.long_term_memory_neurons[0].neuron_id, 50_000_000);
        assert_eq!(legacy.long_term_memory_neurons[1].neuron_id, 50_002_623);
        assert_eq!(
            legacy.long_term_memory_neurons[1].class_channels,
            vec![4, 9]
        );
        assert!(legacy
            .metadata
            .tags
            .contains_key(LTM_CLASS_CHANNEL_WEIGHTS_TAG));
    }

    #[derive(Serialize)]
    struct SchemaV1SnapshotBody {
        version: u32,
        neurons: SerializableNeuronArray,
        synapses: SerializableSynapseArray,
        cortical_area_names: ahash::AHashMap<u32, String>,
        burst_count: u64,
        power_amount: f32,
        fire_ledger_window: usize,
        metadata: ConnectomeMetadata,
        persist_mode: feagi_npu_neural::types::connectome::ConnectomePersistMode,
        genome_json: Option<String>,
        memory_area_ids: Vec<String>,
        plastic_mappings: Vec<(String, String)>,
        brain_region_ids: Vec<String>,
        long_term_memory_neurons: Vec<SerializableLongTermMemoryNeuron>,
        long_term_memory_replay_frames: Vec<(u32, Vec<SerializableMemoryReplayFrame>)>,
        lite_synapses: Vec<SerializableSemanticSynapse>,
    }

    /// Episode member lists ride in a metadata tag, outside the positional schema v1 record.
    #[test]
    fn episode_member_lists_round_trip_outside_schema_v1_layout() {
        let mut snapshot =
            neutral_snapshot(feagi_npu_neural::types::connectome::ConnectomePersistMode::Full);
        let row = |neuron_id: u32, members: Vec<u32>| SerializableLongTermMemoryNeuron {
            neuron_id,
            cortical_area_idx: 1,
            cortical_id: None,
            pattern_hash: Some(u64::from(neuron_id)),
            is_longterm_memory: true,
            is_active: true,
            lifespan_current: 100,
            lifespan_initial: 10,
            lifespan_growth_rate: 1.0,
            creation_burst: 1,
            last_activation_burst: 2,
            activation_count: 2,
            spatial_signature: None,
            class_channels: Vec::new(),
            class_channel_weights: Vec::new(),
            change_record: None,
            episode_members: members,
        };
        snapshot.long_term_memory_neurons = vec![
            row(50_000_000, Vec::new()),
            row(50_000_001, Vec::new()),
            row(50_000_002, vec![50_000_001, 50_000_000, 50_000_001]),
        ];
        let bytes = save_connectome_to_bytes(&snapshot).unwrap();
        let loaded = load_connectome_from_bytes(&bytes).unwrap();
        assert!(loaded.metadata.tags.contains_key(LTM_EPISODE_MEMBERS_TAG));
        assert_eq!(
            loaded.long_term_memory_neurons[2].episode_members,
            vec![50_000_001, 50_000_000, 50_000_001],
            "the ordered list, repeats included"
        );
        assert!(loaded.long_term_memory_neurons[0]
            .episode_members
            .is_empty());
        // A brain with no episode neuron carries no tag.
        snapshot.long_term_memory_neurons[2].episode_members.clear();
        let bytes = save_connectome_to_bytes(&snapshot).unwrap();
        let loaded = load_connectome_from_bytes(&bytes).unwrap();
        assert!(!loaded.metadata.tags.contains_key(LTM_EPISODE_MEMBERS_TAG));
    }

    fn neutral_snapshot(
        mode: feagi_npu_neural::types::connectome::ConnectomePersistMode,
    ) -> ConnectomeSnapshot {
        ConnectomeSnapshot {
            version: feagi_npu_neural::types::connectome::CONNECTOME_SNAPSHOT_SCHEMA_VERSION,
            neurons: SerializableNeuronArray::default(),
            synapses: SerializableSynapseArray::default(),
            cortical_area_names: ahash::AHashMap::new(),
            burst_count: 3,
            power_amount: 1.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata::default(),
            persist_mode: mode,
            genome_json: Some(crate::BAREBONES_GENOME_JSON.to_string()),
            memory_area_ids: vec!["area_mem".to_string()],
            learning_frozen_memory_areas: vec!["area_mem".to_string()],
            learning_frozen_mappings: vec![("area_a".to_string(), "area_mem".to_string())],
            plastic_mappings: vec![("area_a".to_string(), "area_mem".to_string())],
            brain_region_ids: Vec::new(),
            long_term_memory_neurons: Vec::new(),
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: Vec::new(),
        }
    }

    /// A body written in the layout that predates the freeze fields decodes with empty lists.
    #[test]
    fn schema_v1_body_deserializes_with_empty_freeze_lists() {
        let snapshot =
            neutral_snapshot(feagi_npu_neural::types::connectome::ConnectomePersistMode::Full);
        let legacy = SchemaV1SnapshotBody {
            version: snapshot.version,
            neurons: snapshot.neurons.clone(),
            synapses: snapshot.synapses.clone(),
            cortical_area_names: snapshot.cortical_area_names.clone(),
            burst_count: snapshot.burst_count,
            power_amount: snapshot.power_amount,
            fire_ledger_window: snapshot.fire_ledger_window,
            metadata: snapshot.metadata.clone(),
            persist_mode: snapshot.persist_mode,
            genome_json: snapshot.genome_json.clone(),
            memory_area_ids: snapshot.memory_area_ids.clone(),
            plastic_mappings: snapshot.plastic_mappings.clone(),
            brain_region_ids: Vec::new(),
            long_term_memory_neurons: Vec::new(),
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: Vec::new(),
        };
        let body = bincode::serialize(&legacy).unwrap();
        let loaded: ConnectomeSnapshot = bincode::deserialize(&body).unwrap();
        assert!(loaded.learning_frozen_memory_areas.is_empty());
        assert!(loaded.learning_frozen_mappings.is_empty());
        assert_eq!(loaded.memory_area_ids, vec!["area_mem".to_string()]);
        // The current serialized body is byte-identical to the legacy layout.
        let mut current = snapshot.clone();
        current.learning_frozen_memory_areas.clear();
        current.learning_frozen_mappings.clear();
        assert!(bincode::serialize(&current).unwrap() == body);
        assert!(bincode::serialize(&snapshot).unwrap() == body);
    }

    fn change_encoded_neuron(
        neuron_id: u32,
        entries_per_area_step: usize,
    ) -> SerializableLongTermMemoryNeuron {
        use feagi_npu_neural::types::connectome::SerializableChangeRecord;
        let entries = |seed: u32| -> Vec<(u32, u32, u32, u32, i64)> {
            (0..entries_per_area_step as u32)
                .map(|i| (i * 3 + seed, i + 1, 0, i % 2, i64::from(i) - 4))
                .collect()
        };
        SerializableLongTermMemoryNeuron {
            neuron_id,
            cortical_area_idx: 2,
            cortical_id: Some("bU1OSVNUXx8=".to_string()),
            pattern_hash: Some(7),
            is_longterm_memory: true,
            is_active: true,
            lifespan_current: 10,
            lifespan_initial: 10,
            lifespan_growth_rate: 1.0,
            creation_burst: 1,
            last_activation_burst: 2,
            activation_count: 2,
            spatial_signature: None,
            class_channels: Vec::new(),
            class_channel_weights: Vec::new(),
            change_record: Some(SerializableChangeRecord {
                upstream_cortical_ids: vec!["area_a".to_string(), "area_b".to_string()],
                steps: vec![vec![entries(0), Vec::new()], vec![entries(1), entries(2)]],
            }),
            episode_members: Vec::new(),
        }
    }

    /// Change records travel in a metadata tag, never in the positional body, so the body
    /// stays byte-identical to the layout every older reader decodes.
    #[test]
    fn change_records_round_trip_full_and_lite_outside_the_body() {
        use feagi_npu_neural::types::connectome::ConnectomePersistMode;
        for mode in [ConnectomePersistMode::Full, ConnectomePersistMode::Lite] {
            let mut snapshot = neutral_snapshot(mode);
            let mut without_record = change_encoded_neuron(50_000_001, 2);
            without_record.change_record = None;
            snapshot.long_term_memory_neurons =
                vec![change_encoded_neuron(50_000_000, 2), without_record];

            let bytes = save_connectome_to_bytes(&snapshot).unwrap();
            let loaded = load_connectome_from_bytes(&bytes).unwrap();
            assert!(loaded.metadata.tags.contains_key(LTM_CHANGE_RECORDS_TAG));
            assert_eq!(
                loaded.long_term_memory_neurons[0].change_record,
                snapshot.long_term_memory_neurons[0].change_record
            );
            assert!(
                loaded.long_term_memory_neurons[1].change_record.is_none(),
                "a legacy row stays without a record"
            );

            let mut stripped = snapshot.clone();
            stripped
                .long_term_memory_neurons
                .iter_mut()
                .for_each(|n| n.change_record = None);
            assert!(
                bincode::serialize(&snapshot).unwrap() == bincode::serialize(&stripped).unwrap(),
                "records must not enter the positional body"
            );

            let reloaded = load_connectome_from_bytes(
                &save_connectome_to_bytes(&{
                    let mut cleared = loaded.clone();
                    cleared
                        .long_term_memory_neurons
                        .iter_mut()
                        .for_each(|n| n.change_record = None);
                    cleared
                })
                .unwrap(),
            )
            .unwrap();
            assert!(!reloaded.metadata.tags.contains_key(LTM_CHANGE_RECORDS_TAG));
        }
    }

    /// An artifact written before change records existed has no tag and still decodes.
    #[test]
    fn artifact_without_change_record_tag_still_decodes() {
        use feagi_npu_neural::types::connectome::ConnectomePersistMode;
        let mut snapshot = neutral_snapshot(ConnectomePersistMode::Lite);
        let mut legacy_row = change_encoded_neuron(50_000_000, 2);
        legacy_row.change_record = None;
        snapshot.long_term_memory_neurons = vec![legacy_row];
        let loaded =
            load_connectome_from_bytes(&save_connectome_to_bytes(&snapshot).unwrap()).unwrap();
        assert!(!loaded.metadata.tags.contains_key(LTM_CHANGE_RECORDS_TAG));
        assert_eq!(loaded.long_term_memory_neurons.len(), 1);
        assert!(loaded.long_term_memory_neurons[0].change_record.is_none());
        assert_eq!(loaded.long_term_memory_neurons[0].pattern_hash, Some(7));
    }

    #[test]
    fn learning_freeze_round_trips_full_and_lite_and_clears_tag_when_empty() {
        use feagi_npu_neural::types::connectome::ConnectomePersistMode;
        for mode in [ConnectomePersistMode::Full, ConnectomePersistMode::Lite] {
            let snapshot = neutral_snapshot(mode);
            let bytes = save_connectome_to_bytes(&snapshot).unwrap();
            let loaded = load_connectome_from_bytes(&bytes).unwrap();
            assert_eq!(loaded.persist_mode, mode);
            assert_eq!(
                loaded.learning_frozen_memory_areas,
                vec!["area_mem".to_string()]
            );
            assert_eq!(
                loaded.learning_frozen_mappings,
                vec![("area_a".to_string(), "area_mem".to_string())]
            );

            let mut unfrozen = loaded.clone();
            unfrozen.learning_frozen_memory_areas.clear();
            unfrozen.learning_frozen_mappings.clear();
            let reloaded =
                load_connectome_from_bytes(&save_connectome_to_bytes(&unfrozen).unwrap()).unwrap();
            assert!(reloaded.learning_frozen_memory_areas.is_empty());
            assert!(reloaded.learning_frozen_mappings.is_empty());
            assert!(!reloaded.metadata.tags.contains_key(LEARNING_FREEZE_TAG));
        }
    }
    // ---- Frozen schema v1 / interim layouts (test-local copies; never the live structs) ----

    #[derive(Serialize)]
    struct FrozenNeuronsV1 {
        count: usize,
        capacity: usize,
        membrane_potentials: Vec<f32>,
        thresholds: Vec<f32>,
        leak_coefficients: Vec<f32>,
        resting_potentials: Vec<f32>,
        neuron_types: Vec<i32>,
        refractory_periods: Vec<u16>,
        refractory_countdowns: Vec<u16>,
        excitabilities: Vec<f32>,
        cortical_areas: Vec<u32>,
        coordinates: Vec<u32>,
        valid_mask: Vec<bool>,
        threshold_limits: Vec<f32>,
        consecutive_fire_counts: Vec<u16>,
        consecutive_fire_limits: Vec<u16>,
        snooze_periods: Vec<u16>,
        mp_charge_accumulation: Vec<bool>,
    }

    /// The interim layout: the v1 neuron array with `constant_leaks` appended.
    #[derive(Serialize)]
    struct FrozenNeuronsInterim {
        base: FrozenNeuronsV1,
        constant_leaks: Vec<f32>,
    }

    #[derive(Serialize)]
    struct FrozenSynapsesV1 {
        count: usize,
        capacity: usize,
        source_neurons: Vec<u32>,
        target_neurons: Vec<u32>,
        weights: Vec<f32>,
        postsynaptic_potentials: Vec<f32>,
        types: Vec<u8>,
        delay_bursts: Vec<u8>,
        valid_mask: Vec<bool>,
        source_index: ahash::AHashMap<u32, Vec<usize>>,
        edge_flags: Vec<u8>,
        eligibility_traces: Vec<f32>,
    }

    #[derive(Serialize)]
    struct FrozenBody<N> {
        version: u32,
        neurons: N,
        synapses: FrozenSynapsesV1,
        cortical_area_names: ahash::AHashMap<u32, String>,
        burst_count: u64,
        power_amount: f32,
        fire_ledger_window: usize,
        metadata: ConnectomeMetadata,
        persist_mode: feagi_npu_neural::types::connectome::ConnectomePersistMode,
        genome_json: Option<String>,
        memory_area_ids: Vec<String>,
        plastic_mappings: Vec<(String, String)>,
        brain_region_ids: Vec<String>,
        long_term_memory_neurons: Vec<SerializableLongTermMemoryNeuron>,
        long_term_memory_replay_frames: Vec<(u32, Vec<SerializableMemoryReplayFrame>)>,
        lite_synapses: Vec<SerializableSemanticSynapse>,
    }

    fn frozen_neurons() -> FrozenNeuronsV1 {
        FrozenNeuronsV1 {
            count: 3,
            capacity: 4,
            membrane_potentials: vec![0.1, 0.2, 0.3],
            thresholds: vec![1.0; 3],
            leak_coefficients: vec![0.5; 3],
            resting_potentials: vec![0.0; 3],
            neuron_types: vec![0; 3],
            refractory_periods: vec![0; 3],
            refractory_countdowns: vec![0; 3],
            excitabilities: vec![1.0; 3],
            cortical_areas: vec![1, 1, 2],
            coordinates: vec![0, 0, 0, 1, 0, 0, 0, 1, 0],
            valid_mask: vec![true; 3],
            threshold_limits: vec![0.0; 3],
            consecutive_fire_counts: vec![0; 3],
            consecutive_fire_limits: vec![0; 3],
            snooze_periods: vec![0; 3],
            mp_charge_accumulation: vec![false; 3],
        }
    }

    fn frozen_body<N>(neurons: N) -> FrozenBody<N> {
        let mut source_index = ahash::AHashMap::new();
        source_index.insert(0u32, vec![0usize]);
        FrozenBody {
            version: 1,
            neurons,
            synapses: FrozenSynapsesV1 {
                count: 1,
                capacity: 2,
                source_neurons: vec![0],
                target_neurons: vec![1],
                weights: vec![0.5],
                postsynaptic_potentials: vec![0.0],
                types: vec![0],
                delay_bursts: vec![1],
                valid_mask: vec![true],
                source_index,
                edge_flags: vec![0],
                eligibility_traces: vec![0.0],
            },
            cortical_area_names: ahash::AHashMap::new(),
            burst_count: 7,
            power_amount: 1.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata::default(),
            persist_mode: feagi_npu_neural::types::connectome::ConnectomePersistMode::Full,
            genome_json: None,
            memory_area_ids: Vec::new(),
            plastic_mappings: Vec::new(),
            brain_region_ids: Vec::new(),
            long_term_memory_neurons: Vec::new(),
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: Vec::new(),
        }
    }

    /// Container v2 (no manifest, uncompressed) around a raw bincode body.
    fn container_v2(body: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.push(0);
        bytes.extend_from_slice(&0u64.to_le_bytes());
        bytes.extend_from_slice(&calculate_checksum(body).to_le_bytes());
        bytes.extend_from_slice(body);
        bytes
    }

    fn interim_body_bytes(leaks: Vec<f32>) -> Vec<u8> {
        bincode::serialize(&frozen_body(FrozenNeuronsInterim {
            base: frozen_neurons(),
            constant_leaks: leaks,
        }))
        .unwrap()
    }

    /// (a) Bytes of the frozen schema v1 layout decode with the live code.
    #[test]
    fn frozen_schema_v1_bytes_decode_with_live_code() {
        let body = bincode::serialize(&frozen_body(frozen_neurons())).unwrap();
        let loaded = load_connectome_from_bytes(&container_v2(&body)).unwrap();
        assert_eq!(loaded.neurons.count, 3);
        assert_eq!(loaded.neurons.cortical_areas, vec![1, 1, 2]);
        assert_eq!(loaded.synapses.count, 1);
        assert_eq!(loaded.burst_count, 7);
        assert!(loaded.neurons.constant_leaks.is_empty());
        assert!(loaded.validate().is_ok());
    }

    /// (b) Non-zero constant leaks survive through the metadata tag and the body stays v1.
    #[test]
    fn constant_leaks_round_trip_through_the_tag_and_keep_the_v1_body() {
        let mut snapshot =
            neutral_snapshot(feagi_npu_neural::types::connectome::ConnectomePersistMode::Full);
        snapshot.neurons.count = 3;
        snapshot.neurons.capacity = 3;
        snapshot.neurons.constant_leaks = vec![0.0, 1.25, 0.0];
        let bytes = save_connectome_to_bytes(&snapshot).unwrap();
        let loaded = load_connectome_from_bytes(&bytes).unwrap();
        assert_eq!(loaded.neurons.constant_leaks, vec![0.0, 1.25, 0.0]);
        assert!(loaded.metadata.tags.contains_key(NEURON_CONSTANT_LEAKS_TAG));
        // The serialized body is identical with or without the leaks (they are not in it).
        let mut without = snapshot.clone();
        without.neurons.constant_leaks.clear();
        assert!(
            bincode::serialize(&without.neurons).unwrap()
                == bincode::serialize(&snapshot.neurons).unwrap()
        );
    }

    /// (c) All-zero leaks write no tag.
    #[test]
    fn all_zero_constant_leaks_write_no_tag() {
        let mut snapshot =
            neutral_snapshot(feagi_npu_neural::types::connectome::ConnectomePersistMode::Full);
        snapshot.neurons.count = 3;
        snapshot.neurons.capacity = 3;
        snapshot.neurons.constant_leaks = vec![0.0; 3];
        let loaded =
            load_connectome_from_bytes(&save_connectome_to_bytes(&snapshot).unwrap()).unwrap();
        assert!(!loaded.metadata.tags.contains_key(NEURON_CONSTANT_LEAKS_TAG));
        assert!(loaded.neurons.constant_leaks.is_empty());
    }

    /// (d) A body in the interim layout decodes; the next save is v1 plus the tag.
    #[test]
    fn interim_layout_bytes_decode_and_resave_as_v1_plus_tag() {
        let body = interim_body_bytes(vec![0.0, 2.5, 0.75]);
        let loaded = load_connectome_from_bytes(&container_v2(&body)).unwrap();
        assert_eq!(loaded.neurons.constant_leaks, vec![0.0, 2.5, 0.75]);
        assert_eq!(loaded.neurons.count, 3);
        assert_eq!(loaded.burst_count, 7);
        let resaved = save_connectome_to_bytes(&loaded).unwrap();
        let again = load_connectome_from_bytes(&resaved).unwrap();
        assert_eq!(again.neurons.constant_leaks, vec![0.0, 2.5, 0.75]);
        assert!(again.metadata.tags.contains_key(NEURON_CONSTANT_LEAKS_TAG));
    }

    /// (e) Corrupt or truncated bodies are rejected with the v1 error, never misread.
    #[test]
    fn corrupt_or_truncated_bodies_are_rejected_by_both_paths() {
        let v1 = bincode::serialize(&frozen_body(frozen_neurons())).unwrap();
        let interim = interim_body_bytes(vec![0.0, 2.5, 0.75]);

        // A valid v1 body is not misread as the interim layout.
        assert!(decode_interim_snapshot_body(&v1).is_none());

        for body in [&v1, &interim] {
            let truncated = &body[..body.len() - 9];
            let err = load_connectome_from_bytes(&container_v2(truncated)).unwrap_err();
            assert!(matches!(err, ConnectomeError::Deserialization(_)), "{err}");
            // Trailing data after a complete interim body is not accepted by the fallback.
        }
        let mut trailing = interim.clone();
        trailing.extend_from_slice(&[1, 2, 3]);
        assert!(decode_interim_snapshot_body(&trailing).is_none());
        assert!(load_connectome_from_bytes(&container_v2(&trailing)).is_err());

        // A corrupted length prefix in the first neuron vector is rejected.
        let mut corrupt = interim.clone();
        corrupt[4 + 8 + 8 + 7] ^= 0xFF; // top byte of a vector length prefix
        assert!(load_connectome_from_bytes(&container_v2(&corrupt)).is_err());
    }

    /// Read-only acceptance helper: decodes and validates the files named in
    /// `FEAGI_CONNECTOME_CHECK_PATHS` (colon separated). Does nothing when it is unset.
    #[test]
    fn connectomes_named_in_environment_decode_and_validate() {
        let Ok(paths) = std::env::var("FEAGI_CONNECTOME_CHECK_PATHS") else {
            return;
        };
        for path in paths.split(':').filter(|p| !p.is_empty()) {
            let snapshot = load_connectome(path).unwrap_or_else(|e| panic!("{path}: {e}"));
            snapshot
                .validate()
                .unwrap_or_else(|e| panic!("{path}: {e}"));
            let nonzero = snapshot
                .neurons
                .constant_leaks
                .iter()
                .filter(|v| **v != 0.0)
                .count();
            println!(
                "CHECK {path}: neurons={} synapses={} leaks_len={} leaks_nonzero={nonzero}",
                snapshot.neurons.count,
                snapshot.synapses.count,
                snapshot.neurons.constant_leaks.len()
            );
        }
    }
}
