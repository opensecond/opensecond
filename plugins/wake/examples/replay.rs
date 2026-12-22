//! Replays past event wakes through the gate, in shadow, and fits the cost constants.
//!
//! ```text
//! cargo run -p opensecond-plugin-wake --example replay -- wakes.json [config.json]
//! ```
//!
//! `wakes.json` is an array of [`opensecond_plugin_wake::replay::PastWake`]: each room's batch,
//! when it woke, and how the turn ended. `config.json` is a
//! [`opensecond_plugin_wake::gate::GateConfig`] (the defaults when left out). The replay runs
//! once with it, then again with the fitted cost constants, and prints both as JSON.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a command-line tool: the report on stdout, errors on stderr"
)]

use std::process::ExitCode;

use opensecond_plugin_wake::gate::GateConfig;
use opensecond_plugin_wake::replay::{PastWake, ReplayReport, replay};

fn summary(label: &str, config: &GateConfig, report: &ReplayReport) -> serde_json::Value {
    let s = &report.score;
    serde_json::json!({
        "label": label,
        "config": config,
        "baseCost": config.voc.base_cost,
        "quietHoursPenalty": config.voc.quiet_hours_penalty,
        "wakes": report.wakes,
        "noReply": report.no_reply,
        "wouldWake": s.would_wake,
        "wouldAsk": s.would_ask,
        "wouldDefer": s.would_defer,
        "wouldDrop": s.would_drop,
        "shadow": {
            "trueWakes": s.confusion.true_wakes,
            "wastedWakes": s.confusion.wasted_wakes,
            "missed": s.confusion.missed,
            "saved": s.confusion.saved,
            "precision": s.confusion.precision(),
            "recall": s.confusion.recall(),
            "randomPrecision": s.random_precision(),
        },
        "active": report.active,
        "fit": report.fit,
        "kinds": report.kinds,
    })
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(path) = args.first() else {
        eprintln!("usage: replay <wakes.json> [config.json]");
        return ExitCode::from(2);
    };
    let wakes: Vec<PastWake> = match std::fs::read_to_string(path)
        .map_err(|e| e.to_string())
        .and_then(|text| serde_json::from_str(&text).map_err(|e| e.to_string()))
    {
        Ok(wakes) => wakes,
        Err(error) => {
            eprintln!("{path}: {error}");
            return ExitCode::from(1);
        }
    };
    let config: GateConfig = match args.get(1) {
        None => GateConfig::default(),
        Some(path) => match std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|text| serde_json::from_str(&text).map_err(|e| e.to_string()))
        {
            Ok(config) => config,
            Err(error) => {
                eprintln!("{path}: {error}");
                return ExitCode::from(2);
            }
        },
    };
    let current = replay(&wakes, &config);
    let mut fitted_config = config.clone();
    if let Some(base) = current.fit.base_cost {
        fitted_config.voc.base_cost = base;
    }
    if let Some(quiet) = current.fit.quiet_hours_penalty {
        fitted_config.voc.quiet_hours_penalty = quiet;
    }
    let fitted = replay(&wakes, &fitted_config);
    let out = serde_json::json!({
        "current": summary("current", &config, &current),
        "fitted": summary("fitted", &fitted_config, &fitted),
    });
    match serde_json::to_string_pretty(&out) {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(1)
        }
    }
}
