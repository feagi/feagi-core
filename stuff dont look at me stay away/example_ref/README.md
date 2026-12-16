---
# FEAGI Rust agent controller examples

Copied unchanged from Neurorobotics Studio (`feagi-desktop/src-tauri/src/plugins`, branch `staging`, 2026-12-15) as references for building and testing agents against FEAGI. They are extracts from the Studio crate, not a standalone crate: `use crate::...` lines point at Studio modules (`log_manager` is only a plugin log writer; `session_recovery` is included under `support/`), and the Vision Lab files emit results to the UI through a Tauri `AppHandle`.

All use `feagi-agent` (`TokioEmbodimentAgent`, ZMQ transport) with `feagi-sensorimotor` and `feagi-structures`. Versions are in `support/feagi-deps.toml`.

## Sending to FEAGI (sensory / IPU)
- `sensory_to_feagi/tabular_controller.rs` — smallest sender. Registers a Misc data sensor (`misc_data_register`), writes one row per call into the sensor cache (`send_row`), then `send_encoded_sensor_data()`.
- `sensory_to_feagi/text_controller.rs` — Text English input (`text_english_input_register`): writes one token id per tick and sends it.
- `sensory_to_feagi/video_controller.rs` — Sensory Generator's video sender (large, about 5,000 lines). Registers vision units (`vision_register`, or `segmented_vision_register` for a 3×3 segmented eye, plus `depth_map_register`), pushes each frame with `send_frame` -> `send_encoded_sensor_data()`. It also receives from FEAGI: gaze (`gaze_register`) and image enhancement (`dynamic_image_processing_register`) motor units steer the segmentation and brightness/contrast, so it shows both directions in one agent.

## Receiving from FEAGI (motor / OPU)
- `motor_from_feagi/vision_lab_shared.rs` — the shared receive loop: build `AgentDescriptor`, register decoders, `connect_and_register_spin()`, then each tick `embodiment.tick()` (liveness) and `poll_and_decode_motor_data()`.
- `motor_from_feagi/pose_controller.rs` — registers a pose estimation decoder (`pose_estimation_register`) and reads it with `pose_estimation_read_postprocessed_cache_value`.
- `motor_from_feagi/object_segmentation_controller.rs` — object segmentation decoder (`object_segmentation_register` / `object_segmentation_read_postprocessed_cache_value`).

## Support
- `support/session_recovery.rs` — re-registers the agent when FEAGI ends the session (genome load, restart), built on `feagi_agent::clients::recovery::SessionSupervisor`.

Flow in every file: `AgentDescriptor` + `AuthToken` -> `TokioEmbodimentAgent` -> register sensor or motor units on the embodiment's sensor/motor cache -> `connect_and_register_spin()` -> loop (write cache + send, or poll + decode) -> `request_deregistration_and_disconnect()` on stop.
---
