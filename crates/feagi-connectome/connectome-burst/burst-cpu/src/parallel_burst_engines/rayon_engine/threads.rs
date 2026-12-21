//! How many threads the bursts of the engine use. Threads of rayon that have nothing to do keep looking for work for a
//! while before they sleep, so each one more than a brain can use costs CPU time after every burst, and makes the burst
//! slower too

use crate::parallel_burst_engines::rayon_engine::CPURayonBurstEngineInitError;
use rayon::{ThreadPool, ThreadPoolBuilder};
use std::num::NonZeroUsize;
use std::thread::available_parallelism;

/// From how many neurons and synapses on a second thread makes bursts faster. `bench_thread_counts` measures it
pub(super) const NEURONS_AND_SYNAPSES_FOR_TWO_THREADS: usize = 64 * 1024;

/// What a burst does never depends on it, only how long it takes
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BurstThreads {
    /// By the size of the brain: a single thread for a small one, up to one for each core for a large one. Follows a brain that
    /// grows or shrinks. A brain large enough for all cores runs on the global thread pool of rayon, and an engine that is run
    /// from within another thread pool of rayon uses that one
    #[default]
    Automatic,
    /// Always this many
    Exactly(NonZeroUsize),
}

/// The threads the bursts run on, which belong to a single engine
#[derive(Debug)]
pub(super) struct RayonThreads {
    setting: BurstThreads,
    /// `None` while the bursts run on the threads of the caller or on the global pool of rayon
    pub(super) pool: Option<ThreadPool>,
}

impl RayonThreads {
    pub(super) fn new(setting: BurstThreads) -> Result<Self, CPURayonBurstEngineInitError> {
        let pool = match setting {
            BurstThreads::Automatic => None,
            BurstThreads::Exactly(threads) => Some(new_pool(threads.get()).map_err(|_| CPURayonBurstEngineInitError::FailedToAllocateThreads)?),
        };
        Ok(Self { setting, pool })
    }

    /// Takes out the pool for a brain of this size, so that a burst can run on it with the engine borrowed. `None` to stay on the
    /// threads the engine is run from. The size only changes with edits, and the number of threads only at a few sizes, so new
    /// threads are rare
    pub(super) fn take_pool(&mut self, neurons_and_synapses: usize) -> Option<ThreadPool> {
        if self.setting == BurstThreads::Automatic {
            if rayon::current_thread_index().is_some() {
                return None;
            }
            let cores = available_parallelism().map_or(1, NonZeroUsize::get);
            let threads = automatic_threads(neurons_and_synapses, cores);
            if threads == cores {
                // The global pool already has a thread for each core
                self.pool = None;
            } else if self.pool.as_ref().map(ThreadPool::current_num_threads) != Some(threads) {
                // Without new threads, the bursts go on with the ones there are
                if let Ok(pool) = new_pool(threads) {
                    self.pool = Some(pool);
                }
            }
        }
        self.pool.take()
    }

    /// Keeps the pool of [`Self::take_pool`] for the next burst
    pub(super) fn give_back(&mut self, pool: Option<ThreadPool>) {
        if pool.is_some() {
            self.pool = pool;
        }
    }
}

/// Handing out the work takes longer with every thread while each one's share gets smaller, so twice the threads only pay off
/// with four times the work. Only doubles, so that a growing brain rarely gets new threads
pub(super) fn automatic_threads(neurons_and_synapses: usize, cores: usize) -> usize {
    let mut threads = 1;
    let mut needed_for_twice = NEURONS_AND_SYNAPSES_FOR_TWO_THREADS;
    while threads < cores && neurons_and_synapses >= needed_for_twice {
        threads *= 2;
        needed_for_twice = needed_for_twice.saturating_mul(4);
    }
    threads.min(cores)
}

fn new_pool(threads: usize) -> Result<ThreadPool, rayon::ThreadPoolBuildError> {
    ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|thread| format!("feagi-burst-{thread}"))
        .build()
}
