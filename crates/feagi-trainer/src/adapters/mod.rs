//! Built-in adapter implementations.

pub mod class_keep;
pub mod hillenbrand_vowels;
pub mod image_folder_classification;
pub mod image_folder_segmentation;
pub mod sample_draw;
pub mod tabular_csv;
pub mod time_series;

pub use hillenbrand_vowels::{
    GroupHeldOut, HillenbrandVowelsAdapter, HillenbrandVowelsConfig, SpeakerGroup, VOWEL_CODES,
};

pub use image_folder_classification::{
    preview_image_classification, scan_image_classification_root, ClassVoxel, ImageClassCount,
    ImageClassificationPreviewFrame, ImageClassificationPreviewPage,
    ImageClassificationPreviewRequest, ImageClassificationScan, ImageClassificationSchema,
    ImageFolderClassificationAdapter, ImageFolderClassificationConfig, SplitSampleStats,
};
pub use image_folder_segmentation::{
    ImageFolderSegmentationAdapter, ImageFolderSegmentationConfig, ImageLabelPair,
    SegmentationDatasetLayout, SegmentationPreview, SegmentationPreviewFrame,
};
pub use tabular_csv::{TabularCsvAdapter, TabularCsvConfig};
pub use time_series::{
    IncompleteWindowPolicy, PreviewClassCount, TimeSeriesNormalize, TimeSeriesPackageAdapter,
    TimeSeriesPackageConfig, TimeSeriesPresentation, TimeSeriesPreview, TimeSeriesPreviewFrame,
    TimeSeriesSourceKind, TimeSeriesWindowConfig, UnknownLabelPolicy, WfdbChannelMap,
};

/// Fixture writers used by crate and integration tests.
pub mod time_series_test {
    pub use super::time_series::write_wfdb_record;
}
