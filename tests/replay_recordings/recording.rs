//! The files of one recording of the old core, read into structs.

use flate2::read::GzDecoder;
use serde::de::{DeserializeOwned, IgnoredAny};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
struct MetaFile {
    genome: String,
}

#[derive(Deserialize)]
struct StimulusFile {
    entries: Vec<StimulusEntryFile>,
}

#[derive(Deserialize)]
struct StimulusEntryFile {
    area: String,
    rel_burst: usize,
    potential: f32,
    voxels: Vec<[usize; 3]>,
}

/// What the old core gave for one area in one burst. `m` holds the fires of memory neurons: the
/// number of the neuron, and a kind the new core has no use for
#[derive(Deserialize)]
struct FiredFile {
    v: Vec<[usize; 4]>,
    m: Vec<(u64, IgnoredAny)>,
}

type FiredByArea = BTreeMap<String, FiredFile>;

#[derive(Deserialize)]
struct FiringFile {
    /// The burst counter of the old core before the first step, and after the last one. Their
    /// difference is the number of bursts that were run, whether or not anything fired in them
    counter_before_first_step: usize,
    counter_after: usize,
    start_burst: BTreeMap<usize, FiredByArea>,
    bursts_relative: BTreeMap<usize, FiredByArea>,
}

#[derive(Deserialize)]
struct AreasFile {
    areas: BTreeMap<String, AreaFile>,
}

#[derive(Deserialize)]
struct AreaFile {
    cortical_name: String,
    cortical_dimensions: [u32; 3],
    neurons_per_voxel: u32,
}

#[derive(Deserialize)]
struct NeuronSettingsFile {
    neuron_settings: BTreeMap<String, NeuronSettingFile>,
}

#[derive(Deserialize)]
struct NeuronSettingFile {
    neuron_consecutive_fire_count: u32,
}

/// One potential the old core was given: the voxel it landed on, in the burst it fired
pub struct RecordedInput {
    pub old_area: String,
    pub burst: usize,
    pub voxel: [usize; 3],
    pub potential: f32,
}

/// One fire of the old core
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct RecordedFire {
    pub burst: usize,
    pub old_area: String,
    pub voxel: [usize; 3],
}

/// One fire of a memory neuron of the old core. The recording has lost the neurons that are gone,
/// so it holds no more than the fires of the ones that were left
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct RecordedMemoryFire {
    pub burst: usize,
    pub old_area: String,
    /// The number the old core gave the memory neuron
    pub neuron: u64,
}

/// What the old core had for an area before it ran
pub struct RecordedArea {
    pub name: String,
    pub dimensions: [u32; 3],
    pub neurons_per_voxel: u32,
    /// How many bursts in a row a neuron may fire; 0 when there is no limit
    pub consecutive_fire_limit: u32,
}

pub struct Recording {
    /// Name of the genome file, without its folder
    pub genome_file: String,
    pub inputs: Vec<RecordedInput>,
    pub fires: Vec<RecordedFire>,
    /// The fires of memory neurons, apart from the others. The replay of whole genomes refuses a
    /// recording that has any
    pub memory_fires: Vec<RecordedMemoryFire>,
    /// By old area id
    pub areas: BTreeMap<String, RecordedArea>,
    /// The number of bursts run after the start burst, from the burst counter of the file. The last
    /// bursts may have no fire at all, so the fires cannot tell
    pub last_burst: usize,
}

fn open(path: &Path) -> Result<BufReader<File>, String> {
    File::open(path)
        .map(BufReader::new)
        .map_err(|error| format!("cannot open {}: {error}", path.display()))
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T, String> {
    serde_json::from_reader(open(path)?).map_err(|error| format!("cannot read {}: {error}", path.display()))
}

fn read_gzip_json<T: DeserializeOwned>(path: &Path) -> Result<T, String> {
    serde_json::from_reader(BufReader::new(GzDecoder::new(open(path)?))).map_err(|error| format!("cannot read {}: {error}", path.display()))
}

impl Recording {
    /// Reads the recording in `folder`. Its meta file says which genome it ran
    pub fn read(folder: &Path) -> Result<Self, String> {
        let meta: MetaFile = read_json(&folder.join("meta.json"))?;
        let genome_file = Path::new(&meta.genome)
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| format!("{}: the genome has no file name", folder.display()))?
            .to_string();

        let stimulus: StimulusFile = read_json(&folder.join("stimulus.json"))?;
        let mut inputs = Vec::new();
        for entry in stimulus.entries {
            for voxel in entry.voxels {
                inputs.push(RecordedInput {
                    old_area: entry.area.clone(),
                    burst: entry.rel_burst,
                    voxel,
                    potential: entry.potential,
                });
            }
        }

        let firing: FiringFile = read_gzip_json(&folder.join("firing.json.gz"))?;
        let last_burst = firing
            .counter_after
            .checked_sub(firing.counter_before_first_step)
            .ok_or_else(|| format!("{}: the burst counter after the run is lower than before it", folder.display()))?;
        let mut fires = Vec::new();
        let mut memory_fires = Vec::new();
        for (burst, by_area) in firing.start_burst.into_iter().chain(firing.bursts_relative) {
            if burst > last_burst {
                return Err(format!(
                    "{}: there are fires in burst {burst}, after the last burst {last_burst}",
                    folder.display()
                ));
            }
            for (old_area, fired) in by_area {
                for (neuron, _kind) in fired.m {
                    memory_fires.push(RecordedMemoryFire {
                        burst,
                        old_area: old_area.clone(),
                        neuron,
                    });
                }
                for [x, y, z, _kind] in fired.v {
                    fires.push(RecordedFire {
                        burst,
                        old_area: old_area.clone(),
                        voxel: [x, y, z],
                    });
                }
            }
        }

        let areas: AreasFile = read_json(&folder.join("areas.json"))?;
        let settings: NeuronSettingsFile = read_json(&folder.join("neuron_settings.json"))?;
        let areas = areas
            .areas
            .into_iter()
            .map(|(old_id, area)| {
                let consecutive_fire_limit = settings
                    .neuron_settings
                    .get(&old_id)
                    .map_or(0, |setting| setting.neuron_consecutive_fire_count);
                let area = RecordedArea {
                    name: area.cortical_name,
                    dimensions: area.cortical_dimensions,
                    neurons_per_voxel: area.neurons_per_voxel,
                    consecutive_fire_limit,
                };
                (old_id, area)
            })
            .collect();

        Ok(Self {
            genome_file,
            inputs,
            fires,
            memory_fires,
            areas,
            last_burst,
        })
    }
}

/// The folder of a genome of the set, given the folder of its recording
pub fn genome_path(set: &Path, recording: &Recording) -> PathBuf {
    set.join("genomes").join(&recording.genome_file)
}
