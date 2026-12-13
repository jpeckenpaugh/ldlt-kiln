//! `kiln` CLI entrypoint.

use ldlt_kiln::build::execute_build;
use ldlt_kiln::manifest::Recipe;
use ldlt_kiln::mission::run_missions;
use ldlt_kiln::replay::{parse_fixture_json, replay_fixture};
use ldlt_kiln::run::execute_run;
use ldlt_kiln::serve::serve;
use ldlt_kiln::verify::verify_fixture;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const DEFAULT_RECIPE: &str = "recipes/checkers-demo.toml";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || args[0] == "--help" || args[0] == "-h" {
        print_usage();
        return ExitCode::SUCCESS;
    }
    if args[0] == "--version" || args[0] == "-V" {
        println!("kiln {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    match args[0].as_str() {
        "build" => cmd_build(&args[1..]),
        "run" => cmd_run(&args[1..]),
        "replay" => cmd_replay(&args[1..]),
        "verify" => cmd_verify(&args[1..]),
        "serve" => cmd_serve(&args[1..]),
        "mission" => cmd_mission(&args[1..]),
        other => {
            eprintln!("error: unknown subcommand `{other}`");
            print_usage();
            ExitCode::from(2)
        }
    }
}

fn cmd_build(args: &[String]) -> ExitCode {
    let mut recipe_path = PathBuf::from(DEFAULT_RECIPE);
    let mut target = "wasm32-unknown-unknown".to_string();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--recipe" if i + 1 < args.len() => {
                recipe_path = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--target" if i + 1 < args.len() => {
                target = args[i + 1].clone();
                i += 2;
            }
            other => {
                eprintln!("error: unexpected argument `{other}`");
                return ExitCode::from(2);
            }
        }
    }

    let recipe = match Recipe::from_file(&recipe_path) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    };
    match execute_build(&recipe, &target) {
        Ok(report) => {
            println!("{}", report.to_json());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(1)
        }
    }
}

fn cmd_run(args: &[String]) -> ExitCode {
    let mut recipe_path = PathBuf::from(DEFAULT_RECIPE);
    let mut host = "terminal".to_string();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--recipe" if i + 1 < args.len() => {
                recipe_path = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--host" if i + 1 < args.len() => {
                host = args[i + 1].clone();
                i += 2;
            }
            other => {
                eprintln!("error: unexpected argument `{other}`");
                return ExitCode::from(2);
            }
        }
    }

    let recipe = match Recipe::from_file(&recipe_path) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    };
    let base_dir = Path::new(".");
    match execute_run(&recipe, &host, base_dir) {
        Ok(report) => {
            println!("{}", report.to_json());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(1)
        }
    }
}

fn cmd_replay(args: &[String]) -> ExitCode {
    if args.len() != 1 {
        eprintln!("error: usage: kiln replay <fixture.json>");
        return ExitCode::from(2);
    }
    match replay_fixture(Path::new(&args[0])) {
        Ok(report) => {
            println!("{}", report.to_json());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(1)
        }
    }
}

fn cmd_verify(args: &[String]) -> ExitCode {
    let mut recipe_path = PathBuf::from(DEFAULT_RECIPE);
    let mut targets = vec!["native".to_string(), "wasm".to_string()];
    let mut fixture_override: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--recipe" if i + 1 < args.len() => {
                recipe_path = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--targets" if i + 1 < args.len() => {
                targets = args[i + 1]
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                i += 2;
            }
            "--fixture" if i + 1 < args.len() => {
                fixture_override = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            other => {
                eprintln!("error: unexpected argument `{other}`");
                return ExitCode::from(2);
            }
        }
    }

    let fixture_path = match fixture_override {
        Some(p) => p,
        None => match Recipe::from_file(&recipe_path) {
            Ok(r) => PathBuf::from(r.verification_scenario),
            Err(e) => {
                eprintln!("error: {e}");
                return ExitCode::from(1);
            }
        },
    };

    let content = match fs::read_to_string(&fixture_path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: failed to read {}: {e}", fixture_path.display());
            return ExitCode::from(1);
        }
    };
    let fixture = match parse_fixture_json(&content) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    };

    match verify_fixture(&fixture, &targets) {
        Ok(report) => {
            println!("{}", report.to_json());
            ExitCode::SUCCESS
        }
        Err(mismatch) => {
            eprintln!("error: {mismatch}");
            println!("{}", mismatch.to_json());
            ExitCode::from(1)
        }
    }
}

fn cmd_serve(args: &[String]) -> ExitCode {
    let mut port: u16 = 8080;
    let mut fixtures_dir = PathBuf::from("fixtures");
    let mut web_dir = PathBuf::from("../ldlt-brix/web");
    let mut wasm_path =
        PathBuf::from("../ldlt-brix/target/wasm32-unknown-unknown/release/ldlt_brix_web.wasm");
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--port" if i + 1 < args.len() => {
                port = match args[i + 1].parse::<u16>() {
                    Ok(p) => p,
                    Err(_) => {
                        eprintln!("error: invalid port `{}`", args[i + 1]);
                        return ExitCode::from(2);
                    }
                };
                i += 2;
            }
            "--fixtures" if i + 1 < args.len() => {
                fixtures_dir = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--web-dir" if i + 1 < args.len() => {
                web_dir = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--wasm" if i + 1 < args.len() => {
                wasm_path = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            other => {
                eprintln!("error: unexpected argument `{other}`");
                return ExitCode::from(2);
            }
        }
    }

    if let Err(e) = serve(port, &fixtures_dir, &web_dir, &wasm_path) {
        eprintln!("error: {e}");
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

fn cmd_mission(args: &[String]) -> ExitCode {
    let mut mission_path: Option<PathBuf> = None;
    let mut wasm_path: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--wasm" if i + 1 < args.len() => {
                wasm_path = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            arg if !arg.starts_with('-') && mission_path.is_none() => {
                mission_path = Some(PathBuf::from(arg));
                i += 1;
            }
            other => {
                eprintln!("error: unexpected argument `{other}`");
                return ExitCode::from(2);
            }
        }
    }

    let Some(path) = mission_path else {
        eprintln!("error: missing <path> argument for `kiln mission`");
        return ExitCode::from(2);
    };

    match run_missions(&path, wasm_path.as_deref()) {
        Ok(reports) => {
            let mut total_failed = 0usize;
            for r in &reports {
                let status = if r.asserts_failed == 0 {
                    "PASS"
                } else {
                    "FAIL"
                };
                println!(
                    "[{status}] {} ({} steps, {} passed, {} failed)",
                    r.id, r.steps_executed, r.asserts_passed, r.asserts_failed
                );
                for f in &r.failures {
                    eprintln!("  - {f}");
                }
                total_failed += r.asserts_failed;
            }
            if total_failed > 0 {
                ExitCode::from(1)
            } else {
                println!("All {} mission(s) passed.", reports.len());
                ExitCode::SUCCESS
            }
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(1)
        }
    }
}

fn print_usage() {
    println!(
        "kiln {} - Lodolite Kiln CLI\n\n\
         USAGE:\n\
         \tkiln build [--recipe <path>] [--target <triple>]\n\
         \tkiln run [--recipe <path>] [--host <host>]\n\
         \tkiln replay <fixture.json>\n\
         \tkiln verify [--recipe <path>] [--targets native,wasm] [--fixture <path>]\n\
         \tkiln serve [--port <port>] [--fixtures <dir>] [--web-dir <dir>] [--wasm <path>]\n\
         \tkiln mission <path> [--wasm <path>]",
        env!("CARGO_PKG_VERSION")
    );
}
