use connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_editing::{ConnectomeAllocator, ConnectomeEditEnum, ConnectomeEditError, ConnectomeEditResultantEnum, EngineConnectomeData};
use crate::multi_engine::BurstEngineIndex;
use crate::visualization::BurstEngineVisualizationSupport;

/// Some implementation meant to process neurons and synapses in real time. The point of FEAGI
pub trait BurstEngine<FIQ, VIS>: Sized
where
    FIQ: FeagiIndexQuantization,
    VIS: BurstEngineVisualizationSupport
{
    /// Whatever is needed for the burst engine to init
    type InitParameters: Send + 'static;
    /// The error returned if the burst engine has an error initializing
    type InitError: Send + 'static + core::error::Error;

    /// The data of the connectome that the burst engine runs upon
    type ConnectomeData: EngineConnectomeData<FIQ>;

    /// Handles connectome edits (and reshapes if enabled) for the connectome of this burst engine
    type ConnectomeAllocator: ConnectomeAllocator<FIQ, Self::ConnectomeData>;


    /// Init the burst engine, creating it in the process. The engine keeps
    /// `visualization_transmitter` to publish visualization through (if relevant).
    /// When a burst runs, and whether it sends visualization, is decided by whatever runs the engine. How long it
    /// took is measured by the engine, with its own clock, as each kind of hardware does this differently.
    async fn init_burst_engine(
        parameters: Self::InitParameters,
        engine_index: BurstEngineIndex,
        visualization_transmitter: VIS::VisualizationTransmitter,
    ) -> Result<Self, Self::InitError>;

    /// Gets the connectome allocator and the connectome_data of this burst engine instance
    fn get_connectome_allocator_and_connectome_data(&mut self) -> (
        &mut Self::ConnectomeAllocator,
        &mut Self::ConnectomeData
    );
    

    /// Runs a connectome edit with the internal connectome allocator
    async fn run_connectome_edit(&mut self, edit: ConnectomeEditEnum<FIQ>)
        -> Result<ConnectomeEditResultantEnum<FIQ>, ConnectomeEditError<FIQ>> {
        let (allocator, data) = self.get_connectome_allocator_and_connectome_data();
        allocator.handle_connectome_edit_enum(edit, data).await
    }

    /// Drops the whole connectome, so another brain loads as into a new engine. The seed of chance and the limits stay,
    /// the visualization structure number rises by one. False, and nothing changed, if this engine can't
    fn clear(&mut self) -> bool {
        false
    }

    /// Run a full burst, from neuron firing to neurons getting their inputs combined. If
    /// `send_visualization`, the burst's visualization is written into a claimed slot of the
    /// visualization transmitter. If no slot is free (or nothing is listening) it is skipped, a
    /// burst never waits on visualization. . Note if visualization is disabled via trait, the
    /// send_visualization is ignored entirely
    async fn run_burst(&mut self, send_visualization: bool);


    //NOTE: extended trait brings in `handle_burst_engine_command_enum`
}