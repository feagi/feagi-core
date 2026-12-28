//! `feagi-trainer` CLI: `run --config <path> [--agent-uuid <uuid>] [--out <path>]` and `versions` (default).
//! Endpoints come from the environment so they never enter run provenance.

use std::error::Error;

use feagi_trainer::contracts::{dataset_manifest, evaluation_spec, ir_sample, prediction_record, run_spec, run_summary, scorecard};
use feagi_trainer::plugins::DatasetSource;
use feagi_trainer::run_config::{DatasetAdapterConfig, RunConfig};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("run") => {
            if let Err(error) = run(&args[2..]) {
                eprintln!("error: {error}");
                std::process::exit(1);
            }
        }
        Some("versions") | None => print_versions(),
        Some(other) => {
            eprintln!("unknown command '{other}'");
            print_usage();
            std::process::exit(2);
        }
    }
}

/// Executes the `run` subcommand: load + validate + plan + execute.
fn run(args: &[String]) -> Result<(), Box<dyn Error>> {
    let RunArgs { config_path, out_path, agent_uuid } = parse_run_args(args)?;

    let json = std::fs::read_to_string(&config_path)?;
    let config = RunConfig::from_json(&json)?;
    config.validate_supported()?;
    // The argument goes before the configuration
    let agent_uuid = agent_uuid.or_else(|| config.agent_uuid.clone());

    let source = match &config.dataset.adapter {
        DatasetAdapterConfig::Tabular(_) => DatasetSource {
            uri: config.dataset.path.clone(),
            bytes: std::fs::read(&config.dataset.path)?,
        },
        DatasetAdapterConfig::ImageFolder(_)
        | DatasetAdapterConfig::ImageClassification(_)
        | DatasetAdapterConfig::TimeSeries(_)
        | DatasetAdapterConfig::Hillenbrand(_) => DatasetSource {
            uri: config.dataset.path.clone(),
            bytes: Vec::new(),
        },
    };
    let (manifest, samples) = config.plan(&source)?;
    eprintln!("planned {} sample(s) for split '{}'", samples.len(), config.run_spec.split_id.0);

    execute(&config, &manifest, &samples, out_path.as_deref(), agent_uuid.as_deref())
}

struct RunArgs {
    config_path: String,
    out_path: Option<String>,
    agent_uuid: Option<String>,
}

/// Parses `--config <path>` (required), `--agent-uuid <uuid>` and `--out <path>` (optional).
fn parse_run_args(args: &[String]) -> Result<RunArgs, Box<dyn Error>> {
    let mut agent_uuid: Option<String> = None;
    let mut config_path: Option<String> = None;
    let mut out_path: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--config" => {
                config_path = Some(args.get(i + 1).ok_or("--config requires a path argument")?.clone());
                i += 2;
            }
            "--out" => {
                out_path = Some(args.get(i + 1).ok_or("--out requires a path argument")?.clone());
                i += 2;
            }
            "--agent-uuid" => {
                agent_uuid = Some(args.get(i + 1).ok_or("--agent-uuid requires a UUID argument")?.clone());
                i += 2;
            }
            other => return Err(format!("unexpected argument '{other}'").into()),
        }
    }
    let config_path = config_path.ok_or("missing required --config <path>")?;
    Ok(RunArgs { config_path, out_path, agent_uuid })
}

/// Runs a rollout against a live FEAGI and writes the scorecard; endpoint and burst rate come from the environment.
#[cfg(feature = "remote-runtime")]
fn execute(
    config: &RunConfig,
    manifest: &feagi_trainer::contracts::DatasetManifest,
    samples: &feagi_trainer::planned_samples::PlannedSamples,
    out_path: Option<&str>,
    agent_uuid: Option<&str>,
) -> Result<(), Box<dyn Error>> {
    use feagi_core::interop::node::agent_uuid::AgentUuidBytes;
    use feagi_trainer::run_config::RemoteConnection;

    const NO_AGENT_UUID: &str = "This run needs an agent UUID. Make one once, pass it with --agent-uuid, and use the same one every \
        time for the same units";
    let agent_uuid = AgentUuidBytes::from_uuid_text(agent_uuid.ok_or(NO_AGENT_UUID)?)
        .map_err(|_| "This isn't a valid UUID. Check that it was copied in full")?;

    const ENDPOINT_ENV: &str = "FEAGI_TRAINER_REGISTRATION_ENDPOINT";
    const BURST_HZ_ENV: &str = "FEAGI_TRAINER_BURST_HZ";

    let registration_endpoint = std::env::var(ENDPOINT_ENV).map_err(|_| format!("{ENDPOINT_ENV} must be set (e.g. ws://127.0.0.1:30001)"))?;
    let burst_raw = std::env::var(BURST_HZ_ENV).map_err(|_| format!("{BURST_HZ_ENV} must be set (FEAGI burst frequency in Hz)"))?;
    let burst_frequency_hz: f64 = burst_raw
        .trim()
        .parse()
        .map_err(|e| format!("invalid {BURST_HZ_ENV} value '{burst_raw}': {e}"))?;

    let connection = RemoteConnection {
        registration_endpoint,
        burst_frequency_hz,
    };
    let (summary, scorecard) = config.execute_remote(manifest, samples, &connection, agent_uuid)?;

    let serialized = serde_json::to_string_pretty(&scorecard)?;
    match out_path {
        Some(path) => {
            std::fs::write(path, &serialized)?;
            eprintln!("wrote scorecard to {path}");
        }
        None => println!("{serialized}"),
    }
    eprintln!(
        "run '{}' status {:?}; evaluated {} sample(s); metrics: {:?}",
        summary.run_id.0, summary.status, summary.evaluated_samples, summary.metrics
    );
    Ok(())
}

/// Without the `remote-runtime` feature there is no concrete runtime, so closed-loop execution
/// and scorecard emission are unavailable — fail explicitly rather than silently.
#[cfg(not(feature = "remote-runtime"))]
fn execute(
    _config: &RunConfig,
    _manifest: &feagi_trainer::contracts::DatasetManifest,
    _samples: &feagi_trainer::planned_samples::PlannedSamples,
    _out_path: Option<&str>,
    _agent_uuid: Option<&str>,
) -> Result<(), Box<dyn Error>> {
    Err("closed-loop execution and scorecard emission require building with \
         `--features remote-runtime` and a live FEAGI instance"
        .into())
}

fn print_usage() {
    eprintln!("usage:");
    eprintln!("  feagi-trainer run --config <path> [--agent-uuid <uuid>] [--out <path>]");
    eprintln!("  feagi-trainer versions");
}

fn print_versions() {
    println!("feagi-trainer {}", env!("CARGO_PKG_VERSION"));
    println!("contract schema versions:");
    println!("  DatasetManifest  v{}", dataset_manifest::SCHEMA_VERSION);
    println!("  IRSample         v{}", ir_sample::SCHEMA_VERSION);
    println!("  RunSpec          v{}", run_spec::SCHEMA_VERSION);
    println!("  EvaluationSpec   v{}", evaluation_spec::SCHEMA_VERSION);
    println!("  PredictionRecord v{}", prediction_record::SCHEMA_VERSION);
    println!("  RunSummary       v{}", run_summary::SCHEMA_VERSION);
    println!("  Scorecard        v{}", scorecard::SCHEMA_VERSION);
}
