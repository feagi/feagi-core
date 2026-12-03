# Rate-modulated leak (intrinsic firing-rate homeostasis)

## Purpose

For opt-in **custom** (dense LIF) cortical areas, FEAGI can run a **cold** post-burst pass that updates each neuron’s **effective** `leak_coefficient` from a low-passed estimate of its **firing rate**, producing negative feedback: sustained high activity increases leak and reduces excitability; low activity has the opposite effect. This is **not** synaptic homeostatic plasticity; it does not change synapse weights.

## Hot path vs cold path

- The **LIF** integrate step only **reads** the per-neuron leak value already in storage, unchanged.
- **Leak formula (all neurons, homeostat or not):** per burst `V_t = V_{t-1} * (1 - g) + I_t`, where `g` is the per-neuron `leak_coefficient` (fraction of V lost per burst). Neurons are only touched when they receive input, so the leak is applied lazily: each neuron stores `t_last`, the burst of its last update, and at burst `t` its charge is `V * (1 - g)^(t - t_last) + I_t` before the threshold test (fire resets `V` to 0). Readers (neuron state endpoint, property reads, connectome export) apply the same decay to the current burst without mutating state. Idle neurons therefore decay exactly as if they had been updated every burst, except that in `area` mode the *current* `g` is used for the whole idle stretch (the homeostat changes `g` only for the next burst, so a long idle stretch is decayed with the latest value). In `per_neuron` mode the idle stretch is made exact: before the homeostat changes a neuron's `g`, the burst engine catches its charge up with the previous `g` (`V <- V * (1 - g_old)^(t - t_last)`, `t_last <- t`), so each stretch decays with the leak that was in force.
- **Constant leak (all neurons):** the area parameter `neuron_constant_leak` (`c`, charge removed per burst, independent of V, same units as threshold and PSP) acts after the fractional leak and before the input: `V' = V * (1 - g)`, `V' -= min(c, max(V', 0))`. It never drives V below 0 and does nothing to a negative V; `c = 0` is the unchanged update. The lazy catch-up applies both terms over the idle stretch (`caught_up_charge`), and every write of `g` or `c` catches up with the old pair first, including the homeostat's per-neuron leak changes. The homeostat does not touch `c`.
- **Rate EMA:** unchanged. The EMA is already sampled for every neuron of a registered area on every burst (a neuron that does not fire contributes 0, whether or not it received input), so idle neurons' rate decays and the leak step sees the true rate.
- The **homeostat** runs **only** in areas that have a `rate_modulated_leak` entry in the genome / cortical properties with `"enabled": true`, and only **after** the current burst is archived to the fire ledger. **No** extra work when no area opts in (registry is empty: early return).

## Genome and flat 3.0

- Hierarchical: optional object `rate_modulated_leak` on the cortical area blueprint.
- Flat 3.0: key `_____10c-<base64_cortical_id>-cx-hmlk-d` → same JSON object (`hmlk` = homeostatic leak; `-d` = object).

Baseline static leak remains `leak_coefficient` / `nx-leak_c-f` as today; the homeostat **writes** the per-neuron leak slot for the next burst, seeding from the value at registration.

## Algorithm (current implementation)

For each **enabled** area and each regular neuron in that area on eligible bursts:

1. **EMA of firing** (in `[0,1]`, per burst): `r_ema <- (1-α) r_ema + α * 1[neuron fired this burst]`, with `α = 1 - exp(-1/τ_r)` and `τ_r` = `rate_ema_tau_bursts`.
2. **Error** `e = r_ema - target_firing_per_burst` (target in `[0,1]`).
3. **Leak** `g <- clamp(g + gain * e, leak_min, leak_max)`; `g` is also clamped to `[0,1]` for the LIF model.
4. **Cadence** `update_every_n_bursts`: the EMA (step 1) is updated on every burst; the leak step (step 3) is applied only when `burst_count % n == 0` (0 treated as 1). Sampling the EMA every burst keeps neurons that fire between update bursts from looking silent.

Registering an area also ensures the main fire ledger tracks it (window >= 1; an existing larger window is never shrunk), since the homeostat reads firing from the ledger. Removing the area does not untrack it.

## Target modes

`target_mode` selects where each neuron's set-point comes from.

- **`"area"` (default, unchanged):** one `target_firing_per_burst` for every neuron. Right for populations whose neurons share one natural rate. In a population code (a few neurons active, the rest silent) it drives active neurons down to the area mean and pins silent ones at `leak_min`.
- **`"per_neuron"`:** each neuron is held at its own equilibrium.
  1. **Arming** (`arm_bursts`, default 500, after enable or re-arm): `r_arm <- (1-α_a) r_arm + α_a * fired`, `α_a = 1 - exp(-1/τ_a)`, `τ_a = arm_tau_bursts` (default `arm_bursts / 4`). The leak is not adjusted; every neuron runs at the area's base leak. At the end the target is the bias-corrected estimate `target = r_arm / (1 - (1-α_a)^arm_bursts)`.
  2. **Freeze:** targets stop changing. Each regulated neuron then follows `g <- clamp(g + gain * (r_ema - target_j), leak_min, leak_max)` with the usual cadence, gain and clamps (`r_ema` is the fast EMA of `rate_ema_tau_bursts`, which also runs during arming).
  3. **Silent-armed neurons** (`target_j < min_target_firing_per_burst`, default 0.001), selected by `silent_neurons`:
     - `"one_sided"` (default): regulated with target 0. While `r_ema >= min_target_firing_per_burst`: `g <- clamp(g + gain * r_ema, max(base, leak_min), leak_max)` (error `r_ema - 0 >= 0`, so the leak only rises). While `r_ema < min_target_firing_per_burst` (rate ~0) the same step becomes an explicit relaxation toward base at the same gain: `g <- clamp(g - gain * (g - base), max(base, leak_min), leak_max)`. The leak never drops below the area's base leak (`base` clamped into `[leak_min, leak_max]`). This protects against a disturbance that recruits neurons that were silent during arming.
     - `"unregulated"` (legacy): the neuron is not regulated; its leak stays at the area's base leak.
  4. **Re-arm:** changing `arm_epoch` (or `arm_bursts`, the neuron set, or the mode) in the area parameters restarts arming: leaks return to the base leak and targets are re-measured. Re-sending the config with the same `arm_epoch` keeps the armed targets and only updates parameters (gain, clamps, tau). A reseed from a bulk leak edit changes the base leak but keeps targets.
  Arming is counted in bursts since registration, so a brain that is not driven during arming arms to silence; arm while the brain is in the regime to be held.

`target_firing_per_burst` is ignored in `per_neuron` mode.

Neurons are skipped when their storage index is above the memory neuron band or invalid.

## Parameters (JSON)

| Field | Type | Description |
|-------|------|-------------|
| `enabled` | bool | If false, registration is a no-op and the area is removed from the registry. |
| `target_firing_per_burst` | f32 | Set-point in `[0,1]`. |
| `rate_ema_tau_bursts` | f32 | EMA time constant in bursts; finite and > 0. |
| `gain` | f32 | Maps rate error to leak change; finite and >= 0. |
| `leak_min`, `leak_max` | f32 | Clamps; each finite and in `[0,1]`, `leak_min <= leak_max`. |
| `update_every_n_bursts` | u32 | Default 1. |
| `target_mode` | string | `"area"` (default) or `"per_neuron"`. |
| `arm_bursts` | u32 | `per_neuron`: arming length in bursts; default 500, >= 1. |
| `arm_tau_bursts` | f32 | `per_neuron`: arming EMA time constant; finite and > 0; default `arm_bursts / 4`. |
| `min_target_firing_per_burst` | f32 | `per_neuron`: neurons with a lower armed target are not regulated; in `[0,1]`, default 0.001. |
| `arm_epoch` | u32 | `per_neuron`: change it to re-arm; default 0. |
| `silent_neurons` | string | `per_neuron`: `"one_sided"` (default) or `"unregulated"`; handling of neurons armed below `min_target_firing_per_burst`. Changing it with the same `arm_epoch` keeps the armed targets and reclassifies the neurons. |
| `update_rule` | string | `"proportional"` (default, unchanged) or `"counter"`; see Counter mode. |
| `leak_levels` | u32 | `counter`: number of leak codes, >= 2, required. |
| `counter_timeout_bursts` | u32 | `counter`: silent bursts per down-step, >= 1, required. |
| `leak_target` | string | `"coefficient"` (default, unchanged) or `"current"`; see Leak target: current. UI label: **Homeostat controls** (Leak fraction / Leak current). |
| `leak_current_min`, `leak_current_max` | f32 | `current`: bounds of the leak current `h` (charge per burst), each finite and >= 0, min <= max, no upper bound; both required. UI labels: **Leak current min / max**. In `current` mode `leak_min`/`leak_max` are ignored and not validated. |

## Validation

`RateModulatedLeakConfig::validate(&Value) -> Result<Option<Config>, String>` is the single check. A disabled config (`enabled` false or absent) is `Ok(None)`. An enabled config is rejected, naming the field, when: `rate_ema_tau_bursts` is not finite or <= 0; `gain` is not finite or < 0; `target_firing_per_burst`, `leak_min` or `leak_max` is outside `[0,1]` or not finite; `leak_min > leak_max`; `target_mode` is not `"area"` or `"per_neuron"`; `arm_bursts` is 0; `arm_tau_bursts` is not finite or <= 0; `min_target_firing_per_burst` is outside `[0,1]`; `silent_neurons` is not `"one_sided"` or `"unregulated"`; `update_rule` is not `"proportional"` or `"counter"`; `leak_levels` < 2 or `counter_timeout_bursts` < 1; `update_rule` is `"counter"` and either of those two is missing; or the JSON is not an object / a field has the wrong type. `parse_from_cortical_property` uses it and returns `None` on any `Err`. The cortical-area update endpoint calls it first and returns `InvalidInput` before anything is applied (`null` is accepted and clears the setting).

## Counter mode (hardware LEAK<3:0> analogue)

`update_rule: "counter"` replaces the proportional step with an integer leak code, like a
chip's 4-bit leak register. Default is `"proportional"` (unchanged; existing genomes behave as
before). Fields (counter only):

- `leak_levels` (integer, >= 2, required): number of leak codes. Level `i` maps to
  `leak_min + i * (leak_max - leak_min) / (leak_levels - 1)`.
- `counter_timeout_bursts` (integer, >= 1, required): silent bursts that cost one down-step.

Rule, per neuron, every burst (`update_every_n_bursts` is ignored; so are `gain` and the
targets): a spike steps the level up by one (clamped at `leak_levels - 1`) and zeroes the
silent counter; a silent burst adds 1 to the counter and when it reaches the timeout the level
steps down by one and the counter restarts (one down-step per window). The level starts at the
grid level nearest the area's base leak and restarts on a new `arm_epoch`. The stored leak is
always a grid value once the rule runs. `rate_ema`, `rate_target` and `homeostat_regulated`
still read out as before.

Floors: `target_mode: "area"` floors every neuron at level 0 (no base floor, chip-faithful).
`per_neuron` after arming: active neurons floor at level 0; silent-armed neurons floor at the
base level with `silent_neurons: "one_sided"`; with `"unregulated"` they are left at the base
leak and not stepped.

The equilibrium firing rate is about `1 / counter_timeout_bursts` per burst (up-steps and
down-steps balance when one spike arrives per timeout window). Older builds ignore unknown
fields silently (the area then runs with its static leak), so confirm the rule is live from `leak_coefficient` on the neuron-state read. The leak changes are pushed to the lazy-decay catch-up whenever a slot changes, in either `target_mode`.

## Leak target: current

`leak_target: "current"` makes the homeostat drive a per-neuron leak **current** `h` that adds to
the area's constant leak `c`, like the chip's `Ileak(code) + Inoise` (two separate additive
currents). Default `"coefficient"` is bit-identical to before.

- Per burst the LIF step removes `c + h` (charge, independent of V, never below 0) next to the
  fractional leak `g`. `h` has its own per-neuron slot in neuron storage
  (`homeostatic_leak_currents`), separate from the constant-leak slot that the modulator engine
  baselines and writes, so a constant-leak modulator or a fault `c = c0 (1 + s)` never scales
  with `h`. `c + h` is summed in one place (`neural_dynamics::total_constant_leak`).
- `h` moves inside `[leak_current_min, leak_current_max]`. `proportional`: per update step
  `h += gain * (leak_current_max - leak_current_min) * (rate_ema - target)` (so `gain` keeps its
  meaning: fraction of the range per unit rate error); the one-sided relaxation to the start
  level is unscaled. `counter`: grid between the two bounds, as in Counter mode.
- **Start level:** the midpoint of `[leak_current_min, leak_current_max]` (the area's leak
  coefficient has no meaning for `h`); counter mode starts at the grid level nearest it;
  one-sided neurons relax back to it. This leaves symmetric headroom to absorb an added
  constant leak (down to `leak_current_min`) or a drop in it (up to `leak_current_max`).
- Current mode leaves `g` and `c` alone: it writes no leak coefficient, is not a homeostatic
  leak area for the modulator engine, and a leak-coefficient edit does not reseed it.
- Every `h` change first catches the neuron's lazily-held charge up with the old `(g, c + h)`
  (all rules, all target modes), then the new `h` applies from the next burst.
- Leaving current mode (disabled, or switched back to `coefficient`) sets `h` to 0 (with
  catch-up); switching `coefficient` to `current` restores `g` to the area's base leak.
- **Not persisted:** `h` is runtime homeostat state. Export (`neuron_constant_leaks_v1`) holds
  `c` only, and an imported brain restarts the homeostat at the start level (see below).
- Read `h` with the neuron-state field `homeostatic_leak_current` (all neurons; 0 unless an
  area runs current mode).
- CPU only, like the constant leak: the GPU shader reads only the leak coefficient
  (`wgpu_backend.rs`), so GPU runs ignore `c` and `h`.

## Leak edits, delete and import

- **Leak edit:** a bulk leak update for an area (`update_cortical_area_leak`, i.e. the `leak_coefficient` parameter via the API, genome apply or parameter queue) reseeds the homeostat: every neuron's internal leak is set to the new value (clamped to `[0,1]`, rate EMA kept) so the edit is the starting point and is not overwritten on the next burst. The next leak step still clamps to `[leak_min, leak_max]`.
- **Area delete:** `ConnectomeManager::remove_cortical_area` removes the area from the registry and from the modulator engine's homeostatic-leak set, so stale neuron indices never apply to another area. Disabling the setting does the same.
- **NPU reset / full connectome import:** `reset_for_new_genome` (run by `apply_connectome_snapshot`) clears the registry, because it holds neuron storage indices. After a full (non-lite) `import_connectome`, `ConnectomeManager::reregister_rate_modulated_leak_for_all_areas` re-registers every area with an enabled `rate_modulated_leak`, seeding from the area's `leak_coefficient` (the homeostat state, not the snapshot's leak values, restarts). Lite import rebuilds neurons from the genome and registers them on creation.

## API and Brain Visualizer

- Updates use the key `rate_modulated_leak` in `PUT` `/v1/cortical_area/cortical_area` with a JSON object (classifier: **parameter** change, no synapse rebuild).
- **Partial updates merge.** An object sent for `rate_modulated_leak` is merged into the stored object: given keys override, absent keys are kept, and a key set to `null` is deleted (back to its default). Sending only `{"arm_epoch": 3}` re-arms and keeps `enabled`, `target_mode`, `gain` and the rest; sending only `{"enabled": false}` disables without losing the tuning. A full object works as before. The merged object is what gets validated and stored, so a partial that makes the result invalid (e.g. `leak_min > leak_max`) is rejected and changes nothing. A top-level `null` clears the whole setting.
- Read the live homeostat with the generic per-neuron state endpoint, `GET /v1/connectome/cortical_area/<cortical_id>/neuron_state?fields=leak_coefficient,rate_ema`. The response is columnar: `{cortical_id, count, x[], y[], z[], fields:{leak_coefficient:[..], rate_ema:[..]}}`. `leak_coefficient` is the value the LIF step uses (the homeostat writes its leak into neuron storage), `rate_ema` is the firing-rate EMA in fraction of bursts and is `null` for neurons of an area that is not registered. `rate_target` is the set-point held now (the area target; in `per_neuron` mode the frozen target, or the running estimate while arming); `homeostat_regulated` is 1.0 when the leak is adjusted two-sided (always in `area` mode; `per_neuron` mode after arming for neurons with an armed target), 0.5 when it is regulated one-sided (silent-armed neuron, `silent_neurons: "one_sided"`; `rate_target` reads 0), and 0.0 when not regulated (arming, or silent-armed with `silent_neurons: "unregulated"`). Backward compatible: a reader that tests `> 0` sees "regulated"; a reader that tests `== 1.0` sees the legacy meaning for every neuron except the one-sided ones. Both are `null` for an unregistered area. Studio's run-data recorder passes field names through unchanged, so `rate_target` and `homeostat_regulated` can be requested by name. It is a read-only snapshot, not a stream. An unknown area returns 404; an unknown field returns 400 listing the valid ones.
- BV exposes the fields under **Cortical area details** → **Advanced** (the existing Advanced / Danger section).

## See also

- LIF: `neural/src/models/lif.rs`
- Plasticity: `feagi-npu-burst-engine` STDP path is independent of this homeostat.
