use crate::connectome_basis::neuron_models::model_basis::neurogenesis::by_generator::NeurogenesisByGenerator;
use crate::connectome_basis::neuron_layout::NeuronLayoutTag;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::quantization_levels::MembranePotentialQuantization;
use crate::connectome_basis::neuron_models::neuron_models::{NMEnum, NeuronModelEnumConversionError};
use crate::basis::neurons::CorticalAreaNeuronLocalIndex;
use model_data::{
    CorticalDataInternalSpecification, CorticalDataPropertiesSpecification, CorticalDataScratchSpecification, CorticalDataVarianceSpecification,
    NeuronDataInternalSpecification, NeuronDataScratchSpecification, NeuronDataVarianceSpecification,
};
use neurogenesis::scratch_variance_defaults::NeurogenesisScratchVarianceDefaults;
use payload_tag::NMPayloadTag;

//pub mod interfacing;
pub mod model_data;
pub mod neurogenesis;
pub mod neuron_pattern;
pub mod payload_tag;

/// Describes a specific neuron model for some usecase at a specific quantization level, as well
/// as the data its dynamics use and the neuron layout it expects, and how its data is wrapped into
/// and unwrapped from the model's quant enum
pub trait NeuronModel: MembranePotentialQuantization {
    /// If the neurons of this model hold something learned, which a Genome+ therefore keeps
    const IS_TRAINABLE: bool = false;

    /// What neuron layout this neuron model expects
    type NeuronLayoutTag: NeuronLayoutTag;


    /// Trait for producing default variance and scratch values during NeuroGenesis
    type NeurogenesisScratchVarianceDefaults<FIQ: FeagiIndexQuantization>: NeurogenesisScratchVarianceDefaults<FIQ, Self>;

    /// The genome saveable data a cortical area of this model is generated from
    type NeurogenesisByGenerator<FIQ: FeagiIndexQuantization>: NeurogenesisByGenerator<FIQ, Self>;

    // NOTE: NeurogenesisStoragePrecursor is a struct! 

    /// The cortical level data that should be exposed to genome developers. Not mutable during
    /// cortical processing
    type CorticalDataProperties: CorticalDataPropertiesSpecification<Self>;

    /// The cortical level data that is for mutable internal processing, will not be
    /// exposed to genome developers but is saved in the connectome
    type CorticalDataInternal: CorticalDataInternalSpecification<Self>;

    /// The cortical level data that is used for runtime processing, is not exposed to
    /// genome developers nor is it saved (starts clean with every init)
    type CorticalDataScratch: CorticalDataScratchSpecification<Self>;

    /// The cortical level data that [`Self::NeuronDataVariance`] is derived from
    type CorticalDataVariance: CorticalDataVarianceSpecification<Self>;
    
    
    
    /// The per neuron level data that should be saved to the connectome
    type NeuronDataInternal: NeuronDataInternalSpecification<Self>;

    /// The per neuron level data that should not be saved to the connectome
    /// (starts clean with every init)
    type NeuronDataScratch: NeuronDataScratchSpecification<Self>;

    /// The per neuron level data derived from [`Self::CorticalDataVariance`]. Read only to neuron
    /// dynamics and never saved, as it can be generated again
    type NeuronDataVariance: NeuronDataVarianceSpecification<Self>;


    /// The Quant Kind enum for this neuron model
    type QuantKind: core::fmt::Debug;
    
    
    /// The Quant of this model represented as the Quant Kind Enum wrapper
    const QUANT_KIND: Self::QuantKind;

    /// The `NM*QuantEnum` enum of this neuron model, holding the data of payload tag `P` for any
    /// of the model's quantizations
    type QuantEnum<P: NMPayloadTag>: Into<NMEnum<P>> + TryFrom<NMEnum<P>>;

    /// Wraps data of this neuron model and quantization into the model's quant enum
    fn wrap<P: NMPayloadTag>(data: P::Of<Self>) -> Self::QuantEnum<P>;

    /// Unwraps data of this neuron model and quantization from the model's quant enum, failing if
    /// the enum holds a different quantization
    fn try_unwrap<P: NMPayloadTag>(quant_enum: Self::QuantEnum<P>) -> Result<P::Of<Self>, NeuronModelEnumConversionError<Self::QuantKind>>;

    //region Default Impls

    // NOTE: Many of these are defined here due to uses in the enums

    // NOTE: Explicitly No spawning function for `NeurogenesisGenerator` as
    // different cortical types may wish to have some differing implementations (though the
    // NM does specify the generator and precursor type) IE different defaults

    
    /// Statically generate the cortical scratch data during NeuroGenesis. Proxies through
    /// Self::NeurogenesisScratchVarianceGeneratorType
    fn generate_cortical_scratch<FIQ: FeagiIndexQuantization>(
        layout: &<Self::NeuronLayoutTag as NeuronLayoutTag>::Layout<FIQ>,
        cortical_properties: &Self::CorticalDataProperties,
        cortical_internal: &Self::CorticalDataInternal,
    ) -> Self::CorticalDataScratch {
        Self::NeurogenesisScratchVarianceDefaults::static_get_cortical_scratch(
            layout,
            cortical_properties,
            cortical_internal
        )
    }

    /// Statically generate the neuron scratch data during NeuroGenesis. Proxies through
    /// Self::NeurogenesisScratchVarianceGeneratorType
    fn generate_neuron_scratch<FIQ: FeagiIndexQuantization>(
        index: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
        layout: &<Self::NeuronLayoutTag as NeuronLayoutTag>::Layout<FIQ>,
        internal_neuron_data: &Self::NeuronDataInternal
    ) -> Self::NeuronDataScratch {
        Self::NeurogenesisScratchVarianceDefaults::static_get_neuron_scratch(
            index,
            layout,
            internal_neuron_data
        )
    }

    /// Statically generate the neuron variance data during NeuroGenesis. Proxies through
    /// Self::NeurogenesisScratchVarianceGeneratorType
    fn generate_neuron_variance<FIQ: FeagiIndexQuantization>(
        index: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
        layout: &<Self::NeuronLayoutTag as NeuronLayoutTag>::Layout<FIQ>,
        variance: &Self::CorticalDataVariance
    ) -> Self::NeuronDataVariance {
        Self::NeurogenesisScratchVarianceDefaults::static_get_neuron_variance(
            index,
            layout,
            variance
        )
    }

    //endregion
}

pub mod wrapped_indexing {
    use crate::basis::create_wrapped_quantized_unsigned_integer;

    create_wrapped_quantized_unsigned_integer!(
        /// Represents the index of a cortical area within a burst engine
        pub EngineCorticalIndex
    );

    create_wrapped_quantized_unsigned_integer!(
        /// Represents the index of a cortical area within a model and quantization
        pub NeuronModelCorticalQuantIndex
    );

    create_wrapped_quantized_unsigned_integer!(
        /// Represents the index of a neuron within a burst engine
        pub EngineNeuronIndex
    );

    create_wrapped_quantized_unsigned_integer!(
        /// Represents the index of a neuron within a model and quantization
        pub NeuronModelNeuronQuantIndex
    );
}
