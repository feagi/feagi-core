// Copyright 2025 Neuraville Inc.
// Licensed under the Apache License, Version 2.0

//! Region API Endpoints - Exact port from Python `/v1/region/*`

use crate::amalgamation;
// Removed - using crate::common::State instead
use crate::common::ApiState;
use crate::common::{ApiError, ApiResult, Json, Path, State};
use feagi_services::types::CreateBrainRegionParams;
use feagi_structures::genomic::brain_regions::{RegionID, PORT_ENCODING_KEY};
use std::collections::HashMap;
use uuid::Uuid;

fn queue_amalgamation_from_genome_json_str(
    state: &ApiState,
    genome_json: String,
) -> Result<(String, [i32; 3]), ApiError> {
    {
        let lock = state.amalgamation_state.read();
        if lock.pending.is_some() {
            return Err(ApiError::invalid_input(
                "Amalgamation already pending; cancel it first via /v1/genome/amalgamation_cancellation",
            ));
        }
    }

    let genome = feagi_evolutionary::load_genome_from_json(&genome_json)
        .map_err(|e| ApiError::invalid_input(format!("Invalid genome payload: {}", e)))?;

    let circuit_size = amalgamation::compute_circuit_size_from_runtime_genome(&genome);
    let amalgamation_id = Uuid::new_v4().to_string();
    let genome_title = genome.metadata.genome_title.clone();

    let summary = amalgamation::AmalgamationPendingSummary {
        amalgamation_id: amalgamation_id.clone(),
        genome_title,
        circuit_size,
    };

    let pending = amalgamation::AmalgamationPending {
        summary: summary.clone(),
        source: amalgamation::AmalgamationSource::SameBrainClone,
        genome_json,
        fit_plan: None,
        fit_host_ends: HashMap::new(),
        source_release_id: None,
        source_catalog: None,
    };

    {
        let mut lock = state.amalgamation_state.write();
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);

        lock.history.push(amalgamation::AmalgamationHistoryEntry {
            amalgamation_id: summary.amalgamation_id.clone(),
            genome_title: summary.genome_title.clone(),
            circuit_size: summary.circuit_size,
            status: "pending".to_string(),
            timestamp_ms: now_ms,
        });
        lock.pending = Some(pending);
    }

    Ok((amalgamation_id, circuit_size))
}

/// GET /v1/region/regions_members
///
/// Returns all brain regions with their member cortical areas
///
/// Example response:
/// ```json
/// {
///   "root": {
///     "title": "Root Brain Region",
///     "description": "",
///     "parent_region_id": null,
///     "coordinate_2d": [0, 0],
///     "coordinate_3d": [0, 0, 0],
///     "areas": ["area1", "area2"],
///     "regions": [],
///     "inputs": [],
///     "outputs": [],
///     "designated_inputs": [],
///     "designated_outputs": [],
///     "port_encoding": {}
///   }
/// }
/// ```
///
/// `port_encoding` maps each designated port's area id (base64) to what the port carries:
/// `{ "kind": str|null, "signed": bool|null, "frame": str|null, "positioning": str|null,
/// "source": "wiring"|"author" }`. `wiring` entries are derived by FEAGI from the IPU/OPU areas
/// wired to the port; `author` entries were set through `PUT /v1/region/region`.
#[utoipa::path(
    get,
    path = "/v1/region/regions_members",
    tag = "region",
    responses(
        (status = 200, description = "Brain regions with member areas", body = HashMap<String, serde_json::Value>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_regions_members(
    State(state): State<ApiState>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    use tracing::trace;
    let connectome_service = state.connectome_service.as_ref();
    match connectome_service.list_brain_regions().await {
        Ok(regions) => {
            trace!(target: "feagi-api", "Found {} brain regions to return", regions.len());
            let mut result = HashMap::new();
            let effective_ports = EffectivePorts::new(&regions);
            for region in &regions {
                trace!(
                    target: "feagi-api",
                    "Region: {} ({}) with {} areas",
                    region.region_id,
                    region.name,
                    region.cortical_areas.len()
                );

                // Extract inputs/outputs from region properties if they exist
                let inputs = region
                    .properties
                    .get("inputs")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(String::from))
                            .collect::<Vec<String>>()
                    })
                    .unwrap_or_default();

                let outputs = region
                    .properties
                    .get("outputs")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(String::from))
                            .collect::<Vec<String>>()
                    })
                    .unwrap_or_default();

                let members: std::collections::HashSet<&str> =
                    region.cortical_areas.iter().map(String::as_str).collect();
                let inputs: Vec<String> = inputs
                    .into_iter()
                    .filter(|id| members.contains(id.as_str()))
                    .collect();
                let outputs: Vec<String> = outputs
                    .into_iter()
                    .filter(|id| members.contains(id.as_str()))
                    .collect();
                // Declared ports: members, plus ports exported by a direct child region.
                let designated_inputs = effective_ports.inputs(&region.region_id);
                let designated_outputs = effective_ports.outputs(&region.region_id);

                trace!(
                    target: "feagi-api",
                    "Inputs: {} areas, Outputs: {} areas, designated_in: {}, designated_out: {}",
                    inputs.len(),
                    outputs.len(),
                    designated_inputs.len(),
                    designated_outputs.len()
                );

                // Extract coordinate_3d from properties (set by smart positioning in neuroembryogenesis)
                let coordinate_3d = region
                    .properties
                    .get("coordinate_3d")
                    .and_then(|v| v.as_array())
                    .and_then(|arr| {
                        if arr.len() >= 3 {
                            Some(serde_json::json!([arr[0], arr[1], arr[2]]))
                        } else {
                            None
                        }
                    })
                    .unwrap_or_else(|| serde_json::json!([0, 0, 0]));

                // Extract coordinate_2d from properties
                let coordinate_2d = region
                    .properties
                    .get("coordinate_2d")
                    .and_then(|v| v.as_array())
                    .and_then(|arr| {
                        if arr.len() >= 2 {
                            Some(serde_json::json!([arr[0], arr[1]]))
                        } else {
                            None
                        }
                    })
                    .unwrap_or_else(|| serde_json::json!([0, 0]));

                result.insert(
                    region.region_id.clone(),
                    serde_json::json!({
                        "title": region.name,
                        "description": region_description_from_properties(&region.properties),
                        "parent_region_id": region.parent_id,
                        "coordinate_2d": coordinate_2d,
                        "coordinate_3d": coordinate_3d,
                        "areas": region.cortical_areas,
                        "regions": region.child_regions,
                        "inputs": inputs,
                        "outputs": outputs,
                        "designated_inputs": designated_inputs,
                        "designated_outputs": designated_outputs,
                        "port_encoding": port_encoding_read_through(&regions, &effective_ports, &region.region_id),
                        "classifier_circuit": region
                            .properties
                            .get("classifier_circuit")
                            .and_then(|value| value.as_bool())
                            .unwrap_or(false),
                    }),
                );
            }
            trace!(target: "feagi-api", "Returning {} regions in response", result.len());
            Ok(Json(result))
        }
        Err(e) => Err(ApiError::internal(format!("Failed to get regions: {}", e))),
    }
}

/// POST /v1/region/region
#[utoipa::path(post, path = "/v1/region/region", tag = "region")]
pub async fn post_region(
    State(state): State<ApiState>,
    Json(mut req): Json<HashMap<String, serde_json::Value>>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    let connectome_service = state.connectome_service.as_ref();

    let title = req
        .get("title")
        .or_else(|| req.get("name"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::invalid_input("title required"))?
        .to_string();
    req.remove("title");
    req.remove("name");

    let region_id = match req.get("region_id").and_then(|v| v.as_str()) {
        Some(value) if !value.trim().is_empty() => RegionID::from_string(value)
            .map_err(|e| ApiError::invalid_input(format!("Invalid region_id: {}", e)))?
            .to_string(),
        _ => RegionID::new().to_string(),
    };
    req.remove("region_id");

    let parent_region_id = req
        .get("parent_region_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    req.remove("parent_region_id");

    let region_type = req
        .get("region_type")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| "Undefined".to_string());
    req.remove("region_type");

    let coordinate_2d_value = req
        .get("coordinate_2d")
        .or_else(|| req.get("coordinates_2d"))
        .and_then(|v| v.as_array().cloned())
        .ok_or_else(|| ApiError::invalid_input("coordinates_2d required"))?;
    if coordinate_2d_value.len() != 2 {
        return Err(ApiError::invalid_input(
            "coordinates_2d must contain exactly 2 values",
        ));
    }
    req.remove("coordinate_2d");
    req.remove("coordinates_2d");

    let coordinate_3d_value = req
        .get("coordinate_3d")
        .or_else(|| req.get("coordinates_3d"))
        .and_then(|v| v.as_array().cloned())
        .ok_or_else(|| ApiError::invalid_input("coordinates_3d required"))?;
    if coordinate_3d_value.len() != 3 {
        return Err(ApiError::invalid_input(
            "coordinates_3d must contain exactly 3 values",
        ));
    }
    req.remove("coordinate_3d");
    req.remove("coordinates_3d");

    let mut properties: HashMap<String, serde_json::Value> = HashMap::new();
    properties.insert(
        "coordinate_2d".to_string(),
        serde_json::Value::Array(coordinate_2d_value),
    );
    properties.insert(
        "coordinate_3d".to_string(),
        serde_json::Value::Array(coordinate_3d_value),
    );
    if let Some(parent_region_id) = &parent_region_id {
        properties.insert(
            "parent_region_id".to_string(),
            serde_json::json!(parent_region_id),
        );
    }
    if let Some(areas) = req.remove("areas") {
        properties.insert("areas".to_string(), areas);
    }
    if let Some(regions) = req.remove("regions") {
        properties.insert("regions".to_string(), regions);
    }
    for (key, value) in req {
        properties.insert(key, value);
    }

    let params = CreateBrainRegionParams {
        region_id: region_id.clone(),
        name: title.clone(),
        region_type,
        parent_id: parent_region_id.clone(),
        properties: Some(properties),
    };

    let info = connectome_service
        .create_brain_region(params)
        .await
        .map_err(ApiError::from)?;

    let coordinate_2d = info
        .properties
        .get("coordinate_2d")
        .cloned()
        .ok_or_else(|| ApiError::internal("Missing coordinate_2d on created region"))?;
    let coordinate_3d = info
        .properties
        .get("coordinate_3d")
        .cloned()
        .ok_or_else(|| ApiError::internal("Missing coordinate_3d on created region"))?;

    let mut response = HashMap::from([
        ("region_id".to_string(), serde_json::json!(info.region_id)),
        ("title".to_string(), serde_json::json!(info.name)),
        (
            "parent_region_id".to_string(),
            serde_json::json!(info.parent_id),
        ),
        ("coordinate_2d".to_string(), coordinate_2d),
        ("coordinate_3d".to_string(), coordinate_3d),
        ("areas".to_string(), serde_json::json!(info.cortical_areas)),
        ("regions".to_string(), serde_json::json!(info.child_regions)),
    ]);

    if let Some(notices) = info.properties.get("auto_designation_notices") {
        response.insert("notices".to_string(), notices.clone());
    }
    if let Some(inputs) = info.properties.get("inputs") {
        response.insert("inputs".to_string(), inputs.clone());
    }
    if let Some(outputs) = info.properties.get("outputs") {
        response.insert("outputs".to_string(), outputs.clone());
    }

    Ok(Json(response))
}

/// PUT /v1/region/region
///
/// Update a brain region. `region_id` is required; every other key is a property to change
/// (`title`, `description`, `coordinate_2d`, `coordinate_3d`, `designated_inputs`,
/// `designated_outputs`, `port_encoding`, ...).
///
/// `port_encoding` sets or clears author entries for designated ports. It is a delta keyed by
/// area id (base64), not the whole map; ports not named keep their entry:
///
/// * An object entry (`kind`, `signed`, `frame`, `positioning`; an absent field is `null`) stores
///   an entry with `source: "author"`. `kind` is one of `Boolean`, `Percentage`, `Percentage2D`,
///   `Percentage3D`, `Percentage4D`, `SignedPercentage`, `SignedPercentage2D`,
///   `SignedPercentage3D`, `SignedPercentage4D`, `CartesianPlane`, `Misc`, `PoseEstimation`;
///   `frame` is `Absolute` or `Incremental`; `positioning` is `Linear` or `Fractional`; `signed`
///   is a boolean. `source` is assigned by the server and is rejected in the request.
/// * `null` clears the area's author entry; FEAGI then derives the entry from the port's wiring
///   again. A `wiring` entry or a missing entry is left as it is.
///
/// The area must be a designated input or output of the region after the same request, else 409.
/// An unknown field, a value outside the vocabulary or a key that is not a cortical id is 400.
/// An author entry is never overwritten by wiring. Undesignating the area, or removing it from
/// the region, drops its entry.
#[utoipa::path(
    put,
    path = "/v1/region/region",
    tag = "region",
    request_body(
        content = HashMap<String, serde_json::Value>,
        description = "region_id plus the properties to update; see the endpoint description for port_encoding",
        example = json!({
            "region_id": "00000000-0000-0000-0000-000000000000",
            "port_encoding": {
                "X19fcG93ZXI=": {
                    "kind": "SignedPercentage",
                    "signed": true,
                    "frame": "Absolute",
                    "positioning": "Fractional"
                },
                "X19fcGFpbl8=": null
            }
        })
    ),
    responses(
        (status = 200, description = "Brain region updated", body = HashMap<String, String>),
        (status = 400, description = "Invalid input, including an invalid port_encoding entry"),
        (status = 404, description = "Region not found"),
        (status = 409, description = "port_encoding set for an area that is not a designated port of the region")
    )
)]
pub async fn put_region(
    State(state): State<ApiState>,
    Json(mut request): Json<HashMap<String, serde_json::Value>>,
) -> ApiResult<Json<HashMap<String, String>>> {
    let connectome_service = state.connectome_service.as_ref();

    // Extract region_id
    let region_id = request
        .get("region_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| ApiError::invalid_input("region_id required"))?
        .to_string();

    // Remove region_id from properties (it's not a property to update)
    request.remove("region_id");

    connectome_service
        .update_brain_region(&region_id, request)
        .await
        .map_err(ApiError::from)?;

    Ok(Json(HashMap::from([
        ("message".to_string(), "Brain region updated".to_string()),
        ("region_id".to_string(), region_id),
    ])))
}

/// DELETE /v1/region/region
///
/// Deletes only the region record. Its direct cortical areas and direct child regions move
/// to the deleted region's parent; no cortical area or child region is deleted. The root
/// region cannot be deleted. Body: `{"region_id": "..."}` (or `"id"`).
#[utoipa::path(delete, path = "/v1/region/region", tag = "region")]
pub async fn delete_region(
    State(state): State<ApiState>,
    Json(req): Json<HashMap<String, String>>,
) -> ApiResult<Json<HashMap<String, String>>> {
    let connectome_service = state.connectome_service.as_ref();
    let region_id = req
        .get("region_id")
        .or_else(|| req.get("id"))
        .map(String::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::invalid_input("region_id required"))?
        .to_string();

    connectome_service
        .delete_brain_region_raise_members(&region_id)
        .await
        .map_err(ApiError::from)?;

    Ok(Json(HashMap::from([
        ("message".to_string(), "Brain region deleted".to_string()),
        ("region_id".to_string(), region_id),
    ])))
}

/// POST /v1/region/clone
#[utoipa::path(post, path = "/v1/region/clone", tag = "region")]
pub async fn post_clone(
    State(state): State<ApiState>,
    Json(req): Json<HashMap<String, serde_json::Value>>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    let source_region_id = req
        .get("source_region_id")
        .or_else(|| req.get("region_id"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::invalid_input("source_region_id required"))?
        .to_string();

    let region_name = req
        .get("region_name")
        .or_else(|| req.get("title"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::invalid_input("region_name required"))?
        .to_string();

    // Root region must never be cloneable.
    let source_region = state
        .connectome_service
        .get_brain_region(&source_region_id)
        .await
        .map_err(ApiError::from)?;
    if source_region.parent_id.is_none() {
        return Err(ApiError::forbidden(
            "Root region cannot be cloned. Only non-root regions are cloneable.",
        ));
    }

    // Export selected non-root region subtree as genome JSON (equivalent to download_region payload).
    let exported_json = state
        .genome_service
        .export_region_genome(source_region_id)
        .await
        .map_err(ApiError::from)?;

    // Apply requested clone title so pending amalgamation is named exactly like export+reimport flow.
    let mut exported_value: serde_json::Value = serde_json::from_str(&exported_json)
        .map_err(|e| ApiError::internal(format!("Exported region JSON is invalid: {}", e)))?;
    if let Some(obj) = exported_value.as_object_mut() {
        obj.insert(
            "genome_title".to_string(),
            serde_json::Value::String(region_name.clone()),
        );
    }
    let updated_exported_json = serde_json::to_string(&exported_value).map_err(|e| {
        ApiError::internal(format!("Failed to serialize cloned region JSON: {}", e))
    })?;

    let (amalgamation_id, circuit_size) =
        queue_amalgamation_from_genome_json_str(&state, updated_exported_json)?;

    Ok(Json(HashMap::from([
        (
            "message".to_string(),
            serde_json::Value::String("Region clone queued".to_string()),
        ),
        (
            "amalgamation_id".to_string(),
            serde_json::Value::String(amalgamation_id),
        ),
        ("circuit_size".to_string(), serde_json::json!(circuit_size)),
    ])))
}

/// PUT /v1/region/relocate_members
///
/// Body: `{ "<region or cortical area id>": { "parent_region_id"?, "coordinate_2d"?, "coordinate_3d"? } }`.
/// With `parent_region_id` the object (region or cortical area) moves into that region through the
/// membership rule: ports that move are re-marked on the new region (see `notices` in the reply),
/// and a move that would add mappings crossing a region edge outside its ports is refused (409).
/// `violations` lists any that already existed.
#[utoipa::path(put, path = "/v1/region/relocate_members", tag = "region")]
pub async fn put_relocate_members(
    State(state): State<ApiState>,
    Json(request): Json<HashMap<String, serde_json::Value>>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    let connectome_service = state.connectome_service.as_ref();

    if request.is_empty() {
        return Err(ApiError::invalid_input("Request cannot be empty"));
    }

    // Moves grouped by target region: (areas, regions).
    let mut moves: HashMap<String, (Vec<String>, Vec<String>)> = HashMap::new();
    let mut coordinate_updates: Vec<(String, HashMap<String, serde_json::Value>)> = Vec::new();
    let mut updated: Vec<String> = Vec::new();

    for (object_id, payload) in &request {
        let payload_obj = payload.as_object().ok_or_else(|| {
            ApiError::invalid_input(format!("Entry '{}' must be an object", object_id))
        })?;
        let is_region = connectome_service
            .brain_region_exists(object_id)
            .await
            .map_err(ApiError::from)?;

        if let Some(target) = payload_obj
            .get("parent_region_id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            let entry = moves.entry(target.to_string()).or_default();
            if is_region {
                entry.1.push(object_id.clone());
            } else {
                entry.0.push(object_id.clone());
            }
            updated.push(object_id.clone());
        }

        if is_region {
            let mut properties: HashMap<String, serde_json::Value> = HashMap::new();
            if let Some(value) = payload_obj
                .get("coordinate_2d")
                .or_else(|| payload_obj.get("coordinates_2d"))
            {
                properties.insert("coordinate_2d".to_string(), value.clone());
            }
            if let Some(value) = payload_obj
                .get("coordinate_3d")
                .or_else(|| payload_obj.get("coordinates_3d"))
            {
                properties.insert("coordinate_3d".to_string(), value.clone());
            }
            if properties.is_empty() && !payload_obj.contains_key("parent_region_id") {
                return Err(ApiError::invalid_input(format!(
                    "Region '{}' has no supported properties to update",
                    object_id
                )));
            }
            if !properties.is_empty() {
                coordinate_updates.push((object_id.clone(), properties));
                if !updated.contains(object_id) {
                    updated.push(object_id.clone());
                }
            }
        } else if !payload_obj.contains_key("parent_region_id") {
            return Err(ApiError::invalid_input(format!(
                "Entry '{}' is not a brain region and has no parent_region_id",
                object_id
            )));
        }
    }

    let mut notices: Vec<String> = Vec::new();
    let mut violations: Vec<serde_json::Value> = Vec::new();
    for (target, (areas, regions)) in moves {
        let report = connectome_service
            .change_region_membership(areas, regions, &target)
            .await
            .map_err(ApiError::from)?;
        notices.extend(report.notices);
        violations.extend(report.violations);
    }
    for (region_id, properties) in coordinate_updates {
        connectome_service
            .update_brain_region(&region_id, properties)
            .await
            .map_err(ApiError::from)?;
    }

    Ok(Json(HashMap::from([
        (
            "message".to_string(),
            serde_json::json!(format!("Updated {} objects", updated.len())),
        ),
        (
            "region_ids".to_string(),
            serde_json::json!(updated.join(", ")),
        ),
        ("notices".to_string(), serde_json::json!(notices)),
        ("violations".to_string(), serde_json::json!(violations)),
    ])))
}

/// DELETE /v1/region/region_and_members
///
/// Deletes the region, all of its descendant regions, and every cortical area inside them.
/// The root region cannot be deleted. Body: `{"region_id": "..."}` (or `"id"`).
#[utoipa::path(delete, path = "/v1/region/region_and_members", tag = "region")]
pub async fn delete_region_and_members(
    State(state): State<ApiState>,
    Json(req): Json<HashMap<String, String>>,
) -> ApiResult<Json<HashMap<String, String>>> {
    let connectome_service = state.connectome_service.as_ref();
    let region_id = req
        .get("region_id")
        .or_else(|| req.get("id"))
        .map(String::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::invalid_input("region_id required"))?
        .to_string();

    connectome_service
        .delete_brain_region(&region_id)
        .await
        .map_err(ApiError::from)?;

    Ok(Json(HashMap::from([
        (
            "message".to_string(),
            "Brain region and its members deleted".to_string(),
        ),
        ("region_id".to_string(), region_id),
    ])))
}

/// GET /v1/region/regions
/// Get list of all brain region IDs
#[utoipa::path(
    get,
    path = "/v1/region/regions",
    tag = "region",
    responses(
        (status = 200, description = "List of region IDs", body = Vec<String>)
    )
)]
pub async fn get_regions(State(state): State<ApiState>) -> ApiResult<Json<Vec<String>>> {
    let connectome_service = state.connectome_service.as_ref();

    let regions = connectome_service
        .list_brain_regions()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to list regions: {}", e)))?;

    let region_ids: Vec<String> = regions.iter().map(|r| r.region_id.clone()).collect();
    Ok(Json(region_ids))
}

/// GET /v1/region/region_titles
/// Get mapping of region IDs to titles
#[utoipa::path(
    get,
    path = "/v1/region/region_titles",
    tag = "region",
    responses(
        (status = 200, description = "Region ID to title mapping", body = HashMap<String, String>)
    )
)]
pub async fn get_region_titles(
    State(state): State<ApiState>,
) -> ApiResult<Json<HashMap<String, String>>> {
    let connectome_service = state.connectome_service.as_ref();

    let regions = connectome_service
        .list_brain_regions()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to list regions: {}", e)))?;

    let mut titles = HashMap::new();
    for region in regions {
        titles.insert(region.region_id.clone(), region.name.clone());
    }

    Ok(Json(titles))
}

/// GET /v1/region/region/{region_id}
/// Get detailed properties for a specific brain region
#[utoipa::path(
    get,
    path = "/v1/region/region/{region_id}",
    tag = "region",
    params(
        ("region_id" = String, Path, description = "Brain region ID")
    ),
    responses(
        (status = 200, description = "Region properties", body = HashMap<String, serde_json::Value>),
        (status = 404, description = "Region not found")
    )
)]
pub async fn get_region_detail(
    State(state): State<ApiState>,
    Path(region_id): Path<String>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    let connectome_service = state.connectome_service.as_ref();

    let region = connectome_service
        .get_brain_region(&region_id)
        .await
        .map_err(|e| ApiError::not_found("region", &e.to_string()))?;

    // Extract coordinate_3d from properties (set by smart positioning in neuroembryogenesis)
    let coordinate_3d = region
        .properties
        .get("coordinate_3d")
        .and_then(|v| v.as_array())
        .and_then(|arr| {
            if arr.len() >= 3 {
                Some(serde_json::json!([arr[0], arr[1], arr[2]]))
            } else {
                None
            }
        })
        .unwrap_or_else(|| serde_json::json!([0, 0, 0]));

    // Extract coordinate_2d from properties
    let coordinate_2d = region
        .properties
        .get("coordinate_2d")
        .and_then(|v| v.as_array())
        .and_then(|arr| {
            if arr.len() >= 2 {
                Some(serde_json::json!([arr[0], arr[1]]))
            } else {
                None
            }
        })
        .unwrap_or_else(|| serde_json::json!([0, 0]));

    let description = region_description_from_properties(&region.properties);

    let mut response = HashMap::new();
    response.insert("region_id".to_string(), serde_json::json!(region.region_id));
    response.insert("title".to_string(), serde_json::json!(region.name));
    response.insert("description".to_string(), serde_json::json!(description));
    response.insert("coordinate_2d".to_string(), coordinate_2d);
    response.insert("coordinate_3d".to_string(), coordinate_3d);
    response.insert(
        "areas".to_string(),
        serde_json::json!(region.cortical_areas),
    );
    response.insert(
        "regions".to_string(),
        serde_json::json!(region.child_regions),
    );
    response.insert(
        "parent_region_id".to_string(),
        serde_json::json!(region.parent_id),
    );
    let all_regions = connectome_service
        .list_brain_regions()
        .await
        .map_err(ApiError::from)?;
    let effective_ports = EffectivePorts::new(&all_regions);
    response.insert(
        PORT_ENCODING_KEY.to_string(),
        port_encoding_read_through(&all_regions, &effective_ports, &region.region_id),
    );

    Ok(Json(response))
}

/// PUT /v1/region/change_region_parent
/// Change the parent of a brain region
#[utoipa::path(
    put,
    path = "/v1/region/change_region_parent",
    tag = "region",
    responses(
        (status = 200, description = "Parent changed (reply has notices and violations)", body = HashMap<String, serde_json::Value>),
        (status = 409, description = "The move would add mappings that cross a region edge outside its ports")
    )
)]
pub async fn put_change_region_parent(
    State(state): State<ApiState>,
    Json(request): Json<HashMap<String, String>>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    let region_id = request_value(&request, &["region_id", "id"])
        .ok_or_else(|| ApiError::invalid_input("region_id required"))?;
    let parent = request_value(
        &request,
        &["parent_region_id", "new_parent_region_id", "new_parent_id"],
    )
    .ok_or_else(|| ApiError::invalid_input("parent_region_id required"))?;
    move_response(
        state
            .connectome_service
            .change_region_membership(Vec::new(), vec![region_id], &parent)
            .await
            .map_err(ApiError::from)?,
        "Region parent changed",
    )
}

/// PUT /v1/region/change_cortical_area_region
/// Move a cortical area into another brain region (mappings are kept; the board rule applies).
/// Body: `{ "cortical_area_id": "...", "region_id": "..." }`. The reply carries `notices`
/// (ports re-marked) and `violations` (pre-existing ones); a move that adds violations is 409.
#[utoipa::path(
    put,
    path = "/v1/region/change_cortical_area_region",
    tag = "region",
    responses(
        (status = 200, description = "Association changed", body = HashMap<String, serde_json::Value>),
        (status = 409, description = "The move would add mappings that cross a region edge outside its ports")
    )
)]
pub async fn put_change_cortical_area_region(
    State(state): State<ApiState>,
    Json(request): Json<HashMap<String, String>>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    let area = request_value(
        &request,
        &["cortical_area_id", "cortical_id", "area_id", "id"],
    )
    .ok_or_else(|| ApiError::invalid_input("cortical_area_id required"))?;
    let region = request_value(
        &request,
        &["region_id", "new_region_id", "parent_region_id"],
    )
    .ok_or_else(|| ApiError::invalid_input("region_id required"))?;
    move_response(
        state
            .connectome_service
            .change_region_membership(vec![area], Vec::new(), &region)
            .await
            .map_err(ApiError::from)?,
        "Cortical area moved",
    )
}

fn request_value(request: &HashMap<String, String>, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|k| request.get(*k))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn move_response(
    report: feagi_services::types::MembershipReport,
    message: &str,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    Ok(Json(HashMap::from([
        ("message".to_string(), serde_json::json!(message)),
        ("notices".to_string(), serde_json::json!(report.notices)),
        (
            "violations".to_string(),
            serde_json::json!(report.violations),
        ),
    ])))
}

/// Effective designated ports of every region: the listed ids that are members of the region, or
/// that a direct child region has as a port on the same side (an exported port; chains upward).
/// Ids keep the order of the stored list. Entries that are neither are dropped.
pub(crate) struct EffectivePorts {
    inputs: HashMap<String, Vec<String>>,
    outputs: HashMap<String, Vec<String>>,
}

impl EffectivePorts {
    pub(crate) fn new(regions: &[feagi_services::types::BrainRegionInfo]) -> Self {
        let by_id: HashMap<&str, &feagi_services::types::BrainRegionInfo> =
            regions.iter().map(|r| (r.region_id.as_str(), r)).collect();
        let mut ports = Self {
            inputs: HashMap::new(),
            outputs: HashMap::new(),
        };
        for region in regions {
            ports.fill(&region.region_id, &by_id);
        }
        ports
    }

    fn fill(
        &mut self,
        region_id: &str,
        by_id: &HashMap<&str, &feagi_services::types::BrainRegionInfo>,
    ) {
        if self.inputs.contains_key(region_id) {
            return;
        }
        let Some(region) = by_id.get(region_id) else {
            return;
        };
        for child in &region.child_regions {
            self.fill(child, by_id);
        }
        let members: std::collections::HashSet<&str> =
            region.cortical_areas.iter().map(String::as_str).collect();
        let list = |key: &str| -> Vec<String> {
            region
                .properties
                .get(key)
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default()
        };
        let keep = |ids: Vec<String>, input: bool, me: &Self| -> Vec<String> {
            ids.into_iter()
                .filter(|id| {
                    members.contains(id.as_str())
                        || region.child_regions.iter().any(|c| {
                            let side = if input { &me.inputs } else { &me.outputs };
                            side.get(c).is_some_and(|v| v.contains(id))
                        })
                })
                .collect()
        };
        let inputs = keep(list("designated_inputs"), true, self);
        let outputs = keep(list("designated_outputs"), false, self);
        self.inputs.insert(region_id.to_string(), inputs);
        self.outputs.insert(region_id.to_string(), outputs);
    }

    pub(crate) fn inputs(&self, region_id: &str) -> Vec<String> {
        self.inputs.get(region_id).cloned().unwrap_or_default()
    }

    pub(crate) fn outputs(&self, region_id: &str) -> Vec<String> {
        self.outputs.get(region_id).cloned().unwrap_or_default()
    }

    fn has_port(&self, region_id: &str, id: &str) -> bool {
        self.inputs
            .get(region_id)
            .is_some_and(|v| v.iter().any(|x| x == id))
            || self
                .outputs
                .get(region_id)
                .is_some_and(|v| v.iter().any(|x| x == id))
    }
}

/// `port_encoding` of a region for a read response, with exported ports read through to the
/// entry stored on the owning child region (one entry per port, never stored twice).
pub(crate) fn port_encoding_read_through(
    regions: &[feagi_services::types::BrainRegionInfo],
    ports: &EffectivePorts,
    region_id: &str,
) -> serde_json::Value {
    let by_id: HashMap<&str, &feagi_services::types::BrainRegionInfo> =
        regions.iter().map(|r| (r.region_id.as_str(), r)).collect();
    let Some(region) = by_id.get(region_id) else {
        return serde_json::json!({});
    };
    let mut entries = match port_encoding_json(&region.properties, &region.cortical_areas) {
        serde_json::Value::Object(map) => map,
        _ => serde_json::Map::new(),
    };
    fn owner_entry(
        by_id: &HashMap<&str, &feagi_services::types::BrainRegionInfo>,
        ports: &EffectivePorts,
        region_id: &str,
        id: &str,
    ) -> Option<serde_json::Value> {
        let region = by_id.get(region_id)?;
        if region.cortical_areas.iter().any(|a| a == id) {
            return region
                .properties
                .get(PORT_ENCODING_KEY)
                .and_then(|v| v.as_object())
                .and_then(|m| m.get(id))
                .cloned();
        }
        region
            .child_regions
            .iter()
            .filter(|c| ports.has_port(c, id))
            .find_map(|c| owner_entry(by_id, ports, c, id))
    }
    let exported: Vec<String> = ports
        .inputs(region_id)
        .into_iter()
        .chain(ports.outputs(region_id))
        .filter(|id| !region.cortical_areas.contains(id))
        .collect();
    for id in exported {
        if let Some(entry) = owner_entry(&by_id, ports, region_id, &id) {
            entries.insert(id, entry);
        }
    }
    serde_json::Value::Object(entries)
}

/// The region's `port_encoding` for a read response: `{ "<area id>": { kind, signed, frame,
/// positioning, source } }`, limited to current members of the region. `{}` when it has none.
pub(crate) fn port_encoding_json(
    properties: &HashMap<String, serde_json::Value>,
    members: &[String],
) -> serde_json::Value {
    let entries: serde_json::Map<String, serde_json::Value> = properties
        .get(PORT_ENCODING_KEY)
        .and_then(|value| value.as_object())
        .map(|object| {
            object
                .iter()
                .filter(|(area_id, _)| members.contains(area_id))
                .map(|(area_id, entry)| (area_id.clone(), entry.clone()))
                .collect()
        })
        .unwrap_or_default();
    serde_json::Value::Object(entries)
}

/// Plain-text region purpose from genome `properties.description`.
/// Missing, null, or non-string values are an empty string (no invented text).
fn region_description_from_properties(properties: &HashMap<String, serde_json::Value>) -> String {
    properties
        .get("description")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::{port_encoding_json, region_description_from_properties};
    use std::collections::HashMap;

    #[test]
    fn port_encoding_json_is_empty_object_when_absent() {
        assert_eq!(
            port_encoding_json(&HashMap::new(), &["area_a".to_string()]),
            serde_json::json!({})
        );
    }

    #[test]
    fn port_encoding_json_keeps_only_member_areas() {
        let entry = serde_json::json!({
            "kind": "Boolean", "signed": false, "frame": null, "positioning": null,
            "source": "wiring"
        });
        let mut properties = HashMap::new();
        properties.insert(
            "port_encoding".to_string(),
            serde_json::json!({ "area_a": entry.clone(), "gone_b": entry.clone() }),
        );
        assert_eq!(
            port_encoding_json(&properties, &["area_a".to_string()]),
            serde_json::json!({ "area_a": entry })
        );
    }

    #[test]
    fn description_from_string_property() {
        let mut properties = HashMap::new();
        properties.insert(
            "description".to_string(),
            serde_json::json!("Visual scanning circuit"),
        );
        assert_eq!(
            region_description_from_properties(&properties),
            "Visual scanning circuit"
        );
    }

    #[test]
    fn description_from_missing_property_is_empty() {
        let properties = HashMap::new();
        assert_eq!(region_description_from_properties(&properties), "");
    }

    #[test]
    fn description_from_null_property_is_empty() {
        let mut properties = HashMap::new();
        properties.insert("description".to_string(), serde_json::Value::Null);
        assert_eq!(region_description_from_properties(&properties), "");
    }
}
