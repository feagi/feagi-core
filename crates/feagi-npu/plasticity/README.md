# feagi-plasticity

Synaptic learning algorithms for FEAGI - STDP and memory formation.

## Overview

Implements biological learning mechanisms:
- STDP (Spike-Timing-Dependent Plasticity)
- Temporal pattern detection
- Memory neuron management
- Memory pattern replay to twin cortical areas
- Weight update rules

## Installation

```toml
[dependencies]
feagi-plasticity = "2.0"
```

## Usage

```rust
use feagi_plasticity::service::{PlasticityService, PlasticityConfig};

// Apply learning rules during or after burst cycles
```

## Documentation

- [Memory: episodic vs associative design](docs/memory-episodic-associative-design.md) — topology rules, STDP vs pattern windows, synapse vs hash semantics.
- [Plasticity integration notes](docs/INTEGRATION.md) — service wiring and integration tasks.

## Use Cases

- Training systems
- Online learning
- NOT required for inference-only deployments

Part of the [FEAGI](https://github.com/feagi/feagi-core) ecosystem.

## memory.forget

`memory.forget` is an area modulator on memory areas. While its summed signal is above 0,
unused short-term memory loses lifespan in proportion to the signal, and long-term memory
recalled inside the recency window is demoted to short-term. The ledger cost of that recall
read is paid only while an area subscribes: associative recall stays the default fire kind
otherwise, and `ensure_forget_recall_ledger` (burst engine, immediately before the burst is
archived) is what gives each subscribed area a window of at least one frame. A missing window
is logged, not skipped. The omitted recency window is the area `initial_lifespan` in bursts.
