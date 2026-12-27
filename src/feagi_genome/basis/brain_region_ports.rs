//! The ports of a brain region: an area listed on a side that is a member, or a port on that side of a direct child region.

use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_io_units::{AreaCoding, Frames, Placement, ValueCount};
use serde::{Deserialize, Serialize};

/// The sizes of the port areas of a block, each as its voxels along x, y and z
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortSizes {
    pub inputs: Vec<[u32; 3]>,
    pub outputs: Vec<[u32; 3]>,
}

/// The kind of signal a port carries. Saved in genome files: new kinds go last
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PortKind {
    Boolean,
    Percentage,
    Percentage2D,
    Percentage3D,
    Percentage4D,
    SignedPercentage,
    SignedPercentage2D,
    SignedPercentage3D,
    SignedPercentage4D,
    CartesianPlane,
    Misc,
    PoseEstimation,
}

impl PortKind {
    /// The kind of signal an area of this coding holds
    pub const fn of(coding: AreaCoding) -> Self {
        match coding {
            AreaCoding::Boolean => Self::Boolean,
            AreaCoding::Percentage { values, signed: false, .. } => match values {
                ValueCount::One => Self::Percentage,
                ValueCount::Two => Self::Percentage2D,
                ValueCount::Three => Self::Percentage3D,
                ValueCount::Four => Self::Percentage4D,
            },
            AreaCoding::Percentage { values, signed: true, .. } => match values {
                ValueCount::One => Self::SignedPercentage,
                ValueCount::Two => Self::SignedPercentage2D,
                ValueCount::Three => Self::SignedPercentage3D,
                ValueCount::Four => Self::SignedPercentage4D,
            },
            AreaCoding::Picture { .. } => Self::CartesianPlane,
            AreaCoding::Grid { .. } => Self::Misc,
            AreaCoding::Pose { .. } => Self::PoseEstimation,
        }
    }

    /// The word for the kind, as programs that talk to the core know it
    pub const fn word(self) -> &'static str {
        match self {
            Self::Boolean => "Boolean",
            Self::Percentage => "Percentage",
            Self::Percentage2D => "Percentage2D",
            Self::Percentage3D => "Percentage3D",
            Self::Percentage4D => "Percentage4D",
            Self::SignedPercentage => "SignedPercentage",
            Self::SignedPercentage2D => "SignedPercentage2D",
            Self::SignedPercentage3D => "SignedPercentage3D",
            Self::SignedPercentage4D => "SignedPercentage4D",
            Self::CartesianPlane => "CartesianPlane",
            Self::Misc => "Misc",
            Self::PoseEstimation => "PoseEstimation",
        }
    }
}

impl From<AreaCoding> for PortKind {
    fn from(coding: AreaCoding) -> Self {
        Self::of(coding)
    }
}

/// Where the signal type of a port came from. Saved in genome files: new sources go last
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PortSignalSource {
    /// Worked out from the sensor and motor areas wired to the port, or from the port's own coding
    Wiring,
    /// Stated by a person. Nothing works it out again
    Author,
}

/// What a port carries. A field that is None is not known. The fields are stored by position in genome files
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PortSignal {
    pub kind: Option<PortKind>,
    pub signed: Option<bool>,
    pub frame: Option<Frames>,
    pub positioning: Option<Placement>,
    pub source: PortSignalSource,
}

impl PortSignal {
    /// What an area of this coding carries, as found from the wiring
    pub const fn of_coding(coding: AreaCoding) -> Self {
        let (signed, frame, positioning) = match coding {
            AreaCoding::Boolean => (Some(false), None, None),
            AreaCoding::Percentage {
                signed, frames, placement, ..
            } => (Some(signed), Some(frames), Some(placement)),
            AreaCoding::Picture { frames } | AreaCoding::Grid { frames } | AreaCoding::Pose { frames, .. } => (None, Some(frames), None),
        };
        Self {
            kind: Some(PortKind::of(coding)),
            signed,
            frame,
            positioning,
            source: PortSignalSource::Wiring,
        }
    }

    /// The fields both agree on. The others are not known
    pub(in crate::feagi_genome) fn agreed_with(self, other: Self) -> Self {
        fn agreed<T: PartialEq>(left: Option<T>, right: Option<T>) -> Option<T> {
            if left == right {
                left
            } else {
                None
            }
        }
        Self {
            kind: agreed(self.kind, other.kind),
            signed: agreed(self.signed, other.signed),
            frame: agreed(self.frame, other.frame),
            positioning: agreed(self.positioning, other.positioning),
            source: self.source,
        }
    }
}

/// The ports of one brain region. The lists keep the order they were declared in and hold no area
/// twice. The signal types are in the order of the area IDs
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegionPorts {
    inputs: Vec<CorticalIdentifier>,
    outputs: Vec<CorticalIdentifier>,
    /// Of areas that are members of the region
    signals: Vec<(CorticalIdentifier, PortSignal)>,
}

impl RegionPorts {
    /// Of an area that is listed twice on a side, the first place counts, and of two signal types of an area, the last
    pub fn new(inputs: Vec<CorticalIdentifier>, outputs: Vec<CorticalIdentifier>, signals: Vec<(CorticalIdentifier, PortSignal)>) -> Self {
        fn without_repeats(list: Vec<CorticalIdentifier>) -> Vec<CorticalIdentifier> {
            let mut kept: Vec<CorticalIdentifier> = Vec::with_capacity(list.len());
            for area in list {
                if !kept.contains(&area) {
                    kept.push(area);
                }
            }
            kept
        }
        let mut ports = Self {
            inputs: without_repeats(inputs),
            outputs: without_repeats(outputs),
            signals: Vec::new(),
        };
        for (area, signal) in signals {
            ports.set_signal(area, signal);
        }
        ports
    }

    pub fn inputs(&self) -> &[CorticalIdentifier] {
        &self.inputs
    }

    pub fn outputs(&self) -> &[CorticalIdentifier] {
        &self.outputs
    }

    pub fn signals(&self) -> &[(CorticalIdentifier, PortSignal)] {
        &self.signals
    }

    pub fn signal(&self, area: &CorticalIdentifier) -> Option<&PortSignal> {
        self.signal_place(area).ok().map(|place| &self.signals[place].1)
    }

    /// Every area that is named, more than once for one that is named in several places
    pub(in crate::feagi_genome) fn named_areas(&self) -> impl Iterator<Item = &CorticalIdentifier> {
        self.inputs.iter().chain(&self.outputs).chain(self.signals.iter().map(|(area, _)| area))
    }

    fn signal_place(&self, area: &CorticalIdentifier) -> Result<usize, usize> {
        self.signals.binary_search_by_key(&area.to_bytes(), |(other, _)| other.to_bytes())
    }

    pub(in crate::feagi_genome) fn set_signal(&mut self, area: CorticalIdentifier, signal: PortSignal) {
        match self.signal_place(&area) {
            Ok(place) => self.signals[place].1 = signal,
            Err(place) => self.signals.insert(place, (area, signal)),
        }
    }

    pub(in crate::feagi_genome) fn take_signal(&mut self, area: &CorticalIdentifier) -> Option<PortSignal> {
        self.signal_place(area).ok().map(|place| self.signals.remove(place).1)
    }

    /// Replaces both lists, which keep the first place of an area that is named twice. The signal types stay
    pub(in crate::feagi_genome) fn set_lists(&mut self, inputs: Vec<CorticalIdentifier>, outputs: Vec<CorticalIdentifier>) {
        let signals = core::mem::take(&mut self.signals);
        *self = Self::new(inputs, outputs, Vec::new());
        self.signals = signals;
    }

    pub(in crate::feagi_genome) fn retain_inputs(&mut self, keep: impl FnMut(&CorticalIdentifier) -> bool) {
        self.inputs.retain(keep);
    }

    pub(in crate::feagi_genome) fn retain_outputs(&mut self, keep: impl FnMut(&CorticalIdentifier) -> bool) {
        self.outputs.retain(keep);
    }

    pub(in crate::feagi_genome) fn retain_signals(&mut self, mut keep: impl FnMut(&CorticalIdentifier, &PortSignal) -> bool) {
        self.signals.retain(|(area, signal)| keep(area, signal));
    }

    /// Takes a deleted area out of the lists and the signal types
    pub(in crate::feagi_genome) fn forget_area(&mut self, area: &CorticalIdentifier) {
        self.inputs.retain(|other| other != area);
        self.outputs.retain(|other| other != area);
        self.take_signal(area);
    }
}
