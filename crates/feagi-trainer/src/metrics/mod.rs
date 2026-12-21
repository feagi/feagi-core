//! Built-in metric-pack implementations.

pub mod classification;
pub mod episodic_control;
pub(crate) mod log_spectrum;
pub mod segmentation;
pub mod spectral_sequence;
pub mod spike_cost;

pub use classification::ClassificationMetricPack;
pub use episodic_control::EpisodicControlMetricPack;
pub use segmentation::SegmentationMetricPack;
pub use spectral_sequence::{
    score_spectral_sequence, SpectralScoreFlag, SpectralSequenceScore, SpectralSequenceScoreConfig,
};
pub use spike_cost::NetworkSpikeCostPack;
