# feagi-burst-engine

High-performance neural processing unit (NPU) for FEAGI burst cycle execution.

## Overview

The burst engine processes neural activity in discrete time steps:
- Synaptic propagation
- Neural dynamics (membrane potential updates)
- Firing detection and management
- Optional GPU acceleration (WGPU, CUDA)

## Installation

```toml
[dependencies]
feagi-burst-engine = "2.0"

# With GPU support
feagi-burst-engine = { version = "2.0", features = ["gpu"] }

# With CUDA support (NVIDIA only)
feagi-burst-engine = { version = "2.0", features = ["cuda"] }
```

## Usage

```rust
use feagi_burst_engine::RustNPU;

let mut npu = RustNPU::new(100_000, 1_000_000, 20)?;
npu.load_connectome("brain.json")?;
npu.process_burst()?;
```

## Membrane update (LIF)

Per burst, in this order: the fractional leak `g` (`neuron_leak_coefficient`), then the
constant leak `c` (`neuron_constant_leak`), then the input `I`:

```text
V' = V * (1 - g)
V' = V' - min(c, max(V', 0))
V  = V' + I          fire when V >= threshold
```

`c` is charge removed each burst regardless of the membrane level, in the same units as the
threshold and the PSP. It never drives the membrane below 0 and does nothing to a negative
membrane. `c = 0` (the default) leaves the update unchanged.

Neurons are only touched when they receive input, so both terms are applied lazily over the
idle bursts `n` since the neuron's last update (`feagi_npu_neural::caught_up_charge`). For
`V >= 0`: `V_n = max(0, r^n * V - c * (1 - r^n) / g)` with `r = 1 - g`, or `max(0, V - n * c)`
when `g = 0`; for `V < 0` only `r^n * V` applies. Readers (property reads, connectome export)
use the same function. Every write of `g` or `c` outside the LIF step (area update, modulator,
homeostat) first catches the neuron up with the old pair. The constant leak is stored per
neuron next to the leak coefficient, set per area, updated in place (no rebuild), and scaled by
the `neuro.constant_leak` modulator. It is CPU-only: the GPU backends do not apply it.

## Features

- `gpu` - Cross-platform GPU acceleration via WGPU
- `cuda` - NVIDIA CUDA acceleration
- `all-gpu` - Enable all GPU backends

## Sensory injection cadence and `sensory_hold_last_frame`

Sensory input is injected per burst. Each burst the loop
(`burst_loop_runner.rs`) drains the sensory intake, keeps the newest payload per
source (`select_fresh_payloads_for_burst`, payloads older than one burst period
are dropped), decodes it to `(cortical_id, xyzp)` lists and calls
`inject_sensory_xyzp_by_id` for each area. That stages `(neuron, potential)`
pairs in `pending_sensory_injections` (`npu.rs`,
`inject_sensory_with_potentials`); Phase 1 of `process_burst` moves them into the
fire candidate list for the current burst only (`phase1_injection_with_synapses`:
`fcl.clear()` then drain of the staged pairs). Phase 2 evaluates only fire
candidates.

Consequence: on a burst where no payload arrived for an input area, that area
has no fire candidates and its neurons are silent. Nothing carries over from the
previous burst: a neuron that fired had its membrane potential reset by the
dynamics step, and a sub-threshold candidate from the previous burst is cleared
in Phase 1 unless `mp_charge_accumulation` is on (and even then it is not
re-evaluated without a new candidate entry). A controller streaming a scalar
sensor slightly slower than the burst rate (IMU at ~49 Hz into a 40 Hz brain)
therefore produces input activity only every other burst and downstream
detectors flicker.

`sensory_hold_last_frame` (per cortical area, input areas only) bridges that gap.
When `true`, the loop remembers the last non-empty frame injected into the area
and, on a burst with no new frame, re-injects it once: a frame injected at burst
`n` is re-injected at `n+1` if nothing arrived; if `n+2` also has no frame the
area goes silent. A new frame always replaces the held one. When `false` the
behaviour above is unchanged. The decision is the pure `SensoryHold` type in
`sensory_hold.rs`; the enabled set is pushed from the services layer
(`BurstLoopRunner::refresh_sensory_hold_areas`) whenever a genome loads or a
cortical area is created, updated or deleted.

Default: `true` for scalar sensor units (IMU, encoder/servo position,
proximity, infrared, battery, analog GPIO, Cartesian position, count), `false`
for vision, depth, segmentation, audio, digital GPIO and `MiscData` inputs. The
default comes from the sensory unit template
(`SensoryCorticalUnit::get_default_sensory_hold_last_frame` in
`feagi-structures`); auto-created IPU areas store it as a property, and areas
without the property fall back to it by type
(`resolve_sensory_hold_last_frame`). It is read and written through the cortical
area property routes (`POST /v1/cortical_area/cortical_area_properties`,
`PUT /v1/cortical_area/cortical_area`) as a metadata change (no rebuild) and is
saved in the genome as `snhold-b`.

## Performance

- 50-100x faster than Python implementations
- Supports 30Hz+ burst frequency
- Tested with millions of neurons

Part of the [FEAGI](https://github.com/feagi/feagi-core) ecosystem.

## memory.forget and the fire ledger

Associative-recall fires are tagged `associative_recall` (fire kind 3) only while some area
subscribes to `memory.forget`. That kind is not the default, so the fire ledger stores a kind
bitmap for it. With no subscription the same fires stay `stdp_eligible` and add no kind bitmap;
`ensure_forget_recall_ledger` also does not track those areas. Subscribing tracks each
subscribed memory area with a window of at least one frame, immediately before that burst is
archived, so the plasticity pass can read the recall. That window, and the kind bitmaps, are
the ledger cost of forget. They are not paid when forget is unused. An area that is already
tracked keeps its larger window. If a subscribed area is still untracked when the pass reads
it, that is logged (`AreaNotTracked`); the pass does not skip the error silently.
