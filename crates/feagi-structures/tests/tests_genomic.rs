//! Tests for the genomic module
//!
//! This module contains comprehensive tests for genomic data structures
//! including cortical types, cortical IDs, descriptors, and sensory cortical units.

use feagi_structures::genomic::cortical_area::descriptors::*;
use feagi_structures::genomic::cortical_area::io_cortical_area_configuration_flag::*;
use feagi_structures::genomic::cortical_area::*;
use feagi_structures::genomic::*;
use feagi_structures::FeagiDataError;

// TODO tests for Brain_Regions

/// Tests for genomic/cortical_area/ subdirectory
#[cfg(test)]
mod test_cortical_area {
    use super::*;

    /// Tests for cortical_area/cortical_area.rs
    mod cortical_area_tests {
        use super::*;
        use feagi_structures::genomic::cortical_area::CorticalArea;
        use feagi_structures::genomic::descriptors::GenomeCoordinate3D;

        #[test]
        fn test_cortical_area_creation() {
            let dims = CorticalAreaDimensions::new(128, 128, 20).unwrap();
            let cortical_id = CoreCorticalType::Power.to_cortical_id();
            let position = GenomeCoordinate3D::new(0, 0, 0);

            let cortical_type = CorticalAreaType::Core(CoreCorticalType::Power);

            let area = CorticalArea::new(
                cortical_id,
                0,
                "Power Area".to_string(),
                dims,
                position,
                cortical_type,
            )
            .unwrap();

            assert_eq!(area.cortical_id, cortical_id);
            assert_eq!(area.name, "Power Area");
            assert_eq!(area.total_voxels(), 128 * 128 * 20);
            assert_eq!(area.position, position);
        }

        #[test]
        fn test_properties() {
            let dims = CorticalAreaDimensions::new(10, 10, 10).unwrap();
            let cortical_id = CoreCorticalType::Death.to_cortical_id();
            let position = GenomeCoordinate3D::new(0, 0, 0);

            let cortical_type = CorticalAreaType::Core(CoreCorticalType::Death);

            let mut area = CorticalArea::new(
                cortical_id,
                0,
                "Test".to_string(),
                dims,
                position,
                cortical_type,
            )
            .unwrap();

            area.properties
                .insert("neurons_per_voxel".to_string(), serde_json::json!(1));
            area.properties.insert(
                "description".to_string(),
                serde_json::json!("Test area for death signal"),
            );

            assert_eq!(
                area.get_property("neurons_per_voxel"),
                Some(&serde_json::json!(1))
            );
            assert_eq!(
                area.get_property("description"),
                Some(&serde_json::json!("Test area for death signal"))
            );
        }

        #[test]
        fn test_empty_name_rejected() {
            let dims = CorticalAreaDimensions::new(10, 10, 10).unwrap();
            let cortical_id = CoreCorticalType::Power.to_cortical_id();
            let position = GenomeCoordinate3D::new(0, 0, 0);

            let cortical_type = CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire);

            let result = CorticalArea::new(
                cortical_id,
                0,
                "".to_string(),
                dims,
                position,
                cortical_type,
            );

            assert!(result.is_err());
        }

        #[test]
        fn test_whitespace_only_name_rejected() {
            let dims = CorticalAreaDimensions::new(10, 10, 10).unwrap();
            let cortical_id = CoreCorticalType::Power.to_cortical_id();
            let position = GenomeCoordinate3D::new(0, 0, 0);

            let cortical_type = CorticalAreaType::Core(CoreCorticalType::Power);

            let result = CorticalArea::new(
                cortical_id,
                0,
                "   ".to_string(),
                dims,
                position,
                cortical_type,
            );

            assert!(result.is_err());
        }

        #[test]
        fn test_get_property_returns_none_for_missing() {
            let dims = CorticalAreaDimensions::new(10, 10, 10).unwrap();
            let cortical_id = CoreCorticalType::Death.to_cortical_id();
            let position = GenomeCoordinate3D::new(0, 0, 0);
            let cortical_type = CorticalAreaType::Core(CoreCorticalType::Death);

            let area = CorticalArea::new(
                cortical_id,
                0,
                "Test".to_string(),
                dims,
                position,
                cortical_type,
            )
            .unwrap();

            assert!(area.get_property("nonexistent_key").is_none());
        }

        #[test]
        fn test_cortical_area_dimensions_accessor() {
            let dims = CorticalAreaDimensions::new(128, 256, 64).unwrap();
            let cortical_id = CoreCorticalType::Power.to_cortical_id();
            let position = GenomeCoordinate3D::new(10, 20, 30);
            let cortical_type = CorticalAreaType::Core(CoreCorticalType::Power);

            let area = CorticalArea::new(
                cortical_id,
                0,
                "Test Area".to_string(),
                dims,
                position,
                cortical_type,
            )
            .unwrap();

            assert_eq!(area.dimensions.width, 128);
            assert_eq!(area.dimensions.height, 256);
            assert_eq!(area.dimensions.depth, 64);
        }

        #[test]
        fn test_cortical_area_cortical_idx() {
            let dims = CorticalAreaDimensions::new(10, 10, 10).unwrap();
            let cortical_id = CoreCorticalType::Power.to_cortical_id();
            let position = GenomeCoordinate3D::new(0, 0, 0);
            let cortical_type = CorticalAreaType::Core(CoreCorticalType::Power);

            let area = CorticalArea::new(
                cortical_id,
                42,
                "Test".to_string(),
                dims,
                position,
                cortical_type,
            )
            .unwrap();

            assert_eq!(area.cortical_idx, 42);
        }

        #[test]
        fn test_cortical_area_type_variants() {
            let dims = CorticalAreaDimensions::new(10, 10, 10).unwrap();
            let position = GenomeCoordinate3D::new(0, 0, 0);

            // Test Core type
            let core_id = CoreCorticalType::Power.to_cortical_id();
            let core_type = CorticalAreaType::Core(CoreCorticalType::Power);
            let core_area = CorticalArea::new(
                core_id,
                0,
                "Core Area".to_string(),
                dims,
                position,
                core_type,
            )
            .unwrap();
            assert_eq!(core_area.cortical_type, core_type);

            // Test Custom type
            let custom_id = CoreCorticalType::Death.to_cortical_id();
            let custom_type = CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire);
            let custom_area = CorticalArea::new(
                custom_id,
                1,
                "Custom Area".to_string(),
                dims,
                position,
                custom_type,
            )
            .unwrap();
            assert_eq!(custom_area.cortical_type, custom_type);

            // Test Memory type
            let memory_id = CoreCorticalType::Power.to_cortical_id();
            let memory_type = CorticalAreaType::Memory(MemoryCorticalType::Memory);
            let memory_area = CorticalArea::new(
                memory_id,
                2,
                "Memory Area".to_string(),
                dims,
                position,
                memory_type,
            )
            .unwrap();
            assert_eq!(memory_area.cortical_type, memory_type);
        }

        #[test]
        fn test_cortical_area_serialization() {
            let dims = CorticalAreaDimensions::new(64, 64, 10).unwrap();
            let cortical_id = CoreCorticalType::Power.to_cortical_id();
            let position = GenomeCoordinate3D::new(10, 20, 30);

            let cortical_type = CorticalAreaType::Memory(MemoryCorticalType::Memory);

            let mut area = CorticalArea::new(
                cortical_id,
                5,
                "Test Area".to_string(),
                dims,
                position,
                cortical_type,
            )
            .unwrap();

            area.properties
                .insert("neurons_per_voxel".to_string(), serde_json::json!(4));
            area.properties.insert(
                "description".to_string(),
                serde_json::json!("Memory storage area"),
            );

            // Serialize to JSON
            let json = serde_json::to_string(&area).unwrap();

            // Deserialize back
            let deserialized: CorticalArea = serde_json::from_str(&json).unwrap();

            assert_eq!(deserialized.cortical_id, area.cortical_id);
            assert_eq!(deserialized.name, "Test Area");
            assert_eq!(deserialized.cortical_idx, 5);
            assert_eq!(deserialized.cortical_type, cortical_type);
            assert_eq!(deserialized.position, position);
            assert_eq!(
                deserialized.get_property("neurons_per_voxel"),
                Some(&serde_json::json!(4))
            );
            assert_eq!(
                deserialized.get_property("description"),
                Some(&serde_json::json!("Memory storage area"))
            );
        }
    }

    /// Tests for cortical_area/cortical_area_type.rs
    mod test_cortical_area_type {
        use super::*;

        mod test_core_cortical_type {
            use super::*;

            #[test]
            fn test_core_cortical_type_death() {
                let core_type = CoreCorticalType::Death;
                let cortical_id = core_type.to_cortical_id();
                assert_eq!(format!("{}", cortical_id), cortical_id.as_base_64());
            }

            #[test]
            fn test_core_cortical_type_power() {
                let core_type = CoreCorticalType::Power;
                let cortical_id = core_type.to_cortical_id();
                assert_eq!(format!("{}", cortical_id), cortical_id.as_base_64());
            }

            #[test]
            fn test_core_cortical_type_display() {
                let death_type = CoreCorticalType::Death;
                let power_type = CoreCorticalType::Power;
                let fatigue_type = CoreCorticalType::Fatigue;
                let pain_type = CoreCorticalType::Pain;
                let pleasure_type = CoreCorticalType::Pleasure;
                let fear_type = CoreCorticalType::Fear;
                let hope_type = CoreCorticalType::Hope;

                assert_eq!(format!("{}", death_type), "CoreCorticalType(Death)");
                assert_eq!(format!("{}", power_type), "CoreCorticalType(Power)");
                assert_eq!(format!("{}", fatigue_type), "CoreCorticalType(Fatigue)");
                assert_eq!(format!("{}", pain_type), "CoreCorticalType(Pain)");
                assert_eq!(format!("{}", pleasure_type), "CoreCorticalType(Pleasure)");
                assert_eq!(format!("{}", fear_type), "CoreCorticalType(Fear)");
                assert_eq!(format!("{}", hope_type), "CoreCorticalType(Hope)");
            }

            #[test]
            fn test_core_cortical_type_fatigue() {
                let core_type = CoreCorticalType::Fatigue;
                let cortical_id = core_type.to_cortical_id();
                assert_eq!(cortical_id.as_bytes(), b"___fatig");
            }

            #[test]
            fn test_core_cortical_type_roundtrip() {
                for core_type in [
                    CoreCorticalType::Death,
                    CoreCorticalType::Power,
                    CoreCorticalType::Fatigue,
                    CoreCorticalType::Pain,
                    CoreCorticalType::Pleasure,
                    CoreCorticalType::Fear,
                    CoreCorticalType::Hope,
                ] {
                    let cortical_id = core_type.to_cortical_id();
                    let recovered = cortical_id.as_cortical_type().unwrap();
                    match recovered {
                        CorticalAreaType::Core(recovered_core) => {
                            assert_eq!(core_type, recovered_core);
                        }
                        _ => panic!("Expected Core variant"),
                    }
                }
            }
        }

        mod test_cortical_area_type_display {
            use super::*;

            #[test]
            fn test_cortical_area_type_display_core() {
                let area_type = CorticalAreaType::Core(CoreCorticalType::Power);
                assert!(format!("{}", area_type).contains("Core"));
            }

            #[test]
            fn test_cortical_area_type_display_custom() {
                let area_type = CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire);
                assert!(format!("{}", area_type).contains("Custom"));
            }

            #[test]
            fn test_cortical_area_type_display_memory() {
                let area_type = CorticalAreaType::Memory(MemoryCorticalType::Memory);
                assert!(format!("{}", area_type).contains("Memory"));
            }

            #[test]
            fn test_cortical_area_type_display_brain_input() {
                let io_type = IOCorticalAreaConfigurationFlag::Percentage(
                    FrameChangeHandling::Absolute,
                    PercentageNeuronPositioning::Linear,
                );
                let area_type = CorticalAreaType::BrainInput(io_type);
                assert!(format!("{}", area_type).contains("BrainInput"));
            }

            #[test]
            fn test_cortical_area_type_display_brain_output() {
                let io_type = IOCorticalAreaConfigurationFlag::Boolean;
                let area_type = CorticalAreaType::BrainOutput(io_type);
                assert!(format!("{}", area_type).contains("BrainOutput"));
            }

            #[test]
            fn test_custom_cortical_type_display() {
                let custom_type = CustomCorticalType::LeakyIntegrateFire;
                assert_eq!(format!("{}", custom_type), "Leaky IntegrateFire");
            }

            #[test]
            fn test_memory_cortical_type_display() {
                let memory_type = MemoryCorticalType::Memory;
                assert_eq!(format!("{}", memory_type), "Memory");
            }
        }

        mod test_cortical_area_type_variants {
            use super::*;

            #[test]
            fn test_cortical_area_type_core_variant() {
                let area_type = CorticalAreaType::Core(CoreCorticalType::Death);

                match area_type {
                    CorticalAreaType::Core(CoreCorticalType::Death) => (),
                    _ => panic!("Expected Core(Death) variant"),
                }
            }

            #[test]
            fn test_cortical_area_type_custom_variant() {
                let area_type = CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire);

                match area_type {
                    CorticalAreaType::Custom(_) => (),
                    _ => panic!("Expected Custom variant"),
                }
            }

            #[test]
            fn test_cortical_area_type_memory_variant() {
                let area_type = CorticalAreaType::Memory(MemoryCorticalType::Memory);

                match area_type {
                    CorticalAreaType::Memory(_) => (),
                    _ => panic!("Expected Memory variant"),
                }
            }

            #[test]
            fn test_cortical_area_type_brain_input_variant() {
                let io_type = IOCorticalAreaConfigurationFlag::Percentage(
                    FrameChangeHandling::Absolute,
                    PercentageNeuronPositioning::Linear,
                );
                let area_type = CorticalAreaType::BrainInput(io_type);

                match area_type {
                    CorticalAreaType::BrainInput(_) => (),
                    _ => panic!("Expected BrainInput variant"),
                }
            }

            #[test]
            fn test_cortical_area_type_brain_output_variant() {
                let io_type = IOCorticalAreaConfigurationFlag::Percentage(
                    FrameChangeHandling::Incremental,
                    PercentageNeuronPositioning::Fractional,
                );
                let area_type = CorticalAreaType::BrainOutput(io_type);

                match area_type {
                    CorticalAreaType::BrainOutput(_) => (),
                    _ => panic!("Expected BrainOutput variant"),
                }
            }
        }
    }

    /// Tests for cortical_area/cortical_id.rs
    mod test_cortical_id {
        use super::*;

        mod test_cortical_id_creation {
            use super::*;

            #[test]
            fn test_cortical_id_constants() {
                assert_eq!(CorticalID::CORTICAL_ID_LENGTH, 8);
                assert_eq!(CorticalID::NUMBER_OF_BYTES, 8);
                assert_eq!(CorticalID::CORTICAL_ID_LENGTH, CorticalID::NUMBER_OF_BYTES);
            }

            #[test]
            fn test_cortical_id_from_core_death() {
                let cortical_id = CoreCorticalType::Death.to_cortical_id();
                assert_eq!(format!("{}", cortical_id), cortical_id.as_base_64());
            }

            #[test]
            fn test_cortical_id_from_core_power() {
                let cortical_id = CoreCorticalType::Power.to_cortical_id();
                assert_eq!(format!("{}", cortical_id), cortical_id.as_base_64());
            }

            #[test]
            fn test_invalid_cortical_id() {
                let cortical_id_result = CorticalID::try_from_base_64("short");
                assert!(cortical_id_result.is_err());
            }
        }

        mod test_cortical_id_properties {
            use super::*;

            #[test]
            fn test_cortical_id_as_bytes() {
                let cortical_id = CoreCorticalType::Death.to_cortical_id();
                let bytes = cortical_id.as_bytes();
                assert_eq!(bytes, b"___death");
            }

            #[test]
            fn test_cortical_id_display() {
                let cortical_id = CoreCorticalType::Power.to_cortical_id();
                let display_string = format!("{}", cortical_id);
                assert_eq!(display_string, cortical_id.as_base_64());
            }

            #[test]
            fn test_cortical_id_as_cortical_type_core_death() {
                let cortical_id = CoreCorticalType::Death.to_cortical_id();
                let cortical_type = cortical_id.as_cortical_type().unwrap();

                match cortical_type {
                    CorticalAreaType::Core(CoreCorticalType::Death) => (),
                    _ => panic!("Expected Core(Death) cortical type"),
                }
            }

            #[test]
            fn test_cortical_id_as_cortical_type_core_power() {
                let cortical_id = CoreCorticalType::Power.to_cortical_id();
                let cortical_type = cortical_id.as_cortical_type().unwrap();

                match cortical_type {
                    CorticalAreaType::Core(CoreCorticalType::Power) => (),
                    _ => panic!("Expected Core(Power) cortical type"),
                }
            }

            #[test]
            fn test_cortical_id_write_to_bytes() {
                let cortical_id = CoreCorticalType::Death.to_cortical_id();
                let mut buffer = [0u8; 8];
                cortical_id.write_id_to_bytes(&mut buffer);
                assert_eq!(&buffer, b"___death");
            }

            #[test]
            fn test_cortical_id_clone() {
                let cortical_id1 = CoreCorticalType::Power.to_cortical_id();
                let cortical_id2 = cortical_id1;

                assert_eq!(cortical_id1, cortical_id2);
                assert_eq!(format!("{}", cortical_id1), format!("{}", cortical_id2));
            }

            #[test]
            fn test_cortical_id_copy() {
                let cortical_id1 = CoreCorticalType::Death.to_cortical_id();
                let cortical_id2 = cortical_id1; // Copy, not move

                assert_eq!(cortical_id1, cortical_id2);
            }
        }

        mod test_cortical_id_conversions {
            use super::*;

            #[test]
            fn test_cortical_id_try_from_bytes_core() {
                let bytes: [u8; 8] = *b"___death";
                let cortical_id = CorticalID::try_from_bytes(&bytes).unwrap();
                assert_eq!(cortical_id.as_bytes(), &bytes);
            }

            #[test]
            fn test_cortical_id_try_from_bytes_invalid() {
                let bytes: [u8; 8] = *b"xxxxxxxx";
                let result = CorticalID::try_from_bytes(&bytes);
                assert!(result.is_err());
            }

            #[test]
            fn test_cortical_id_try_from_u64_roundtrip() {
                let original = CoreCorticalType::Power.to_cortical_id();
                let as_u64 = original.as_u64();
                let restored = CorticalID::try_from_u64(as_u64).unwrap();
                assert_eq!(original, restored);
            }

            #[test]
            fn test_cortical_id_try_from_base64_roundtrip() {
                let original = CoreCorticalType::Death.to_cortical_id();
                let as_base64 = original.as_base_64();
                let restored = CorticalID::try_from_base_64(&as_base64).unwrap();
                assert_eq!(original, restored);
            }

            #[test]
            fn test_cortical_id_try_from_base64_invalid() {
                let result = CorticalID::try_from_base_64("not valid base64!!!");
                assert!(result.is_err());
            }

            #[test]
            fn test_cortical_id_try_from_base64_wrong_length() {
                // Valid base64 but only 4 bytes when decoded
                let short = base64::Engine::encode(
                    &base64::engine::general_purpose::STANDARD,
                    [1u8, 2, 3, 4],
                );
                let result = CorticalID::try_from_base_64(&short);
                assert!(result.is_err());
            }

            #[test]
            fn test_cortical_id_serialization_roundtrip() {
                let original = CoreCorticalType::Power.to_cortical_id();
                let serialized = serde_json::to_string(&original).unwrap();
                let deserialized: CorticalID = serde_json::from_str(&serialized).unwrap();
                assert_eq!(original, deserialized);
            }
        }

        mod test_cortical_id_extraction {
            use super::*;

            #[test]
            fn test_extract_subtype_for_input() {
                // Create an IPU cortical ID
                let io_type = IOCorticalAreaConfigurationFlag::Percentage(
                    FrameChangeHandling::Absolute,
                    PercentageNeuronPositioning::Linear,
                );
                let cortical_id = io_type.as_io_cortical_id(
                    true,
                    *b"tst",
                    CorticalUnitIndex::from(0u16),
                    CorticalSubUnitIndex::from(0u8),
                );

                let subtype = cortical_id.extract_subtype();
                assert_eq!(subtype, Some("tst".to_string()));
            }

            #[test]
            fn test_extract_subtype_for_output() {
                let io_type = IOCorticalAreaConfigurationFlag::Boolean;
                let cortical_id = io_type.as_io_cortical_id(
                    false,
                    *b"mot",
                    CorticalUnitIndex::from(0u16),
                    CorticalSubUnitIndex::from(0u8),
                );

                let subtype = cortical_id.extract_subtype();
                assert_eq!(subtype, Some("mot".to_string()));
            }

            #[test]
            fn test_extract_subtype_for_core_returns_none() {
                let cortical_id = CoreCorticalType::Death.to_cortical_id();
                let subtype = cortical_id.extract_subtype();
                assert!(subtype.is_none());
            }

            #[test]
            fn test_extract_unit_id_for_core_returns_none() {
                let cortical_id = CoreCorticalType::Power.to_cortical_id();
                let unit_id = cortical_id.extract_unit_id();
                assert!(unit_id.is_none());
            }

            #[test]
            fn test_extract_group_id_for_core_returns_none() {
                let cortical_id = CoreCorticalType::Fatigue.to_cortical_id();
                let group_id = cortical_id.extract_group_id();
                assert!(group_id.is_none());
            }
        }
    }

    /// Tests for cortical_area/descriptors.rs
    mod test_descriptors {
        use super::*;

        mod test_indices {
            use super::*;

            #[test]
            fn test_cortical_group_index_creation() {
                let index = CorticalUnitIndex::from(42u16);
                assert_eq!(*index, 42u16);
            }

            #[test]
            fn test_cortical_group_index_deref() {
                let index = CorticalUnitIndex::from(100u16);
                assert_eq!(*index, 100u16);
            }

            #[test]
            fn test_cortical_group_index_max_value() {
                let index = CorticalUnitIndex::from(u16::MAX);
                assert_eq!(*index, u16::MAX);
            }

            #[test]
            fn test_cortical_group_index_zero() {
                let index = CorticalUnitIndex::from(0u16);
                assert_eq!(*index, 0u16);
            }

            #[test]
            fn test_cortical_group_index_equality() {
                let index1 = CorticalUnitIndex::from(50u16);
                let index2 = CorticalUnitIndex::from(50u16);
                let index3 = CorticalUnitIndex::from(51u16);

                assert_eq!(index1, index2);
                assert_ne!(index1, index3);
            }

            #[test]
            fn test_cortical_group_index_ordering() {
                let index1 = CorticalUnitIndex::from(10u16);
                let index2 = CorticalUnitIndex::from(20u16);

                assert!(index1 < index2);
                assert!(index2 > index1);
            }

            #[test]
            fn test_cortical_channel_index_creation() {
                let index = CorticalChannelIndex::from(1000u32);
                assert_eq!(*index, 1000u32);
            }

            #[test]
            fn test_cortical_channel_index_max_value() {
                let index = CorticalChannelIndex::from(u32::MAX);
                assert_eq!(*index, u32::MAX);
            }

            #[test]
            fn test_cortical_unit_index_creation() {
                let index = CorticalSubUnitIndex::from(5u8);
                assert_eq!(*index, 5u8);
            }

            #[test]
            fn test_cortical_unit_index_max_value() {
                let index = CorticalSubUnitIndex::from(u8::MAX);
                assert_eq!(*index, u8::MAX);
            }
        }

        mod test_counts {
            use super::*;

            #[test]
            fn test_cortical_channel_count_valid() {
                let count = CorticalChannelCount::new(5).unwrap();
                assert_eq!(*count, 5u32);
            }

            #[test]
            fn test_cortical_channel_count_minimum() {
                let count = CorticalChannelCount::new(1).unwrap();
                assert_eq!(*count, 1u32);
            }

            #[test]
            fn test_cortical_channel_count_large() {
                let count = CorticalChannelCount::new(u32::MAX).unwrap();
                assert_eq!(*count, u32::MAX);
            }

            #[test]
            fn test_cortical_channel_count_zero_error() {
                let result = CorticalChannelCount::new(0);
                assert!(result.is_err());
                if let Err(FeagiDataError::BadParameters(msg)) = result {
                    assert!(msg.contains("cannot be zero"));
                } else {
                    panic!("Expected BadParameters error");
                }
            }

            #[test]
            fn test_neuron_depth_valid() {
                let depth = NeuronDepth::new(3).unwrap();
                assert_eq!(*depth, 3u32);
            }

            #[test]
            fn test_neuron_depth_zero_error() {
                let result = NeuronDepth::new(0);
                assert!(result.is_err());
                if let Err(FeagiDataError::BadParameters(msg)) = result {
                    assert!(msg.contains("cannot be zero"));
                } else {
                    panic!("Expected BadParameters error");
                }
            }

            #[test]
            fn test_neuron_depth_max_value() {
                let depth = NeuronDepth::new(u32::MAX).unwrap();
                assert_eq!(*depth, u32::MAX);
            }
        }

        mod test_coordinates {
            use super::*;

            #[test]
            fn test_neuron_voxel_coordinate_creation() {
                let coord = NeuronVoxelCoordinate::new(10, 20, 30);
                assert_eq!(coord.x, 10);
                assert_eq!(coord.y, 20);
                assert_eq!(coord.z, 30);
            }

            #[test]
            fn test_neuron_voxel_coordinate_zero_values() {
                let coord = NeuronVoxelCoordinate::new(0, 0, 0);
                assert_eq!(coord.x, 0);
                assert_eq!(coord.y, 0);
                assert_eq!(coord.z, 0);
            }

            #[test]
            fn test_neuron_voxel_coordinate_max_values() {
                let coord = NeuronVoxelCoordinate::new(u32::MAX, u32::MAX, u32::MAX);
                assert_eq!(coord.x, u32::MAX);
                assert_eq!(coord.y, u32::MAX);
                assert_eq!(coord.z, u32::MAX);
            }
        }

        mod test_dimensions {
            use super::*;

            #[test]
            fn test_cortical_channel_dimensions_valid() {
                let dims = CorticalChannelDimensions::new(10, 20, 30).unwrap();
                assert_eq!(dims.width, 10);
                assert_eq!(dims.height, 20);
                assert_eq!(dims.depth, 30);
            }

            #[test]
            fn test_cortical_channel_dimensions_minimum() {
                let dims = CorticalChannelDimensions::new(1, 1, 1).unwrap();
                assert_eq!(dims.width, 1);
                assert_eq!(dims.height, 1);
                assert_eq!(dims.depth, 1);
            }

            #[test]
            fn test_cortical_channel_dimensions_zero_error() {
                let result = CorticalChannelDimensions::new(0, 10, 10);
                assert!(result.is_err());
            }

            #[test]
            fn test_cortical_area_dimensions_valid() {
                let dims = CorticalAreaDimensions::new(100, 200, 300).unwrap();
                assert_eq!(dims.width, 100);
                assert_eq!(dims.height, 200);
                assert_eq!(dims.depth, 300);
            }

            #[test]
            fn test_zero_values_in_dimensions() {
                assert!(CorticalChannelDimensions::new(0, 10, 10).is_err());
                assert!(CorticalChannelDimensions::new(10, 0, 10).is_err());
                assert!(CorticalChannelDimensions::new(10, 10, 0).is_err());

                assert!(CorticalAreaDimensions::new(0, 10, 10).is_err());
                assert!(CorticalAreaDimensions::new(10, 0, 10).is_err());
                assert!(CorticalAreaDimensions::new(10, 10, 0).is_err());
            }

            #[test]
            fn test_cortical_area_dimensions_total_voxels() {
                let dims = CorticalAreaDimensions::new(10, 20, 30).unwrap();
                assert_eq!(dims.total_voxels(), 10 * 20 * 30);
            }

            #[test]
            fn test_cortical_area_dimensions_total_voxels_single() {
                let dims = CorticalAreaDimensions::new(1, 1, 1).unwrap();
                assert_eq!(dims.total_voxels(), 1);
            }

            #[test]
            fn test_cortical_channel_dimensions_total_voxels() {
                let dims = CorticalChannelDimensions::new(5, 10, 15).unwrap();
                assert_eq!(dims.total_voxels(), 5 * 10 * 15);
            }
        }

        mod test_index_get_methods {
            use super::*;

            #[test]
            fn test_cortical_unit_index_get() {
                let index = CorticalUnitIndex::from(42u16);
                assert_eq!(index.get(), 42u16);
            }

            #[test]
            fn test_cortical_sub_unit_index_get() {
                let index = CorticalSubUnitIndex::from(17u8);
                assert_eq!(index.get(), 17u8);
            }

            #[test]
            fn test_cortical_channel_index_get() {
                let index = CorticalChannelIndex::from(12345u32);
                assert_eq!(index.get(), 12345u32);
            }
        }
    }

    /// Tests for cortical_area/io_cortical_area_configuration_flag.rs
    mod test_io_cortical_area_configuration_flag {
        use super::*;

        mod test_frame_change_handling {
            use super::*;

            #[test]
            fn test_frame_change_handling_variants() {
                let absolute = FrameChangeHandling::Absolute;
                let incremental = FrameChangeHandling::Incremental;

                assert_ne!(absolute, incremental);
            }

            #[test]
            fn test_frame_change_handling_default() {
                let default = FrameChangeHandling::default();
                assert_eq!(default, FrameChangeHandling::Absolute);
            }

            #[test]
            fn test_frame_change_handling_display() {
                assert_eq!(format!("{}", FrameChangeHandling::Absolute), "Absolute");
                assert_eq!(
                    format!("{}", FrameChangeHandling::Incremental),
                    "Incremental"
                );
            }

            #[test]
            fn test_frame_change_handling_try_from_serde_map() {
                let mut map = serde_json::Map::new();
                map.insert(
                    "frame_change_handling".to_string(),
                    serde_json::json!("Absolute"),
                );
                let result = FrameChangeHandling::try_from_serde_map(&map).unwrap();
                assert_eq!(result, FrameChangeHandling::Absolute);

                map.insert(
                    "frame_change_handling".to_string(),
                    serde_json::json!("Incremental"),
                );
                let result = FrameChangeHandling::try_from_serde_map(&map).unwrap();
                assert_eq!(result, FrameChangeHandling::Incremental);
            }

            #[test]
            fn test_frame_change_handling_try_from_serde_map_missing() {
                let map = serde_json::Map::new();
                let result = FrameChangeHandling::try_from_serde_map(&map);
                assert!(result.is_err());
            }
        }

        mod test_percentage_neuron_positioning {
            use super::*;

            #[test]
            fn test_percentage_neuron_positioning_variants() {
                let linear = PercentageNeuronPositioning::Linear;
                let fractional = PercentageNeuronPositioning::Fractional;

                assert_ne!(linear, fractional);
            }

            #[test]
            fn test_percentage_neuron_positioning_default() {
                let default = PercentageNeuronPositioning::default();
                assert_eq!(default, PercentageNeuronPositioning::Fractional);
            }

            #[test]
            fn test_percentage_neuron_positioning_display() {
                assert_eq!(format!("{}", PercentageNeuronPositioning::Linear), "Linear");
                assert_eq!(
                    format!("{}", PercentageNeuronPositioning::Fractional),
                    "Fractional"
                );
            }

            #[test]
            fn test_percentage_neuron_positioning_try_from_serde_map() {
                let mut map = serde_json::Map::new();
                map.insert(
                    "percentage_neuron_positioning".to_string(),
                    serde_json::json!("Linear"),
                );
                let result = PercentageNeuronPositioning::try_from_serde_map(&map).unwrap();
                assert_eq!(result, PercentageNeuronPositioning::Linear);

                map.insert(
                    "percentage_neuron_positioning".to_string(),
                    serde_json::json!("Fractional"),
                );
                let result = PercentageNeuronPositioning::try_from_serde_map(&map).unwrap();
                assert_eq!(result, PercentageNeuronPositioning::Fractional);
            }

            #[test]
            fn test_percentage_neuron_positioning_try_from_serde_map_missing() {
                let map = serde_json::Map::new();
                let result = PercentageNeuronPositioning::try_from_serde_map(&map);
                assert!(result.is_err());
            }
        }

        mod test_io_cortical_area_configuration_flag_variants {
            use super::*;

            #[test]
            fn test_percentage_variant() {
                let io_type = IOCorticalAreaConfigurationFlag::Percentage(
                    FrameChangeHandling::Absolute,
                    PercentageNeuronPositioning::Linear,
                );

                match io_type {
                    IOCorticalAreaConfigurationFlag::Percentage(_, _) => (),
                    _ => panic!("Expected Percentage variant"),
                }
            }

            #[test]
            fn test_signed_percentage_variant() {
                let io_type = IOCorticalAreaConfigurationFlag::SignedPercentage(
                    FrameChangeHandling::Incremental,
                    PercentageNeuronPositioning::Fractional,
                );

                match io_type {
                    IOCorticalAreaConfigurationFlag::SignedPercentage(_, _) => (),
                    _ => panic!("Expected SignedPercentage variant"),
                }
            }

            #[test]
            fn test_cartesian_plane_variant() {
                let io_type =
                    IOCorticalAreaConfigurationFlag::CartesianPlane(FrameChangeHandling::Absolute);

                match io_type {
                    IOCorticalAreaConfigurationFlag::CartesianPlane(_) => (),
                    _ => panic!("Expected CartesianPlane variant"),
                }
            }

            #[test]
            fn test_percentage_4d_variant() {
                let io_type = IOCorticalAreaConfigurationFlag::SignedPercentage4D(
                    FrameChangeHandling::Incremental,
                    PercentageNeuronPositioning::Fractional,
                );

                match io_type {
                    IOCorticalAreaConfigurationFlag::SignedPercentage4D(_, _) => (),
                    _ => panic!("Expected SignedPercentage4D variant"),
                }
            }

            #[test]
            fn test_boolean_variant() {
                let io_type = IOCorticalAreaConfigurationFlag::Boolean;
                match io_type {
                    IOCorticalAreaConfigurationFlag::Boolean => (),
                    _ => panic!("Expected Boolean variant"),
                }
            }

            #[test]
            fn test_percentage_2d_variant() {
                let io_type = IOCorticalAreaConfigurationFlag::Percentage2D(
                    FrameChangeHandling::Absolute,
                    PercentageNeuronPositioning::Linear,
                );
                match io_type {
                    IOCorticalAreaConfigurationFlag::Percentage2D(_, _) => (),
                    _ => panic!("Expected Percentage2D variant"),
                }
            }

            #[test]
            fn test_percentage_3d_variant() {
                let io_type = IOCorticalAreaConfigurationFlag::Percentage3D(
                    FrameChangeHandling::Absolute,
                    PercentageNeuronPositioning::Linear,
                );
                match io_type {
                    IOCorticalAreaConfigurationFlag::Percentage3D(_, _) => (),
                    _ => panic!("Expected Percentage3D variant"),
                }
            }

            #[test]
            fn test_signed_percentage_2d_variant() {
                let io_type = IOCorticalAreaConfigurationFlag::SignedPercentage2D(
                    FrameChangeHandling::Absolute,
                    PercentageNeuronPositioning::Fractional,
                );
                match io_type {
                    IOCorticalAreaConfigurationFlag::SignedPercentage2D(_, _) => (),
                    _ => panic!("Expected SignedPercentage2D variant"),
                }
            }

            #[test]
            fn test_misc_variant() {
                let io_type =
                    IOCorticalAreaConfigurationFlag::Misc(FrameChangeHandling::Incremental);
                match io_type {
                    IOCorticalAreaConfigurationFlag::Misc(_) => (),
                    _ => panic!("Expected Misc variant"),
                }
            }
        }

        mod test_data_type_configuration_flag {
            use super::*;

            #[test]
            fn test_to_configuration_flag_percentage() {
                let io_type = IOCorticalAreaConfigurationFlag::Percentage(
                    FrameChangeHandling::Incremental,
                    PercentageNeuronPositioning::Linear,
                );

                let flag = io_type.to_data_type_configuration_flag();
                assert_ne!(flag, 0);
            }

            #[test]
            fn test_configuration_flag_roundtrip_percentage() {
                let original = IOCorticalAreaConfigurationFlag::Percentage(
                    FrameChangeHandling::Absolute,
                    PercentageNeuronPositioning::Linear,
                );

                let flag = original.to_data_type_configuration_flag();
                let recovered =
                    IOCorticalAreaConfigurationFlag::try_from_data_type_configuration_flag(flag)
                        .unwrap();

                assert_eq!(original, recovered);
            }

            #[test]
            fn test_configuration_flag_roundtrip_cartesian_plane() {
                let original = IOCorticalAreaConfigurationFlag::CartesianPlane(
                    FrameChangeHandling::Incremental,
                );

                let flag = original.to_data_type_configuration_flag();
                let recovered =
                    IOCorticalAreaConfigurationFlag::try_from_data_type_configuration_flag(flag)
                        .unwrap();

                assert_eq!(original, recovered);
            }

            #[test]
            fn test_different_types_produce_different_flags() {
                let type1 = IOCorticalAreaConfigurationFlag::Percentage(
                    FrameChangeHandling::Absolute,
                    PercentageNeuronPositioning::Linear,
                );

                let type2 = IOCorticalAreaConfigurationFlag::SignedPercentage(
                    FrameChangeHandling::Absolute,
                    PercentageNeuronPositioning::Linear,
                );

                let flag1 = type1.to_data_type_configuration_flag();
                let flag2 = type2.to_data_type_configuration_flag();

                assert_ne!(flag1, flag2);
            }

            #[test]
            fn test_configuration_flag_roundtrip_boolean() {
                let original = IOCorticalAreaConfigurationFlag::Boolean;
                let flag = original.to_data_type_configuration_flag();
                let recovered =
                    IOCorticalAreaConfigurationFlag::try_from_data_type_configuration_flag(flag)
                        .unwrap();
                assert_eq!(original, recovered);
            }

            #[test]
            fn test_configuration_flag_roundtrip_misc() {
                let original = IOCorticalAreaConfigurationFlag::Misc(FrameChangeHandling::Absolute);
                let flag = original.to_data_type_configuration_flag();
                let recovered =
                    IOCorticalAreaConfigurationFlag::try_from_data_type_configuration_flag(flag)
                        .unwrap();
                assert_eq!(original, recovered);
            }

            #[test]
            fn test_configuration_flag_roundtrip_all_variants() {
                let variants = [
                    IOCorticalAreaConfigurationFlag::Boolean,
                    IOCorticalAreaConfigurationFlag::Percentage(
                        FrameChangeHandling::Absolute,
                        PercentageNeuronPositioning::Linear,
                    ),
                    IOCorticalAreaConfigurationFlag::Percentage2D(
                        FrameChangeHandling::Incremental,
                        PercentageNeuronPositioning::Fractional,
                    ),
                    IOCorticalAreaConfigurationFlag::Percentage3D(
                        FrameChangeHandling::Absolute,
                        PercentageNeuronPositioning::Fractional,
                    ),
                    IOCorticalAreaConfigurationFlag::Percentage4D(
                        FrameChangeHandling::Incremental,
                        PercentageNeuronPositioning::Linear,
                    ),
                    IOCorticalAreaConfigurationFlag::SignedPercentage(
                        FrameChangeHandling::Absolute,
                        PercentageNeuronPositioning::Linear,
                    ),
                    IOCorticalAreaConfigurationFlag::SignedPercentage2D(
                        FrameChangeHandling::Incremental,
                        PercentageNeuronPositioning::Fractional,
                    ),
                    IOCorticalAreaConfigurationFlag::SignedPercentage3D(
                        FrameChangeHandling::Absolute,
                        PercentageNeuronPositioning::Fractional,
                    ),
                    IOCorticalAreaConfigurationFlag::SignedPercentage4D(
                        FrameChangeHandling::Incremental,
                        PercentageNeuronPositioning::Linear,
                    ),
                    IOCorticalAreaConfigurationFlag::CartesianPlane(FrameChangeHandling::Absolute),
                    IOCorticalAreaConfigurationFlag::Misc(FrameChangeHandling::Incremental),
                ];

                for original in variants {
                    let flag = original.to_data_type_configuration_flag();
                    let recovered =
                        IOCorticalAreaConfigurationFlag::try_from_data_type_configuration_flag(
                            flag,
                        )
                        .unwrap();
                    assert_eq!(original, recovered, "Roundtrip failed for {:?}", original);
                }
            }

            #[test]
            fn test_configuration_flag_invalid_variant() {
                // Variant 255 is invalid
                let invalid_flag: u16 = 255;
                let result = IOCorticalAreaConfigurationFlag::try_from_data_type_configuration_flag(
                    invalid_flag,
                );
                assert!(result.is_err());
            }

            #[test]
            fn test_from_trait_implementations() {
                let io_type = IOCorticalAreaConfigurationFlag::Percentage(
                    FrameChangeHandling::Absolute,
                    PercentageNeuronPositioning::Linear,
                );

                // Test From<&IOCorticalAreaConfigurationFlag>
                let flag_from_ref: u16 = (&io_type).into();
                assert_eq!(flag_from_ref, io_type.to_data_type_configuration_flag());

                // Test From<IOCorticalAreaConfigurationFlag>
                let flag_from_owned: u16 = io_type.into();
                assert_eq!(flag_from_owned, flag_from_ref);
            }

            #[test]
            fn test_try_from_trait_implementation() {
                let original =
                    IOCorticalAreaConfigurationFlag::CartesianPlane(FrameChangeHandling::Absolute);
                let flag = original.to_data_type_configuration_flag();

                let recovered: IOCorticalAreaConfigurationFlag = flag.try_into().unwrap();
                assert_eq!(original, recovered);
            }
        }

        mod test_as_io_cortical_id {
            use super::*;

            #[test]
            fn test_as_io_cortical_id_creates_valid_id() {
                let io_type = IOCorticalAreaConfigurationFlag::Percentage(
                    FrameChangeHandling::Absolute,
                    PercentageNeuronPositioning::Linear,
                );

                let unit_id = *b"tst";
                let unit_index = CorticalSubUnitIndex::from(0u8);
                let group_index = CorticalUnitIndex::from(5u16);

                let cortical_id = io_type.as_io_cortical_id(true, unit_id, group_index, unit_index);

                let bytes = cortical_id.as_bytes();
                assert_eq!(bytes[0], b'i');
            }

            #[test]
            fn test_as_io_cortical_id_input_vs_output() {
                let io_type = IOCorticalAreaConfigurationFlag::Percentage(
                    FrameChangeHandling::Absolute,
                    PercentageNeuronPositioning::Linear,
                );

                let unit_id = *b"tst";
                let unit_index = CorticalSubUnitIndex::from(0u8);
                let group_index = CorticalUnitIndex::from(0u16);

                let input_id = io_type.as_io_cortical_id(true, unit_id, group_index, unit_index);
                let output_id = io_type.as_io_cortical_id(false, unit_id, group_index, unit_index);

                assert_ne!(input_id, output_id);

                let input_bytes = input_id.as_bytes();
                let output_bytes = output_id.as_bytes();

                assert_eq!(input_bytes[0], b'i');
                assert_eq!(output_bytes[0], b'o');
            }

            #[test]
            fn test_as_io_cortical_id_preserves_unit_identifier() {
                let io_type = IOCorticalAreaConfigurationFlag::Boolean;
                let unit_id = *b"abc";
                let cortical_id = io_type.as_io_cortical_id(
                    true,
                    unit_id,
                    CorticalUnitIndex::from(0u16),
                    CorticalSubUnitIndex::from(0u8),
                );

                let bytes = cortical_id.as_bytes();
                assert_eq!(&bytes[1..4], b"abc");
            }

            #[test]
            fn test_as_io_cortical_id_encodes_indices() {
                let io_type = IOCorticalAreaConfigurationFlag::Boolean;
                let unit_index = CorticalUnitIndex::from(5u16);
                let sub_unit_index = CorticalSubUnitIndex::from(3u8);

                let cortical_id =
                    io_type.as_io_cortical_id(true, *b"tst", unit_index, sub_unit_index);

                let bytes = cortical_id.as_bytes();
                assert_eq!(cortical_id.io_cortical_unit_index(), unit_index);
                assert_eq!(cortical_id.io_cortical_sub_unit_index(), sub_unit_index);
                // Bytes 6-7 are little-endian CorticalUnitIndex; subunit lives in flag bits 4-7.
                assert_eq!(u16::from_le_bytes([bytes[6], bytes[7]]), 5u16);
            }

            #[test]
            fn test_as_io_cortical_id_encodes_unit_index_above_u8() {
                let io_type = IOCorticalAreaConfigurationFlag::Boolean;
                let unit_index = CorticalUnitIndex::from(416u16);
                let sub_unit_index = CorticalSubUnitIndex::from(2u8);

                let cortical_id =
                    io_type.as_io_cortical_id(true, *b"tst", unit_index, sub_unit_index);

                assert_eq!(cortical_id.io_cortical_unit_index(), unit_index);
                assert_eq!(cortical_id.io_cortical_sub_unit_index(), sub_unit_index);
            }

            #[test]
            fn test_as_io_cortical_id_encodes_segmented_vision_subunit_eight() {
                let io_type =
                    IOCorticalAreaConfigurationFlag::CartesianPlane(FrameChangeHandling::Absolute);
                let unit_index = CorticalUnitIndex::from(10u16);
                let sub_unit_index = CorticalSubUnitIndex::from(8u8);

                let cortical_id =
                    io_type.as_io_cortical_id(true, *b"svi", unit_index, sub_unit_index);

                assert_eq!(cortical_id.io_cortical_unit_index(), unit_index);
                assert_eq!(cortical_id.io_cortical_sub_unit_index(), sub_unit_index);
            }
        }

        mod test_io_cortical_area_configuration_flag_display {
            use super::*;

            #[test]
            fn test_boolean_display() {
                let io_type = IOCorticalAreaConfigurationFlag::Boolean;
                assert_eq!(format!("{}", io_type), "Boolean()");
            }

            #[test]
            fn test_percentage_display() {
                let io_type = IOCorticalAreaConfigurationFlag::Percentage(
                    FrameChangeHandling::Absolute,
                    PercentageNeuronPositioning::Linear,
                );
                let display = format!("{}", io_type);
                assert!(display.contains("Percentage"));
                assert!(display.contains("Absolute"));
                assert!(display.contains("Linear"));
            }

            #[test]
            fn test_cartesian_plane_display() {
                let io_type = IOCorticalAreaConfigurationFlag::CartesianPlane(
                    FrameChangeHandling::Incremental,
                );
                let display = format!("{}", io_type);
                assert!(display.contains("CartesianPlane"));
                assert!(display.contains("Incremental"));
            }

            #[test]
            fn test_misc_display() {
                let io_type = IOCorticalAreaConfigurationFlag::Misc(FrameChangeHandling::Absolute);
                let display = format!("{}", io_type);
                assert!(display.contains("Misc"));
                assert!(display.contains("Absolute"));
            }

            #[test]
            fn test_all_percentage_variants_display() {
                let variants = [
                    (
                        "Percentage2D",
                        IOCorticalAreaConfigurationFlag::Percentage2D(
                            FrameChangeHandling::Absolute,
                            PercentageNeuronPositioning::Linear,
                        ),
                    ),
                    (
                        "Percentage3D",
                        IOCorticalAreaConfigurationFlag::Percentage3D(
                            FrameChangeHandling::Incremental,
                            PercentageNeuronPositioning::Fractional,
                        ),
                    ),
                    (
                        "Percentage4D",
                        IOCorticalAreaConfigurationFlag::Percentage4D(
                            FrameChangeHandling::Absolute,
                            PercentageNeuronPositioning::Linear,
                        ),
                    ),
                    (
                        "SignedPercentage",
                        IOCorticalAreaConfigurationFlag::SignedPercentage(
                            FrameChangeHandling::Incremental,
                            PercentageNeuronPositioning::Fractional,
                        ),
                    ),
                    (
                        "SignedPercentage2D",
                        IOCorticalAreaConfigurationFlag::SignedPercentage2D(
                            FrameChangeHandling::Absolute,
                            PercentageNeuronPositioning::Linear,
                        ),
                    ),
                    (
                        "SignedPercentage3D",
                        IOCorticalAreaConfigurationFlag::SignedPercentage3D(
                            FrameChangeHandling::Incremental,
                            PercentageNeuronPositioning::Fractional,
                        ),
                    ),
                    (
                        "SignedPercentage4D",
                        IOCorticalAreaConfigurationFlag::SignedPercentage4D(
                            FrameChangeHandling::Absolute,
                            PercentageNeuronPositioning::Linear,
                        ),
                    ),
                ];

                for (expected_name, variant) in variants {
                    let display = format!("{}", variant);
                    assert!(
                        display.contains(expected_name),
                        "Expected '{}' in display '{}' for {:?}",
                        expected_name,
                        display,
                        variant
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod test_descriptors {
    use feagi_structures::genomic::descriptors::GenomeCoordinate;

    #[test]
    fn test_genome_coordinate_creation() {
        let coord = GenomeCoordinate::new(-10, 0, 20);
        assert_eq!(coord.x, -10);
        assert_eq!(coord.y, 0);
        assert_eq!(coord.z, 20);
    }

    #[test]
    fn test_genome_coordinate_negative_values() {
        let coord = GenomeCoordinate::new(-100, -200, -300);
        assert_eq!(coord.x, -100);
        assert_eq!(coord.y, -200);
        assert_eq!(coord.z, -300);
    }

    #[test]
    fn test_genome_coordinate_extreme_values() {
        let coord = GenomeCoordinate::new(i32::MAX, i32::MIN, 0);
        assert_eq!(coord.x, i32::MAX);
        assert_eq!(coord.y, i32::MIN);
        assert_eq!(coord.z, 0);
    }
}

/// Tests for genomic/motor_cortical_unit.rs
#[cfg(test)]
mod test_motor_cortical_unit {
    use super::*;

    #[test]
    fn test_object_segmentation_cortical_id_and_default_topology() {
        let group = CorticalUnitIndex::from(0u16);
        let ids = MotorCorticalUnit::get_cortical_ids_array_for_object_segmentation_with_parameters(
            FrameChangeHandling::Absolute,
            group,
        );

        let bytes = ids[0].as_bytes();
        assert_eq!(bytes[0], b'o', "Expected OPU cortical id prefix 'o'");
        assert_eq!(
            &bytes[1..4],
            b"seg",
            "Expected subtype 'seg' for object segmentation"
        );

        // IOCorticalAreaDataFlag::Misc(Absolute) => variant=10 (0x0A), frame bit=0, positioning bit=0
        assert_eq!(
            bytes[4], 10,
            "Expected data type variant 10 (Misc) in low config byte"
        );
        assert_eq!(
            bytes[5], 0,
            "Expected Absolute frame handling in high config byte"
        );

        let topology = MotorCorticalUnit::ObjectSegmentation.get_unit_default_topology();
        let unit = topology
            .get(&0.into())
            .expect("Missing topology entry for area 0");
        assert_eq!(unit.channel_dimensions_default, [32, 32, 1]);
        assert_eq!(unit.channel_dimensions_max, [4096, 4096, 1]);
    }

    #[test]
    fn test_text_english_output_cortical_id_and_default_topology() {
        let group = CorticalUnitIndex::from(0u16);
        let ids = MotorCorticalUnit::get_cortical_ids_array_for_text_english_output_with_parameters(
            FrameChangeHandling::Absolute,
            group,
        );

        let bytes = ids[0].as_bytes();
        assert_eq!(bytes[0], b'o', "Expected OPU cortical id prefix 'o'");
        assert_eq!(
            &bytes[1..4],
            b"ten",
            "Expected subtype 'ten' for text encoding"
        );

        // IOCorticalAreaDataFlag::Misc(Absolute) => variant=10 (0x0A), frame bit=0, positioning bit=0
        assert_eq!(
            bytes[4], 10,
            "Expected data type variant 10 (Misc) in low config byte"
        );
        assert_eq!(
            bytes[5], 0,
            "Expected Absolute frame handling in high config byte"
        );

        let topology = MotorCorticalUnit::TextEnglishOutput.get_unit_default_topology();
        let unit = topology
            .get(&0.into())
            .expect("Missing topology entry for area 0");
        assert_eq!(unit.channel_dimensions_default, [1, 1, 16]);
        assert_eq!(unit.relative_position, [85, 0, -100]);
    }

    #[test]
    fn test_positional_servo_default_depths_are_20() {
        let topology = MotorCorticalUnit::PositionalServo.get_unit_default_topology();
        assert_eq!(topology.len(), 3);
        let absolute = topology
            .get(&0.into())
            .expect("Missing PositionalServo absolute sub-area topology");
        let incremental = topology
            .get(&1.into())
            .expect("Missing PositionalServo incremental sub-area topology");
        let speed = topology
            .get(&2.into())
            .expect("Missing PositionalServo speed sub-area topology");
        assert_eq!(absolute.channel_dimensions_default, [1, 1, 20]);
        assert_eq!(incremental.channel_dimensions_default, [2, 1, 20]);
        assert_eq!(speed.channel_dimensions_default, [1, 1, 20]);
    }

    /// Subunit bits live in the IO flag (bits 4-7). Decoding must mask them
    /// off before reading the variant, or PositionalServo incremental/speed IDs
    /// fail connectome validation with ``Invalid variant type!``.
    #[test]
    fn test_positional_servo_subunit_ids_decode_cortical_type() {
        let ids = MotorCorticalUnit::get_cortical_ids_array_for_positional_servo_with_parameters(
            FrameChangeHandling::Absolute,
            PercentageNeuronPositioning::Linear,
            CorticalUnitIndex::from(0u16),
        );
        assert_eq!(ids.len(), 3);
        for id in ids.iter() {
            id.as_cortical_type().unwrap_or_else(|error| {
                panic!(
                    "PositionalServo id {} must decode an IO variant: {}",
                    id.as_base_64(),
                    error
                )
            });
        }
        let speed = CorticalID::try_from_base_64("b3BzZSEAAAA=")
            .expect("live Positional Servo Speed wire id");
        assert_eq!(speed.as_base_64(), ids[2].as_base_64());
        assert_eq!(
            speed.io_cortical_sub_unit_index(),
            CorticalSubUnitIndex::from(2u8)
        );
        speed
            .as_cortical_type()
            .expect("b3BzZSEAAAA= must produce a runtime cortical type");
    }
}

/// Tests for genomic/sensory_cortical_unit.rs
#[cfg(test)]
mod test_sensory_cortical_unit {
    use super::*;

    #[test]
    fn test_servo_encoder_default_depth_is_20() {
        let topology = SensoryCorticalUnit::Servo.get_unit_default_topology();
        let unit = topology
            .get(&0.into())
            .expect("Missing Servo encoder topology");
        assert_eq!(unit.channel_dimensions_default, [1, 1, 20]);
    }

    #[test]
    fn test_force_unit_id_name_and_data_type() {
        let unit = SensoryCorticalUnit::Force;
        assert_eq!(unit.get_cortical_id_unit_reference(), *b"frc");
        assert_eq!(unit.get_friendly_name(), "Force Sensor");
        assert_eq!(unit.get_accepted_wrapped_io_data_type(), "SignedPercentage");
        assert!(unit.get_default_sensory_hold_last_frame());
        let cortical_id = unit.get_default_cortical_id_for_group(CorticalUnitIndex::from(0u16));
        assert_eq!(
            SensoryCorticalUnit::try_from_cortical_id(&cortical_id),
            Some(SensoryCorticalUnit::Force)
        );
        let topology = unit.get_unit_default_topology();
        let area = topology.get(&0.into()).expect("Missing Force topology");
        assert_eq!(area.channel_dimensions_default, [1, 1, 20]);
    }

    mod test_basic_properties {
        use super::*;

        #[test]
        fn test_sensory_cortical_unit_display() {
            assert_eq!(
                format!("{}", SensoryCorticalUnit::Infrared),
                "Infrared Sensor"
            );
            assert_eq!(format!("{}", SensoryCorticalUnit::DepthMap), "Depth Map");
            assert_eq!(
                format!("{}", SensoryCorticalUnit::ObjectSegmentationInput),
                "Object Segmentation"
            );
            assert_eq!(
                format!("{}", SensoryCorticalUnit::SegmentedVision),
                "Segmented Vision"
            );
        }

        #[test]
        fn test_sensory_cortical_unit_snake_case_name() {
            assert_eq!(
                SensoryCorticalUnit::Infrared.get_snake_case_name(),
                "infrared"
            );
            assert_eq!(
                SensoryCorticalUnit::DepthMap.get_snake_case_name(),
                "depth_map"
            );
            assert_eq!(
                SensoryCorticalUnit::ObjectSegmentationInput.get_snake_case_name(),
                "object_segmentation_input"
            );
            assert_eq!(
                SensoryCorticalUnit::SegmentedVision.get_snake_case_name(),
                "segmented_vision"
            );
        }

        #[test]
        fn test_simple_vision_default_canvas_is_128_square() {
            let topology = SensoryCorticalUnit::Vision.get_unit_default_topology();
            let unit = topology
                .get(&0.into())
                .expect("Missing topology entry for Vision area 0");
            assert_eq!(unit.channel_dimensions_default, [128, 128, 3]);
        }

        #[test]
        fn test_visual_io_units_default_consecutive_fire_count_to_unlimited() {
            for unit in [
                SensoryCorticalUnit::Vision,
                SensoryCorticalUnit::SegmentedVision,
                SensoryCorticalUnit::DepthMap,
                SensoryCorticalUnit::ObjectSegmentationInput,
            ] {
                assert_eq!(
                    unit.get_default_consecutive_fire_count(),
                    Some(0),
                    "{unit:?}"
                );
            }
            for unit in [
                MotorCorticalUnit::SimpleVisionOutput,
                MotorCorticalUnit::ObjectSegmentation,
                MotorCorticalUnit::PoseEstimation,
            ] {
                assert_eq!(
                    unit.get_default_consecutive_fire_count(),
                    Some(0),
                    "{unit:?}"
                );
            }
            assert_eq!(
                SensoryCorticalUnit::Infrared.get_default_consecutive_fire_count(),
                None
            );
            assert_eq!(
                MotorCorticalUnit::RotaryMotor.get_default_consecutive_fire_count(),
                None
            );
        }

        #[test]
        fn test_every_io_unit_creation_default_is_mp_driven_psp_on() {
            for unit in SensoryCorticalUnit::list_all() {
                assert!(
                    unit.get_default_mp_driven_psp(),
                    "input unit {unit:?} should default MP-driven PSP on"
                );
            }
            for unit in MotorCorticalUnit::list_all() {
                assert!(
                    unit.get_default_mp_driven_psp(),
                    "output unit {unit:?} should default MP-driven PSP on"
                );
            }
        }

        #[test]
        fn test_miscellaneous_io_depth_is_adjustable() {
            let input_topology = SensoryCorticalUnit::MiscData.get_unit_default_topology();
            let input = input_topology
                .get(&0.into())
                .expect("Missing topology entry for Miscellaneous Input");
            let output_topology = MotorCorticalUnit::MiscData.get_unit_default_topology();
            let output = output_topology
                .get(&0.into())
                .expect("Missing topology entry for Miscellaneous Output");
            assert_eq!(input.channel_dimensions_min, [1, 1, 1]);
            assert_eq!(input.channel_dimensions_max, [1024, 1024, 1024]);
            assert_eq!(output.channel_dimensions_min, [1, 1, 1]);
            assert_eq!(output.channel_dimensions_max, [1024, 1024, 1024]);
        }

        #[test]
        fn test_depth_map_cortical_id_and_default_topology() {
            let group = CorticalUnitIndex::from(2u16);
            let ids = SensoryCorticalUnit::get_cortical_ids_array_for_depth_map_with_parameters(
                FrameChangeHandling::Absolute,
                group,
            );
            assert_eq!(ids.len(), 1);

            let bytes = ids[0].as_bytes();
            assert_eq!(bytes[0], b'i', "Expected IPU cortical id prefix 'i'");
            assert_eq!(&bytes[1..4], b"dpt", "Expected subtype 'dpt' for DepthMap");

            // IOCorticalAreaDataFlag::Misc(Absolute) => variant=10 (0x0A), frame bit=0
            assert_eq!(
                bytes[4], 10,
                "Expected data type variant 10 (Misc) in low config byte"
            );
            assert_eq!(
                bytes[5], 0,
                "Expected Absolute frame handling in high config byte"
            );

            let topology = SensoryCorticalUnit::DepthMap.get_unit_default_topology();
            let unit = topology
                .get(&0.into())
                .expect("Missing topology entry for DepthMap area 0");
            assert_eq!(unit.channel_dimensions_default, [64, 64, 1]);
            assert_eq!(unit.channel_dimensions_min, [1, 1, 1]);
            assert_eq!(unit.channel_dimensions_max, [4096, 4096, 1]);
            assert_eq!(
                SensoryCorticalUnit::DepthMap.get_default_firing_threshold(),
                Some(0.0001)
            );
            assert_eq!(
                SensoryCorticalUnit::DepthMap.get_default_firing_threshold_increment(),
                None
            );
        }

        #[test]
        fn test_object_segmentation_input_cortical_id_and_default_topology() {
            let group = CorticalUnitIndex::from(2u16);
            let ids = SensoryCorticalUnit::get_cortical_ids_array_for_object_segmentation_input_with_parameters(
                FrameChangeHandling::Absolute,
                group,
            );
            assert_eq!(ids.len(), 1);

            let bytes = ids[0].as_bytes();
            assert_eq!(bytes[0], b'i', "Expected IPU cortical ID prefix 'i'");
            assert_eq!(
                &bytes[1..4],
                b"seg",
                "Expected subtype 'seg' for Object Segmentation Input"
            );

            let topology = SensoryCorticalUnit::ObjectSegmentationInput.get_unit_default_topology();
            let unit = topology
                .get(&0.into())
                .expect("Missing topology entry for ObjectSegmentationInput area 0");
            assert_eq!(unit.channel_dimensions_default, [32, 32, 1]);
            assert_eq!(unit.channel_dimensions_min, [1, 1, 1]);
            assert_eq!(unit.channel_dimensions_max, [4096, 4096, 1]);
            assert_eq!(
                SensoryCorticalUnit::ObjectSegmentationInput.get_default_firing_threshold(),
                Some(0.0001)
            );
        }

        #[test]
        fn test_text_english_input_cortical_id_and_default_topology() {
            let group = CorticalUnitIndex::from(0u16);
            let ids =
                SensoryCorticalUnit::get_cortical_ids_array_for_text_english_input_with_parameters(
                    FrameChangeHandling::Absolute,
                    group,
                );

            let bytes = ids[0].as_bytes();
            assert_eq!(bytes[0], b'i', "Expected IPU cortical id prefix 'i'");
            assert_eq!(
                &bytes[1..4],
                b"ten",
                "Expected subtype 'ten' for text encoding"
            );

            // IOCorticalAreaDataFlag::Misc(Absolute) => variant=10 (0x0A), frame bit=0, positioning bit=0
            assert_eq!(
                bytes[4], 10,
                "Expected data type variant 10 (Misc) in low config byte"
            );
            assert_eq!(
                bytes[5], 0,
                "Expected Absolute frame handling in high config byte"
            );

            let topology = SensoryCorticalUnit::TextEnglishInput.get_unit_default_topology();
            let unit = topology
                .get(&0.into())
                .expect("Missing topology entry for area 0");
            assert_eq!(unit.channel_dimensions_default, [1, 1, 16]);
            assert_eq!(unit.relative_position, [70, 0, -100]);
        }
    }

    mod test_infrared {
        use super::*;

        #[test]
        fn test_infrared_cortical_area_types_array() {
            let frame_handling = FrameChangeHandling::Absolute;
            let positioning = PercentageNeuronPositioning::Linear;

            let types =
                SensoryCorticalUnit::get_cortical_area_types_array_for_infrared_with_parameters(
                    frame_handling,
                    positioning,
                );

            assert_eq!(types.len(), 1);
            match types[0] {
                CorticalAreaType::BrainInput(_) => (),
                _ => panic!("Expected BrainInput type"),
            }
        }

        #[test]
        fn test_infrared_cortical_ids_array() {
            let frame_handling = FrameChangeHandling::Absolute;
            let positioning = PercentageNeuronPositioning::Linear;
            let group = CorticalUnitIndex::from(5u16);

            let ids = SensoryCorticalUnit::get_cortical_ids_array_for_infrared_with_parameters(
                frame_handling,
                positioning,
                group,
            );

            assert_eq!(ids.len(), 1);

            let bytes = ids[0].as_bytes();
            assert_eq!(bytes[0], b'i', "Sensor ID should start with 'i'");
            assert_eq!(&bytes[1..4], b"inf", "Infrared ID should contain 'inf'");
        }
    }

    mod test_segmented_vision {
        use super::*;

        #[test]
        fn test_segmented_vision_cortical_area_types_array() {
            let frame_handling = FrameChangeHandling::Incremental;

            let types =
                SensoryCorticalUnit::get_cortical_area_types_array_for_segmented_vision_with_parameters(
                    frame_handling,
                );

            assert_eq!(types.len(), 9);

            for area_type in types.iter() {
                match area_type {
                    CorticalAreaType::BrainInput(_) => (),
                    _ => panic!("Expected BrainInput type"),
                }
            }
        }

        #[test]
        fn test_segmented_vision_cortical_ids_array() {
            let frame_handling = FrameChangeHandling::Incremental;
            let group = CorticalUnitIndex::from(3u16);

            let ids =
                SensoryCorticalUnit::get_cortical_ids_array_for_segmented_vision_with_parameters(
                    frame_handling,
                    group,
                );

            assert_eq!(ids.len(), 9);

            for (i, id) in ids.iter().enumerate() {
                let bytes = id.as_bytes();
                assert_eq!(bytes[0], b'i', "Sensor ID should start with 'i'");
                assert_eq!(
                    &bytes[1..4],
                    b"svi",
                    "Segmented vision ID should contain 'svi'"
                );

                // Check that IDs are unique
                for (j, other_id) in ids.iter().enumerate() {
                    if i != j {
                        assert_ne!(
                            id, other_id,
                            "IDs at index {} and {} should be different",
                            i, j
                        );
                    }
                }
            }
        }
    }

    mod test_parameter_variations {
        use super::*;

        #[test]
        fn test_different_frame_handling_produces_different_ids() {
            let positioning = PercentageNeuronPositioning::Linear;
            let group = CorticalUnitIndex::from(0u16);

            let absolute_ids =
                SensoryCorticalUnit::get_cortical_ids_array_for_infrared_with_parameters(
                    FrameChangeHandling::Absolute,
                    positioning,
                    group,
                );

            let incremental_ids =
                SensoryCorticalUnit::get_cortical_ids_array_for_infrared_with_parameters(
                    FrameChangeHandling::Incremental,
                    positioning,
                    group,
                );

            assert_ne!(
                absolute_ids[0], incremental_ids[0],
                "Different frame handling should produce different IDs"
            );
        }

        #[test]
        fn test_different_positioning_produces_different_ids() {
            let frame_handling = FrameChangeHandling::Absolute;
            let group = CorticalUnitIndex::from(0u16);

            let linear_ids =
                SensoryCorticalUnit::get_cortical_ids_array_for_infrared_with_parameters(
                    frame_handling,
                    PercentageNeuronPositioning::Linear,
                    group,
                );

            let fractional_ids =
                SensoryCorticalUnit::get_cortical_ids_array_for_infrared_with_parameters(
                    frame_handling,
                    PercentageNeuronPositioning::Fractional,
                    group,
                );

            assert_ne!(
                linear_ids[0], fractional_ids[0],
                "Different positioning should produce different IDs"
            );
        }

        #[test]
        fn test_different_groups_produce_different_ids() {
            let frame_handling = FrameChangeHandling::Absolute;
            let positioning = PercentageNeuronPositioning::Linear;

            let group0_ids =
                SensoryCorticalUnit::get_cortical_ids_array_for_infrared_with_parameters(
                    frame_handling,
                    positioning,
                    CorticalUnitIndex::from(0u16),
                );

            let group1_ids =
                SensoryCorticalUnit::get_cortical_ids_array_for_infrared_with_parameters(
                    frame_handling,
                    positioning,
                    CorticalUnitIndex::from(1u16),
                );

            assert_ne!(
                group0_ids[0], group1_ids[0],
                "Different groups should produce different IDs"
            );
        }

        #[test]
        fn test_sensory_unit_with_multiple_parameters() {
            let params = [
                (
                    FrameChangeHandling::Absolute,
                    PercentageNeuronPositioning::Linear,
                ),
                (
                    FrameChangeHandling::Absolute,
                    PercentageNeuronPositioning::Fractional,
                ),
                (
                    FrameChangeHandling::Incremental,
                    PercentageNeuronPositioning::Linear,
                ),
                (
                    FrameChangeHandling::Incremental,
                    PercentageNeuronPositioning::Fractional,
                ),
            ];

            let group = CorticalUnitIndex::from(0u16);
            let mut all_ids = Vec::new();

            for (frame, pos) in params.iter() {
                let ids = SensoryCorticalUnit::get_cortical_ids_array_for_infrared_with_parameters(
                    *frame, *pos, group,
                );
                all_ids.push(ids[0]);
            }

            // All IDs should be unique
            for (i, id1) in all_ids.iter().enumerate() {
                for (j, id2) in all_ids.iter().enumerate() {
                    if i != j {
                        assert_ne!(
                            id1, id2,
                            "IDs at positions {} and {} should be different",
                            i, j
                        );
                    }
                }
            }
        }
    }

    /// Tests for the IMU redesign: standalone Accelerometer / quaternion
    /// Gyroscope are replaced by `RawIMU` (3 sub-areas) and `SmartIMU` (1 sub-area).
    mod test_imu_units {
        use super::*;

        /// `RawIMU` MUST own exactly three sub-cortical-areas in the canonical
        /// order accelerometer (0), gyroscope (1), magnetometer (2). Any change
        /// here is an API break for connectors and BV alike.
        #[test]
        fn test_raw_imu_has_three_subunits_in_canonical_order() {
            assert_eq!(SensoryCorticalUnit::RawIMU.get_number_cortical_areas(), 3);

            let frame_handling = FrameChangeHandling::Absolute;
            let positioning = PercentageNeuronPositioning::Linear;
            let group = CorticalUnitIndex::from(0u16);

            let ids = SensoryCorticalUnit::get_cortical_ids_array_for_raw_i_m_u_with_parameters(
                frame_handling,
                positioning,
                group,
            );
            assert_eq!(ids.len(), 3);

            for id in ids.iter() {
                let bytes = id.as_bytes();
                assert_eq!(bytes[0], b'i', "RawIMU sub-area must be IPU (prefix 'i')");
                assert_eq!(
                    &bytes[1..4],
                    b"rim",
                    "RawIMU sub-area must carry subtype 'rim'"
                );
            }
            assert_eq!(
                ids[0].io_cortical_sub_unit_index(),
                CorticalSubUnitIndex::from(0u8),
                "Sub-area 0 must be accelerometer"
            );
            assert_eq!(
                ids[1].io_cortical_sub_unit_index(),
                CorticalSubUnitIndex::from(1u8),
                "Sub-area 1 must be gyroscope"
            );
            assert_eq!(
                ids[2].io_cortical_sub_unit_index(),
                CorticalSubUnitIndex::from(2u8),
                "Sub-area 2 must be magnetometer"
            );
        }

        /// Subunit bits live in the IO flag (bits 4-7). Decoding must mask them
        /// off before reading the variant, or Raw IMU gyro/magnetometer IDs
        /// fail connectome validation with ``Invalid variant type!``.
        #[test]
        fn test_raw_imu_subunit_ids_decode_cortical_type() {
            let ids = SensoryCorticalUnit::get_cortical_ids_array_for_raw_i_m_u_with_parameters(
                FrameChangeHandling::Absolute,
                PercentageNeuronPositioning::Linear,
                CorticalUnitIndex::from(2u16),
            );
            for id in ids.iter() {
                id.as_cortical_type().unwrap_or_else(|error| {
                    panic!(
                        "RawIMU id {} must decode an IO variant: {}",
                        id.as_base_64(),
                        error
                    )
                });
            }
            let magnetometer = CorticalID::try_from_base_64("aXJpbScAAgA=")
                .expect("Abdomen Raw IMU magnetometer wire id");
            assert_eq!(magnetometer.as_base_64(), ids[2].as_base_64());
            magnetometer
                .as_cortical_type()
                .expect("aXJpbScAAgA= must produce a runtime cortical type");
        }

        /// Each `RawIMU` sub-area is a 3x1x10 signed-percentage volume (3 axes,
        /// height 1, default depth 10). The connector and BV both consume this
        /// shape; deviations break sensory ingestion silently.
        #[test]
        fn test_raw_imu_subunit_dimensions_are_6x1x10() {
            // The signed 3D encoder streams plus/minus per axis: 6 columns per site.
            let topology = SensoryCorticalUnit::RawIMU.get_unit_default_topology();
            assert_eq!(topology.len(), 3);
            for sub_idx in 0..3u8 {
                let unit = topology
                    .get(&sub_idx.into())
                    .unwrap_or_else(|| panic!("Missing topology for RawIMU sub-area {}", sub_idx));
                assert_eq!(
                    unit.channel_dimensions_default,
                    [6, 1, 10],
                    "RawIMU sub-area {} must have default dims [6,1,10]",
                    sub_idx
                );
                assert_eq!(unit.channel_dimensions_min, [6, 1, 1]);
                assert_eq!(unit.channel_dimensions_max, [6, 1, 1024]);
            }
        }

        /// The three `RawIMU` sub-areas must occupy distinct positions so they
        /// are visualizable as separate cortical areas in BV.
        #[test]
        fn test_raw_imu_subunits_have_distinct_positions() {
            let topology = SensoryCorticalUnit::RawIMU.get_unit_default_topology();
            let mut positions: Vec<[i32; 3]> = (0..3u8)
                .map(|i| {
                    topology
                        .get(&i.into())
                        .expect("Missing RawIMU sub-area")
                        .relative_position
                })
                .collect();
            positions.sort();
            positions.dedup();
            assert_eq!(positions.len(), 3, "RawIMU sub-area positions must differ");
        }

        /// `SmartIMU` is a single-area unit holding a quaternion (4-axis signed
        /// percentage) for orientation; default volume 4x1x10.
        #[test]
        fn test_smart_imu_is_single_quaternion_subunit() {
            assert_eq!(SensoryCorticalUnit::SmartIMU.get_number_cortical_areas(), 1);

            let frame_handling = FrameChangeHandling::Absolute;
            let positioning = PercentageNeuronPositioning::Linear;
            let group = CorticalUnitIndex::from(0u16);

            let ids = SensoryCorticalUnit::get_cortical_ids_array_for_smart_i_m_u_with_parameters(
                frame_handling,
                positioning,
                group,
            );
            assert_eq!(ids.len(), 1);
            let bytes = ids[0].as_bytes();
            assert_eq!(&bytes[1..4], b"sim", "SmartIMU subtype must be 'sim'");

            let topology = SensoryCorticalUnit::SmartIMU.get_unit_default_topology();
            let unit = topology
                .get(&0.into())
                .expect("Missing SmartIMU sub-area topology");
            // The signed 4D encoder streams plus/minus per quaternion component.
            assert_eq!(unit.channel_dimensions_default, [8, 1, 10]);
        }

        /// Snake-case names must be stable; SDK auto-generation and genome
        /// migration rely on them.
        #[test]
        fn test_imu_snake_case_names() {
            assert_eq!(
                SensoryCorticalUnit::RawIMU.get_snake_case_name(),
                "raw_i_m_u"
            );
            assert_eq!(
                SensoryCorticalUnit::SmartIMU.get_snake_case_name(),
                "smart_i_m_u"
            );
        }

        /// Legacy single-area `acc` / `gyq` cortical IDs must NOT resolve to a
        /// supported sensory unit anymore; the migrator relies on this to
        /// trigger the silent-drop policy for deprecated IPUs.
        #[test]
        fn test_legacy_acc_and_gyq_subtypes_are_not_resolvable() {
            assert!(
                SensoryCorticalUnit::try_from_legacy_subtype("acc").is_none(),
                "Legacy 'acc' must no longer resolve to a SensoryCorticalUnit"
            );
            assert!(
                SensoryCorticalUnit::try_from_legacy_subtype("gyq").is_none(),
                "Legacy 'gyq' must no longer resolve to a SensoryCorticalUnit"
            );
        }
    }

    /// Tests for the `CartesianPosition` sensory unit: an absolute 3D position
    /// (x/y/z) IPU, sensor-side counterpart of the `SpatialPointer` OPU's
    /// Absolute mode. Normalized per-axis unsigned percentage in `[0, 1]`.
    mod test_cartesian_position_unit {
        use super::*;

        /// `CartesianPosition` MUST be a single-sub-area unit carrying subtype
        /// `cpo`, unlike the multi-sub-area `RawIMU`.
        #[test]
        fn test_cartesian_position_is_single_subunit_with_cpo_subtype() {
            assert_eq!(
                SensoryCorticalUnit::CartesianPosition.get_number_cortical_areas(),
                1
            );

            let frame_handling = FrameChangeHandling::Absolute;
            let positioning = PercentageNeuronPositioning::Linear;
            let group = CorticalUnitIndex::from(0u16);

            let ids =
                SensoryCorticalUnit::get_cortical_ids_array_for_cartesian_position_with_parameters(
                    frame_handling,
                    positioning,
                    group,
                );
            assert_eq!(ids.len(), 1);
            let bytes = ids[0].as_bytes();
            assert_eq!(bytes[0], b'i', "CartesianPosition must be an IPU");
            assert_eq!(
                &bytes[1..4],
                b"cpo",
                "CartesianPosition subtype must be 'cpo'"
            );
        }

        /// Default volume is 3x1x100 (one x-slot per axis, unsigned - no
        /// positive/negative doubling), matching the SpatialPointer OPU
        /// depth default and the unsigned `Percentage3D` encoder contract.
        #[test]
        fn test_cartesian_position_default_dims_are_3x1x100() {
            let topology = SensoryCorticalUnit::CartesianPosition.get_unit_default_topology();
            assert_eq!(topology.len(), 1);
            let unit = topology
                .get(&0.into())
                .expect("Missing CartesianPosition sub-area topology");
            assert_eq!(unit.channel_dimensions_default, [3, 1, 100]);
            assert_eq!(unit.channel_dimensions_min, [3, 1, 1]);
            assert_eq!(unit.channel_dimensions_max, [3, 1, 1024]);
            assert_eq!(unit.relative_position, [115, 0, -10]);
        }

        /// `CartesianPosition` only supports Absolute frame-change handling -
        /// it represents a position, not a motion delta. `SpatialPointer`
        /// (the OPU analog) is the type to use for Incremental motion.
        #[test]
        fn test_cartesian_position_only_allows_absolute_frame_handling() {
            let allowed = SensoryCorticalUnit::CartesianPosition
                .get_allowed_frame_change_handling()
                .expect("CartesianPosition must restrict allowed frame-change handling");
            assert_eq!(allowed, &[FrameChangeHandling::Absolute]);
        }

        /// The declared IO configuration flag must be unsigned `Percentage3D`
        /// (not `SignedPercentage3D`), matching the Absolute-only, `[0, 1]`
        /// per-axis contract.
        #[test]
        fn test_cartesian_position_uses_unsigned_percentage_3d_flag() {
            let frame_handling = FrameChangeHandling::Absolute;
            let positioning = PercentageNeuronPositioning::Linear;
            let group = CorticalUnitIndex::from(0u16);
            let id =
                SensoryCorticalUnit::get_cortical_ids_array_for_cartesian_position_with_parameters(
                    frame_handling,
                    positioning,
                    group,
                )[0];
            let flag = id
                .extract_io_data_flag()
                .expect("CartesianPosition cortical ID must decode a valid IO flag");
            assert!(
                matches!(
                    flag,
                    IOCorticalAreaConfigurationFlag::Percentage3D(FrameChangeHandling::Absolute, _)
                ),
                "Expected unsigned Percentage3D(Absolute, _), got {:?}",
                flag
            );
        }

        /// Snake-case name must be stable; SDK auto-generation relies on it.
        #[test]
        fn test_cartesian_position_snake_case_name() {
            assert_eq!(
                SensoryCorticalUnit::CartesianPosition.get_snake_case_name(),
                "cartesian_position"
            );
        }
    }

    /// Tests for the `SpatialPointer` motor unit: OPU counterpart of `CartesianPosition`.
    mod test_spatial_pointer_unit {
        use super::*;

        #[test]
        fn test_spatial_pointer_is_single_subunit_with_ptr_subtype() {
            assert_eq!(
                MotorCorticalUnit::SpatialPointer.get_number_cortical_areas(),
                1
            );

            let ids = MotorCorticalUnit::get_cortical_ids_array_for_spatial_pointer_with_parameters(
                FrameChangeHandling::Absolute,
                PercentageNeuronPositioning::Linear,
                CorticalUnitIndex::from(0u16),
            );
            assert_eq!(ids.len(), 1);
            let bytes = ids[0].as_bytes();
            assert_eq!(bytes[0], b'o', "SpatialPointer must be an OPU");
            assert_eq!(&bytes[1..4], b"ptr", "SpatialPointer subtype must be 'ptr'");
        }

        #[test]
        fn test_spatial_pointer_default_dims_are_3x1x10() {
            let topology = MotorCorticalUnit::SpatialPointer.get_unit_default_topology();
            assert_eq!(topology.len(), 1);
            let unit = topology
                .get(&0.into())
                .expect("Missing SpatialPointer sub-area topology");
            assert_eq!(unit.channel_dimensions_default, [3, 1, 10]);
            assert_eq!(unit.channel_dimensions_min, [1, 1, 1]);
            assert_eq!(unit.channel_dimensions_max, [6, 1, 1024]);
            assert_eq!(unit.relative_position, [130, 0, -10]);
        }

        #[test]
        fn test_spatial_pointer_allows_absolute_and_incremental() {
            let allowed = MotorCorticalUnit::SpatialPointer
                .get_allowed_frame_change_handling()
                .expect("SpatialPointer must declare allowed frame-change handling");
            assert!(allowed.contains(&FrameChangeHandling::Absolute));
            assert!(allowed.contains(&FrameChangeHandling::Incremental));
        }

        #[test]
        fn test_spatial_pointer_snake_case_name() {
            assert_eq!(
                MotorCorticalUnit::SpatialPointer.get_snake_case_name(),
                "spatial_pointer"
            );
        }
    }

    /// Tests for the `Muscle` motor unit: one absolute-only percentage area.
    mod test_muscle_unit {
        use super::*;

        #[test]
        fn test_muscle_id_and_template() {
            let id = MotorCorticalUnit::get_cortical_ids_array_for_muscle_with_parameters(
                FrameChangeHandling::Absolute,
                PercentageNeuronPositioning::Linear,
                CorticalUnitIndex::from(0u16),
            )[0];
            let bytes = id.as_bytes();
            assert_eq!(bytes[0], b'o', "Muscle must be an OPU");
            assert_eq!(&bytes[1..4], b"mus");
            let from_b64 = CorticalID::try_from_base_64(&id.as_base_64()).unwrap();
            assert_eq!(from_b64, id);
            assert_eq!(MotorCorticalUnit::Muscle.get_number_cortical_areas(), 1);
            assert_eq!(
                MotorCorticalUnit::Muscle.get_friendly_name(),
                "Muscle Activation"
            );
            assert_eq!(MotorCorticalUnit::Muscle.get_snake_case_name(), "muscle");
            assert_eq!(
                MotorCorticalUnit::try_from_legacy_subtype("mus"),
                Some(
                    MotorCorticalUnit::Muscle
                        .get_default_cortical_id_for_group(CorticalUnitIndex::from(0u16))
                )
            );
            let topology = MotorCorticalUnit::Muscle.get_unit_default_topology();
            assert_eq!(topology.len(), 1);
            let area = topology.get(&0.into()).expect("Missing Muscle topology");
            assert_eq!(area.channel_dimensions_default, [1, 1, 20]);
            assert_eq!(area.channel_dimensions_max, [1, 1, 1024]);
        }
    }

    /// Tests for the `MidiOutput` motor unit: Notes and Expression areas.
    mod test_midi_output_unit {
        use super::*;

        fn ids() -> [CorticalID; 2] {
            MotorCorticalUnit::get_cortical_ids_array_for_midi_output_with_parameters(
                FrameChangeHandling::Absolute,
                PercentageNeuronPositioning::Linear,
                CorticalUnitIndex::from(0u16),
            )
        }

        #[test]
        fn test_midi_output_subtype_code_round_trips() {
            for (i, id) in ids().iter().enumerate() {
                let bytes = id.as_bytes();
                assert_eq!(bytes[0], b'o', "MidiOutput must be an OPU");
                assert_eq!(&bytes[1..4], b"mid", "MidiOutput subtype must be 'mid'");
                assert_eq!(*id.io_cortical_sub_unit_index(), i as u8);
                let from_b64 = CorticalID::try_from_base_64(&id.as_base_64()).unwrap();
                assert_eq!(&from_b64, id);
                let from_bytes = CorticalID::try_from_bytes(bytes).unwrap();
                assert_eq!(&from_bytes, id);
            }
            assert_ne!(ids()[0], ids()[1]);
            assert_eq!(
                MotorCorticalUnit::MidiOutput.get_cortical_id_unit_reference(),
                *b"mid"
            );
            assert_eq!(
                MotorCorticalUnit::try_from_legacy_subtype("mid"),
                Some(
                    MotorCorticalUnit::MidiOutput
                        .get_default_cortical_id_for_group(CorticalUnitIndex::from(0u16))
                )
            );
        }

        #[test]
        fn test_midi_output_declares_two_named_areas() {
            assert_eq!(MotorCorticalUnit::MidiOutput.get_number_cortical_areas(), 2);
            assert_eq!(
                MotorCorticalUnit::MidiOutput.get_sub_unit_display_names(),
                Some(&["Notes", "Expression"][..])
            );
            assert_eq!(
                MotorCorticalUnit::MidiOutput.get_friendly_name(),
                "MIDI Output"
            );
            assert_eq!(
                MotorCorticalUnit::MidiOutput.get_snake_case_name(),
                "midi_output"
            );
        }

        #[test]
        fn test_midi_output_default_and_maximum_dims() {
            let topology = MotorCorticalUnit::MidiOutput.get_unit_default_topology();
            assert_eq!(topology.len(), 2);
            let notes = topology.get(&0.into()).expect("Missing Notes topology");
            assert_eq!(notes.channel_dimensions_default, [128, 1, 1]);
            assert_eq!(notes.channel_dimensions_max, [128, 1, 1]);
            let expression = topology
                .get(&1.into())
                .expect("Missing Expression topology");
            assert_eq!(expression.channel_dimensions_default, [5, 1, 10]);
            assert_eq!(expression.channel_dimensions_max, [5, 1, 1024]);
        }
    }

    /// Tests for the `MidiInput` sensor unit: Notes and Expression areas, the
    /// sensor-side mirror of `MidiOutput`.
    mod test_midi_input_unit {
        use super::*;

        fn ids() -> [CorticalID; 2] {
            SensoryCorticalUnit::get_cortical_ids_array_for_midi_input_with_parameters(
                FrameChangeHandling::Absolute,
                PercentageNeuronPositioning::Linear,
                CorticalUnitIndex::from(0u16),
            )
        }

        #[test]
        fn test_midi_input_is_an_ipu_with_mid_subtype() {
            for (i, id) in ids().iter().enumerate() {
                let bytes = id.as_bytes();
                assert_eq!(bytes[0], b'i', "MidiInput must be an IPU");
                assert_eq!(&bytes[1..4], b"mid", "MidiInput subtype must be 'mid'");
                assert_eq!(*id.io_cortical_sub_unit_index(), i as u8);
                let from_b64 = CorticalID::try_from_base_64(&id.as_base_64()).unwrap();
                assert_eq!(&from_b64, id);
                assert_eq!(
                    SensoryCorticalUnit::try_from_cortical_id(id),
                    Some(SensoryCorticalUnit::MidiInput)
                );
            }
            assert_ne!(ids()[0], ids()[1]);
        }

        #[test]
        fn test_midi_input_declares_two_areas_and_names() {
            assert_eq!(
                SensoryCorticalUnit::MidiInput.get_number_cortical_areas(),
                2
            );
            assert_eq!(
                SensoryCorticalUnit::MidiInput.get_friendly_name(),
                "MIDI Input"
            );
            assert_eq!(
                SensoryCorticalUnit::MidiInput.get_snake_case_name(),
                "midi_input"
            );
        }

        #[test]
        fn test_midi_input_area_titles_match_midi_output_format() {
            let input = SensoryCorticalUnit::MidiInput;
            assert_eq!(
                input.get_sub_unit_display_names(),
                Some(&["Notes", "Expression"][..])
            );
            assert_eq!(
                input.get_sub_unit_display_names(),
                MotorCorticalUnit::MidiOutput.get_sub_unit_display_names()
            );
            assert_eq!(
                input.build_sub_unit_area_name(None, 0, 2).as_deref(),
                Some("MIDI Input (Notes) Unit 2")
            );
            assert_eq!(
                input.build_sub_unit_area_name(None, 1, 2).as_deref(),
                Some("MIDI Input (Expression) Unit 2")
            );
            assert_eq!(
                input.build_sub_unit_area_name(Some("L"), 1, 0).as_deref(),
                Some("L (Expression)")
            );
            assert_eq!(input.build_sub_unit_area_name(None, 2, 0), None);
            assert_eq!(
                MotorCorticalUnit::MidiOutput
                    .build_sub_unit_area_name(None, 0, 2)
                    .as_deref(),
                Some("MIDI Output (Notes) Unit 2")
            );
        }

        #[test]
        fn test_other_sensor_units_keep_their_titles() {
            for unit in [
                SensoryCorticalUnit::Vision,
                SensoryCorticalUnit::AudioInput,
                SensoryCorticalUnit::SegmentedVision,
            ] {
                assert_eq!(unit.get_sub_unit_display_names(), None);
                assert_eq!(unit.build_sub_unit_area_name(None, 0, 0), None);
                assert_eq!(unit.build_sub_unit_area_name(Some("L"), 1, 0), None);
            }
        }

        #[test]
        fn test_midi_input_default_and_maximum_dims_match_midi_output() {
            let input = SensoryCorticalUnit::MidiInput.get_unit_default_topology();
            let output = MotorCorticalUnit::MidiOutput.get_unit_default_topology();
            for sub in [0u8, 1u8] {
                let i = input.get(&sub.into()).expect("Missing input topology");
                let o = output.get(&sub.into()).expect("Missing output topology");
                assert_eq!(i.channel_dimensions_default, o.channel_dimensions_default);
                assert_eq!(i.channel_dimensions_min, o.channel_dimensions_min);
                assert_eq!(i.channel_dimensions_max, o.channel_dimensions_max);
            }
        }

        #[test]
        fn test_midi_input_fires_below_the_quietest_velocity_and_does_not_accumulate() {
            // Quietest velocity (1 of 127) is a potential of about 2 on the 0..=255 scale.
            let quietest = 255.0_f64 / 127.0;
            let threshold = SensoryCorticalUnit::MidiInput
                .get_default_firing_threshold()
                .expect("MidiInput declares a firing threshold");
            assert!(threshold <= 1.0 && threshold < quietest);
            assert_eq!(
                SensoryCorticalUnit::MidiInput.get_default_mp_charge_accumulation(),
                Some(false)
            );
            assert!(!SensoryCorticalUnit::MidiInput.get_default_sensory_hold_last_frame());
        }
    }

    /// Tests for the `AngularPointer` motor unit: yaw/pitch/roll counterpart
    /// of `SpatialPointer` translation.
    mod test_angular_pointer_unit {
        use super::*;

        #[test]
        fn test_angular_pointer_is_single_subunit_with_ang_subtype() {
            assert_eq!(
                MotorCorticalUnit::AngularPointer.get_number_cortical_areas(),
                1
            );

            let ids = MotorCorticalUnit::get_cortical_ids_array_for_angular_pointer_with_parameters(
                FrameChangeHandling::Absolute,
                PercentageNeuronPositioning::Linear,
                CorticalUnitIndex::from(0u16),
            );
            assert_eq!(ids.len(), 1);
            let bytes = ids[0].as_bytes();
            assert_eq!(bytes[0], b'o', "AngularPointer must be an OPU");
            assert_eq!(&bytes[1..4], b"ang", "AngularPointer subtype must be 'ang'");
        }

        #[test]
        fn test_angular_pointer_default_dims_are_3x1x10() {
            let topology = MotorCorticalUnit::AngularPointer.get_unit_default_topology();
            assert_eq!(topology.len(), 1);
            let unit = topology
                .get(&0.into())
                .expect("Missing AngularPointer sub-area topology");
            assert_eq!(unit.channel_dimensions_default, [3, 1, 10]);
            assert_eq!(unit.channel_dimensions_min, [3, 1, 1]);
            assert_eq!(unit.channel_dimensions_max, [6, 1, 1024]);
            assert_eq!(unit.relative_position, [175, 0, -10]);
        }

        #[test]
        fn test_angular_pointer_allows_absolute_and_incremental() {
            let allowed = MotorCorticalUnit::AngularPointer
                .get_allowed_frame_change_handling()
                .expect("AngularPointer must declare allowed frame-change handling");
            assert!(allowed.contains(&FrameChangeHandling::Absolute));
            assert!(allowed.contains(&FrameChangeHandling::Incremental));
        }

        #[test]
        fn test_angular_pointer_uses_signed_percentage_3d_flag() {
            let id = MotorCorticalUnit::get_cortical_ids_array_for_angular_pointer_with_parameters(
                FrameChangeHandling::Absolute,
                PercentageNeuronPositioning::Linear,
                CorticalUnitIndex::from(0u16),
            )[0];
            let flag = id
                .extract_io_data_flag()
                .expect("AngularPointer cortical ID must decode a valid IO flag");
            assert!(
                matches!(
                    flag,
                    IOCorticalAreaConfigurationFlag::SignedPercentage3D(
                        FrameChangeHandling::Absolute,
                        _
                    )
                ),
                "Expected signed SignedPercentage3D(Absolute, _), got {:?}",
                flag
            );
        }

        #[test]
        fn test_angular_pointer_snake_case_name() {
            assert_eq!(
                MotorCorticalUnit::AngularPointer.get_snake_case_name(),
                "angular_pointer"
            );
        }
    }
}

/// Comprehensive integration tests spanning multiple modules
#[cfg(test)]
mod test_comprehensive_scenarios {
    use super::*;
    use feagi_structures::genomic::descriptors::GenomeCoordinate;

    #[test]
    fn test_coordinate_extreme_values() {
        let max_unsigned = NeuronVoxelCoordinate::new(u32::MAX, u32::MAX, u32::MAX);
        let min_signed = GenomeCoordinate::new(i32::MIN, i32::MIN, i32::MIN);
        let max_signed = GenomeCoordinate::new(i32::MAX, i32::MAX, i32::MAX);

        assert_eq!(max_unsigned.x, u32::MAX);
        assert_eq!(min_signed.x, i32::MIN);
        assert_eq!(max_signed.x, i32::MAX);
    }

    #[test]
    fn test_neuron_depth_with_coordinates() {
        let depth = NeuronDepth::new(100).unwrap();
        let coord = NeuronVoxelCoordinate::new(10, 20, *depth - 1);

        assert_eq!(*depth, 100);
        assert_eq!(coord.z, 99); // Within depth bounds
    }
}

/// Error handling tests
#[cfg(test)]
mod test_error_handling {
    use super::*;

    #[test]
    fn test_zero_values_in_counts() {
        assert!(CorticalChannelCount::new(0).is_err());
        assert!(NeuronDepth::new(0).is_err());
    }
}
