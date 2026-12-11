// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*!
# FEAGI Evolution & Genome Management

Handles all **genotype** operations for FEAGI:

- Genome I/O (JSON ↔ Rust structs)
- Genome validation
- Evolution operators (mutation, crossover)
- Fitness evaluation
- Population management

## Architecture

This crate manages the **genetic blueprint** (genotype) of FEAGI brains.
The actual instantiated brain structure (phenotype) is handled by `feagi-bdu`.

## Separation of Concerns

```text
feagi-evo (Genotype)        feagi-bdu (Phenotype)
─────────────────────       ─────────────────────
│ Genome JSON I/O    │  →   │ Neuroembryogenesis │
│ Genome Validation  │      │ Connectome I/O      │
│ Evolution Ops      │      │ Synaptogenesis      │
│ Fitness Eval       │      │ NPU Integration     │
└────────────────────┘      └─────────────────────┘
```

## Modules

- `genome` - Genome I/O and validation
- `evaluation` - `GenomeEvaluation` records: fitness + genome-only lineage (ADR-016)
- `circuit` - `CircuitObjectiveSpec`: circuit-level objectives and boundary resolution
- `evolution` - Evolution operators (future)
- `fitness` - Fitness evaluation (future)
- `population` - Population management (future)

Copyright 2025 Neuraville Inc.
Licensed under the Apache License, Version 2.0
*/

/// Crate version from Cargo.toml
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

// Core modules
mod amalgamation_fit;
mod amalgamation_modulators;
mod amalgamation_remap;
pub mod area_property_table;
#[cfg(feature = "connectome-artifact")]
pub mod brain_artifact;
pub mod circuit;
#[cfg(feature = "connectome-artifact")]
pub mod connectome;
pub mod converter_flat;
pub mod converter_flat_full;
pub mod converter_hierarchical_to_flat;
pub mod cortical_type_parser;
pub mod evaluation;
pub mod genome;
pub mod modulators;
pub mod plasticity_detector;
pub mod random;
pub mod randomizer_seed;
pub mod runtime;
pub mod storage;
pub mod templates;
pub mod types;
pub mod units;
pub mod validator;

// Re-export commonly used types
pub use amalgamation_fit::{
    fit_areas, plan_host_lookup_ids, validate_plan, AdapterArea, AdapterPlan, AreaFit, FitPlan,
    FitPlanError, PatternBounds, PlanContext, PlanMapping, PlanMorphology,
};
pub use amalgamation_modulators::{
    apply_modulator_name_map, plan_amalgamation_classifiers, plan_amalgamation_modulators,
    AmalgamationModulatorPlan, HostModulator, ModulatorCollisionPolicy, PlannedAdoptedModulator,
    PlannedOwnedModulator,
};
pub use amalgamation_remap::{
    apply_driver_remap, designated_io_lists_for_cloned_circuit, plan_amalgamation_regions,
    remap_classifier_area_fields, remap_guest_custom_memory_cortical_ids_for_amalgamation,
    remap_region_io_lists, rename_runtime_genome_areas, rewrite_area_properties,
    AmalgamationRegionPlan, AmalgamationRegionSpec,
};
pub use converter_flat::convert_flat_to_hierarchical;
pub use converter_flat_full::convert_flat_to_hierarchical_full;
pub use converter_hierarchical_to_flat::convert_hierarchical_to_flat;
pub use cortical_type_parser::{parse_cortical_type, validate_cortical_type};
pub use evaluation::{
    ComparabilityKey, ConfidenceInterval, EvaluationError, EvaluationId, ExperimentId,
    FitnessEstimate, FitnessObjective, FitnessOutcome, FitnessSpec, GenomeEvaluation, GenomeOrigin,
    Lineage,
};
pub use genome::parser::string_to_cortical_id;
pub use genome::{
    apply_genome_title_to_unique_top_circuit, decode_genome_artifact, encode_genome_artifact,
    load_genome_artifact_with_report, load_genome_from_artifact, load_genome_from_file,
    load_genome_from_json, load_genome_value_with_report, load_genome_with_report,
    load_genome_with_report_from_file, migrate_genome, migrate_genome_json_to_current,
    migrate_genome_value_to_current, peek_quantization_precision, save_genome_to_file,
    save_genome_to_json, strip_io_reservations_for_sharing,
    subset_runtime_genome_for_region_branch, validate_genome_artifact_file_name,
    wrap_parentless_regions_under_named_root, ChainResult, GenomeArtifactCodec,
    GenomeArtifactEncoding, GenomeParser, GenomeSaver, JsonGenomeArtifactCodec, MigrationResult,
    ParsedGenome, GENOME_ARTIFACT_EXTENSION, GENOME_ARTIFACT_MEDIA_TYPE,
};
pub use modulators::{
    driver_locked_properties, driver_locked_property_names, parse_modulator_registry,
    ModulatorInstance, ModulatorRegistry, ModulatorWrite,
};
pub use plasticity_detector::{
    extract_memory_properties, genome_has_plasticity, validate_memory_mp_properties,
    LtmEvictionMode, MemoryAreaProperties, MpChangeMode, ReplayTrigger, CAPTURE_MAX_BURSTS_KEY,
    DEFAULT_MEMORY_FIRING_THRESHOLD, LTM_EVICTION_KEY, MEMORY_NEURON_CAP_KEY, MP_CHANGE_MODE_KEY,
    MP_DELTA_QUANTIZATION_KEY, MP_LEARNING_ENABLED_KEY, MP_RATIO_QUANTIZATION_KEY,
    REPLAY_TRIGGER_KEY,
};
pub use randomizer_seed::{
    ensure_randomizer_seed, ensure_randomizer_seeds_in_genome, ensure_randomizer_seeds_in_rules,
    generate_rule_seed, is_randomizer_rule, rule_seed, MAX_GENERATED_RULE_SEED,
    RANDOMIZER_MORPHOLOGY_ID, RULE_SEED_KEY,
};
pub use runtime::{
    GenomeMetadata, GenomeSignatures, GenomeStats, Morphology, MorphologyParameters,
    MorphologyRegistry, MorphologyType, PatternElement, PhysiologyConfig, RuntimeGenome,
};
#[cfg(feature = "async-tokio")]
pub use storage::fs_storage::FileSystemStorage;
pub use storage::{GenomeStorage, StorageError};
pub use templates::{
    add_core_morphologies, create_death_area, create_fatigue_area, create_fear_area,
    create_genome_with_core_areas, create_genome_with_core_morphologies, create_hope_area,
    create_minimal_genome, create_pain_area, create_pleasure_area, create_power_area,
    ensure_core_components, get_default_neural_properties, load_barebones_genome,
    load_essential_genome, load_test_genome, load_vision_genome, BAREBONES_GENOME_JSON,
    ESSENTIAL_GENOME_JSON, TEST_GENOME_JSON, VISION_GENOME_JSON,
};
pub use types::{EvoError, EvoResult};
pub use validator::{validate_genome, ValidationResult};
