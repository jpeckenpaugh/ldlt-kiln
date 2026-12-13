//! Behavioral verification and divergence reporting.

use crate::replay::{CheckersFixture, ReplayReport};
use std::fmt;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use wasmtime::{Engine, Instance, Module, Store};

/// A verification mismatch between expected and observed state digests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyMismatch {
    pub fixture_id: String,
    pub target: String,
    pub step: usize,
    pub expected: String,
    pub observed: String,
}

impl VerifyMismatch {
    /// Render the mismatch as a machine-readable JSON string.
    pub fn to_json(&self) -> String {
        format!(
            "{{\"command\":\"verify\",\"status\":\"mismatch\",\"fixture_id\":\"{}\",\"target\":\"{}\",\"step\":{},\"expected\":\"{}\",\"observed\":\"{}\"}}",
            self.fixture_id, self.target, self.step, self.expected, self.observed
        )
    }
}

impl fmt::Display for VerifyMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "verification mismatch in fixture `{}` on target `{}` at step {}: expected `{}`, observed `{}`",
            self.fixture_id, self.target, self.step, self.expected, self.observed
        )
    }
}

/// Successful verification report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyReport {
    pub fixture_id: String,
    pub targets: Vec<String>,
    pub steps_verified: usize,
    pub final_digest: String,
}

impl VerifyReport {
    /// Render the verification report as a machine-readable JSON string.
    pub fn to_json(&self) -> String {
        let targets: Vec<String> = self.targets.iter().map(|t| format!("\"{t}\"")).collect();
        format!(
            "{{\"command\":\"verify\",\"status\":\"ok\",\"fixture_id\":\"{}\",\"targets\":[{}],\"steps_verified\":{},\"final_digest\":\"{}\"}}",
            self.fixture_id,
            targets.join(","),
            self.steps_verified,
            self.final_digest
        )
    }
}

fn is_supported_target(target: &str) -> bool {
    matches!(target, "native" | "wasm" | "wasm32-unknown-unknown")
}

fn discover_brix_dir() -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("LDLT_BRIX_DIR") {
        let path = PathBuf::from(dir);
        if path.join("Cargo.toml").is_file() {
            return Ok(path);
        }
        return Err(format!(
            "LDLT_BRIX_DIR `{}` does not contain Cargo.toml",
            path.display()
        ));
    }
    let candidates = [
        PathBuf::from("../ldlt-brix"),
        PathBuf::from("../../ldlt-brix"),
        PathBuf::from("../../../ldlt-brix"),
    ];
    for candidate in &candidates {
        if candidate.join("Cargo.toml").is_file() {
            return Ok(candidate.clone());
        }
    }
    Err("could not locate ldlt-brix checkout; set LDLT_BRIX_DIR".to_string())
}

fn discover_wasm_path() -> Result<PathBuf, String> {
    if let Some(p) = std::env::var_os("LDLT_BRIX_WASM") {
        let path = PathBuf::from(p);
        if path.is_file() {
            return Ok(path);
        }
        return Err(format!(
            "LDLT_BRIX_WASM `{}` does not exist",
            path.display()
        ));
    }
    if let Some(dir) = std::env::var_os("LDLT_BRIX_DIR") {
        let candidate =
            PathBuf::from(dir).join("target/wasm32-unknown-unknown/release/ldlt_brix_web.wasm");
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    let candidates = [
        PathBuf::from("target/wasm32-unknown-unknown/release/ldlt_brix_web.wasm"),
        PathBuf::from("../ldlt-brix/target/wasm32-unknown-unknown/release/ldlt_brix_web.wasm"),
        PathBuf::from("../../ldlt-brix/target/wasm32-unknown-unknown/release/ldlt_brix_web.wasm"),
        PathBuf::from(
            "../../../ldlt-brix/target/wasm32-unknown-unknown/release/ldlt_brix_web.wasm",
        ),
    ];
    for candidate in &candidates {
        if candidate.is_file() {
            return Ok(candidate.clone());
        }
    }
    Err("could not locate ldlt_brix_web.wasm; set LDLT_BRIX_WASM".to_string())
}

fn expected_wasm_sha256_from_env() -> Result<Option<String>, String> {
    if let Ok(val) = std::env::var("LDLT_BRIX_WASM_SHA256") {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return Ok(Some(trimmed.to_ascii_lowercase()));
        }
    }
    if let Ok(manifest_path) = std::env::var("LDLT_BRIX_BUILD_MANIFEST") {
        let trimmed_path = manifest_path.trim();
        if !trimmed_path.is_empty() {
            let content = std::fs::read_to_string(trimmed_path).map_err(|e| {
                format!("failed to read LDLT_BRIX_BUILD_MANIFEST `{trimmed_path}`: {e}")
            })?;
            let parsed: serde_json::Value = serde_json::from_str(&content).map_err(|e| {
                format!("invalid JSON in LDLT_BRIX_BUILD_MANIFEST `{trimmed_path}`: {e}")
            })?;
            let sha = parsed
                .get("sha256")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    format!("LDLT_BRIX_BUILD_MANIFEST `{trimmed_path}` missing `sha256`")
                })?;
            return Ok(Some(sha.trim().to_ascii_lowercase()));
        }
    }
    Ok(None)
}

fn run_wasm_verify(
    fixture: &CheckersFixture,
    expected_sha256: Option<&str>,
) -> Result<ReplayReport, String> {
    let wasm_path = discover_wasm_path()?;
    let bytes = std::fs::read(&wasm_path)
        .map_err(|e| format!("failed to read {}: {e}", wasm_path.display()))?;

    let expected_hash = match expected_sha256 {
        Some(h) => Some(h.trim().to_ascii_lowercase()),
        None => expected_wasm_sha256_from_env()?,
    };
    if let Some(expected) = expected_hash {
        let actual = crate::package::sha256_hex(&bytes);
        if actual != expected {
            return Err(format!(
                "wasm sha256 mismatch for {}: expected `{expected}`, observed `{actual}`",
                wasm_path.display()
            ));
        }
    }

    let engine = Engine::default();
    let module = Module::new(&engine, &bytes)
        .map_err(|e| format!("failed to load {}: {e}", wasm_path.display()))?;
    run_wasm_module_verify(&engine, &module, fixture)
}

fn run_wasm_module_verify(
    engine: &Engine,
    module: &Module,
    fixture: &CheckersFixture,
) -> Result<ReplayReport, String> {
    let mut store = Store::new(engine, ());
    let instance = Instance::new(&mut store, module, &[])
        .map_err(|e| format!("failed to instantiate wasm module: {e}"))?;

    let checkers_begin = instance
        .get_typed_func::<(), i32>(&mut store, "app_checkers_begin")
        .map_err(|e| format!("UNSUPPORTED: missing/invalid export app_checkers_begin: {e}"))?;
    let begin_rc = checkers_begin
        .call(&mut store, ())
        .map_err(|e| format!("trap in app_checkers_begin: {e}"))?;
    if begin_rc != 0 {
        return Err(format!("app_checkers_begin() returned {begin_rc}"));
    }

    let checkers_move = instance
        .get_typed_func::<(i32, i32, i32, i32), i32>(&mut store, "app_checkers_move")
        .map_err(|e| format!("UNSUPPORTED: missing/invalid export app_checkers_move: {e}"))?;

    let state_digest_fn = instance
        .get_typed_func::<(), i64>(&mut store, "app_checkers_state_digest")
        .map_err(|e| {
            format!("UNSUPPORTED: missing/invalid export app_checkers_state_digest: {e}")
        })?;

    let mut step_digests = Vec::with_capacity(fixture.moves.len());
    for (idx, mv) in fixture.moves.iter().enumerate() {
        let rc = checkers_move
            .call(
                &mut store,
                (
                    mv.from[0] as i32,
                    mv.from[1] as i32,
                    mv.to[0] as i32,
                    mv.to[1] as i32,
                ),
            )
            .map_err(|e| format!("trap in app_checkers_move at move {}: {e}", idx + 1))?;
        if rc != 0 {
            return Err(format!(
                "app_checkers_move({}, {}, {}, {}) failed at move {} with code {rc}",
                mv.from[0],
                mv.from[1],
                mv.to[0],
                mv.to[1],
                idx + 1
            ));
        }
        let digest = state_digest_fn
            .call(&mut store, ())
            .map_err(|e| format!("trap in app_checkers_state_digest at move {}: {e}", idx + 1))?
            as u64;
        step_digests.push(format!("{digest:016x}"));
    }

    let final_digest = step_digests.last().cloned().unwrap_or_default();
    Ok(ReplayReport {
        fixture_id: fixture.fixture_id.clone(),
        steps_executed: fixture.moves.len(),
        final_digest,
        step_digests,
    })
}

fn run_native_verify(fixture: &CheckersFixture) -> Result<ReplayReport, String> {
    let brix_dir = discover_brix_dir()?;
    let manifest_path = brix_dir.join("Cargo.toml");

    let mut child = Command::new("cargo")
        .args([
            "run",
            "--manifest-path",
            &manifest_path.to_string_lossy(),
            "-p",
            "ldlt-brix-desktop",
            "--example",
            "checkers_harness",
            "--locked",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to spawn native checkers_harness: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        for mv in &fixture.moves {
            writeln!(
                stdin,
                "{},{},{},{}",
                mv.from[0], mv.from[1], mv.to[0], mv.to[1]
            )
            .map_err(|e| format!("failed to write move to checkers_harness stdin: {e}"))?;
        }
    }

    let output = child
        .wait_with_output()
        .map_err(|e| format!("failed to wait for native checkers_harness: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "native checkers_harness failed ({}): {}",
            output.status,
            stderr.trim()
        ));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut step_digests = Vec::with_capacity(fixture.moves.len());
    let mut final_digest: Option<String> = None;
    for line in stdout.lines() {
        let trimmed = line.trim();
        if let Some(hex) = trimmed.strip_prefix("step_digest:") {
            step_digests.push(hex.trim().to_string());
        } else if let Some(hex) = trimmed.strip_prefix("final_digest:") {
            final_digest = Some(hex.trim().to_string());
        }
    }

    if step_digests.len() != fixture.moves.len() {
        return Err(format!(
            "native checkers_harness returned {} step_digest lines, expected {}",
            step_digests.len(),
            fixture.moves.len()
        ));
    }
    let final_digest = final_digest
        .ok_or_else(|| "native checkers_harness did not emit final_digest:<hex>".to_string())?;

    Ok(ReplayReport {
        fixture_id: fixture.fixture_id.clone(),
        steps_executed: fixture.moves.len(),
        step_digests,
        final_digest,
    })
}

fn compare_replay_against_fixture(
    fixture: &CheckersFixture,
    target: &str,
    replay: &ReplayReport,
) -> Result<(), VerifyMismatch> {
    for (idx, (expected, observed)) in fixture
        .expected_digests
        .iter()
        .zip(replay.step_digests.iter())
        .enumerate()
    {
        if expected != observed {
            return Err(VerifyMismatch {
                fixture_id: fixture.fixture_id.clone(),
                target: target.to_string(),
                step: idx + 1,
                expected: expected.clone(),
                observed: observed.clone(),
            });
        }
    }

    if fixture.expected_digests.len() != replay.step_digests.len() {
        return Err(VerifyMismatch {
            fixture_id: fixture.fixture_id.clone(),
            target: target.to_string(),
            step: replay
                .step_digests
                .len()
                .min(fixture.expected_digests.len())
                + 1,
            expected: format!("{} digests", fixture.expected_digests.len()),
            observed: format!("{} digests", replay.step_digests.len()),
        });
    }

    Ok(())
}

/// Verify raw WASM (or WAT) bytes against a fixture's expected digests.
pub fn verify_wasm_bytes_against_expected(
    wasm_bytes: &[u8],
    fixture: &CheckersFixture,
) -> Result<VerifyReport, VerifyMismatch> {
    let engine = Engine::default();
    let module = Module::new(&engine, wasm_bytes).map_err(|e| VerifyMismatch {
        fixture_id: fixture.fixture_id.clone(),
        target: "wasm".to_string(),
        step: 0,
        expected: "valid wasm module".to_string(),
        observed: format!("failed to compile wasm module: {e}"),
    })?;
    let replay =
        run_wasm_module_verify(&engine, &module, fixture).map_err(|err| VerifyMismatch {
            fixture_id: fixture.fixture_id.clone(),
            target: "wasm".to_string(),
            step: 1,
            expected: "legal replay".to_string(),
            observed: err,
        })?;
    compare_replay_against_fixture(fixture, "wasm", &replay)?;
    Ok(VerifyReport {
        fixture_id: fixture.fixture_id.clone(),
        targets: vec!["wasm".to_string()],
        steps_verified: fixture.moves.len(),
        final_digest: replay.final_digest,
    })
}

/// Verify a parsed fixture across the requested targets.
pub fn verify_fixture(
    fixture: &CheckersFixture,
    targets: &[String],
) -> Result<VerifyReport, VerifyMismatch> {
    verify_fixture_with_wasm_sha256(fixture, targets, None)
}

/// Verify a parsed fixture across the requested targets with an optional expected WASM SHA-256.
pub fn verify_fixture_with_wasm_sha256(
    fixture: &CheckersFixture,
    targets: &[String],
    expected_wasm_sha256: Option<&str>,
) -> Result<VerifyReport, VerifyMismatch> {
    if targets.is_empty() {
        return Err(VerifyMismatch {
            fixture_id: fixture.fixture_id.clone(),
            target: "<none>".to_string(),
            step: 0,
            expected: "at least one target".to_string(),
            observed: "0 targets".to_string(),
        });
    }

    for target in targets {
        if !is_supported_target(target) {
            return Err(VerifyMismatch {
                fixture_id: fixture.fixture_id.clone(),
                target: target.clone(),
                step: 0,
                expected: "supported target (native, wasm, wasm32-unknown-unknown)".to_string(),
                observed: format!("unsupported target `{target}`"),
            });
        }
    }

    let mut final_digest: Option<String> = None;
    for target in targets {
        let replay = match target.as_str() {
            "native" => run_native_verify(fixture),
            "wasm" | "wasm32-unknown-unknown" => run_wasm_verify(fixture, expected_wasm_sha256),
            _ => unreachable!("validated above"),
        }
        .map_err(|err| VerifyMismatch {
            fixture_id: fixture.fixture_id.clone(),
            target: target.clone(),
            step: 1,
            expected: "legal replay".to_string(),
            observed: err,
        })?;

        compare_replay_against_fixture(fixture, target, &replay)?;

        if let Some(prev) = &final_digest {
            if prev != &replay.final_digest {
                return Err(VerifyMismatch {
                    fixture_id: fixture.fixture_id.clone(),
                    target: target.clone(),
                    step: replay.step_digests.len(),
                    expected: prev.clone(),
                    observed: replay.final_digest.clone(),
                });
            }
        } else {
            final_digest = Some(replay.final_digest);
        }
    }

    Ok(VerifyReport {
        fixture_id: fixture.fixture_id.clone(),
        targets: targets.to_vec(),
        steps_verified: fixture.moves.len(),
        final_digest: final_digest.unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::execute_build_in_dir;
    use crate::manifest::Recipe;
    use crate::replay::{parse_fixture_json, replay_fixture_data, Move};
    use std::sync::OnceLock;

    fn ensure_brix_wasm_built() -> Result<String, String> {
        static BUILT_SHA256: OnceLock<Result<String, String>> = OnceLock::new();
        BUILT_SHA256
            .get_or_init(|| {
                let brix_dir = discover_brix_dir()?;
                let recipe_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../recipes/checkers-demo.toml");
                let recipe = Recipe::from_file(&recipe_path).map_err(|e| e.to_string())?;
                let report = execute_build_in_dir(&recipe, "wasm32-unknown-unknown", &brix_dir)?;
                Ok(report.sha256)
            })
            .clone()
    }

    fn reference_wat(fixture: &CheckersFixture) -> String {
        let d0 = u64::from_str_radix(&fixture.expected_digests[0], 16).unwrap() as i64;
        let d1 = u64::from_str_radix(&fixture.expected_digests[1], 16).unwrap() as i64;
        let d2 = u64::from_str_radix(&fixture.expected_digests[2], 16).unwrap() as i64;
        format!(
            r#"(module
                (global $moves (mut i32) (i32.const 0))
                (func (export "app_checkers_begin") (result i32)
                    (global.set $moves (i32.const 0))
                    (i32.const 0))
                (func (export "app_checkers_move") (param i32 i32 i32 i32) (result i32)
                    (global.set $moves (i32.add (global.get $moves) (i32.const 1)))
                    (i32.const 0))
                (func (export "app_checkers_state_digest") (result i64)
                    (if (result i64) (i32.eq (global.get $moves) (i32.const 1))
                        (then (i64.const {d0}))
                        (else
                            (if (result i64) (i32.eq (global.get $moves) (i32.const 2))
                                (then (i64.const {d1}))
                                (else (i64.const {d2})))))))"#
        )
    }

    #[test]
    #[ignore = "requires ldlt-brix checkout"]
    fn verifies_checkers_opening_native() {
        let json = include_str!("../../../fixtures/checkers-opening.json");
        let fixture = parse_fixture_json(json).expect("valid fixture");
        let targets = vec!["native".to_string()];
        let report = verify_fixture(&fixture, &targets).expect("verification passes");
        assert_eq!(report.fixture_id, "checkers-opening-v1");
        assert_eq!(report.steps_verified, 3);
    }

    #[test]
    #[ignore = "requires ldlt-brix checkout"]
    fn verifies_checkers_opening_against_built_wasm() {
        let sha256 = ensure_brix_wasm_built().expect("brix wasm build succeeds");
        let json = include_str!("../../../fixtures/checkers-opening.json");
        let fixture = parse_fixture_json(json).expect("valid fixture");
        let targets = vec!["native".to_string(), "wasm".to_string()];
        let report = verify_fixture_with_wasm_sha256(&fixture, &targets, Some(&sha256))
            .expect("verification passes");
        assert_eq!(report.fixture_id, "checkers-opening-v1");
        assert_eq!(report.steps_verified, 3);
    }

    #[test]
    #[ignore = "requires ldlt-brix checkout"]
    fn verifies_real_native_and_wasm_parity_and_coordinate_mutation() {
        let sha256 = ensure_brix_wasm_built().expect("brix wasm build succeeds");
        let json = include_str!("../../../fixtures/checkers-opening.json");
        let fixture = parse_fixture_json(json).expect("valid fixture");

        let targets = vec!["native".to_string(), "wasm".to_string()];
        let report = verify_fixture_with_wasm_sha256(&fixture, &targets, Some(&sha256))
            .expect("native and wasm parity passes");
        assert_eq!(report.steps_verified, 3);
        assert_eq!(report.final_digest, fixture.expected_digests[2]);

        let native_rep = run_native_verify(&fixture).expect("native replay");
        let wasm_rep = run_wasm_verify(&fixture, Some(&sha256)).expect("wasm replay");
        assert_eq!(native_rep.step_digests, fixture.expected_digests);
        assert_eq!(wasm_rep.step_digests, fixture.expected_digests);

        // Mutate move 3's coordinates ([5,2]->[4,3] -> [5,4]->[4,5]), keeping 3 moves.
        let mut mutated = fixture.clone();
        mutated.moves[2] = Move {
            from: [5, 4],
            to: [4, 5],
        };
        let mutated_native = run_native_verify(&mutated).expect("mutated native replay");
        let mutated_wasm = run_wasm_verify(&mutated, Some(&sha256)).expect("mutated wasm replay");
        assert_eq!(mutated_native.step_digests, mutated_wasm.step_digests);
        assert_ne!(mutated_native.step_digests[2], fixture.expected_digests[2]);
        assert_ne!(mutated_wasm.step_digests[2], fixture.expected_digests[2]);

        let mismatch = verify_fixture_with_wasm_sha256(&mutated, &targets, Some(&sha256))
            .expect_err("mutated fixture must fail at step 3");
        assert_eq!(mismatch.step, 3);
        assert_eq!(mismatch.expected, fixture.expected_digests[2]);
        assert_eq!(mismatch.observed, mutated_native.step_digests[2]);
    }

    #[test]
    fn ablation_3_guests_via_wasmtime() {
        let json = include_str!("../../../fixtures/checkers-opening.json");
        let fixture = parse_fixture_json(json).expect("valid fixture");
        let d0 = u64::from_str_radix(&fixture.expected_digests[0], 16).unwrap() as i64;

        // Guest A (Reference): valid app_checkers_begin/move/state_digest -> PASS
        let wat_a = reference_wat(&fixture);
        let rep_a = verify_wasm_bytes_against_expected(wat_a.as_bytes(), &fixture)
            .expect("Guest A must pass");
        assert_eq!(rep_a.steps_verified, 3);
        assert_eq!(rep_a.final_digest, fixture.expected_digests[2]);

        // Guest B (Defective): wrong digest after move 2 -> FAIL at move 2
        let wat_b = format!(
            r#"(module
                (global $moves (mut i32) (i32.const 0))
                (func (export "app_checkers_begin") (result i32)
                    (global.set $moves (i32.const 0))
                    (i32.const 0))
                (func (export "app_checkers_move") (param i32 i32 i32 i32) (result i32)
                    (global.set $moves (i32.add (global.get $moves) (i32.const 1)))
                    (i32.const 0))
                (func (export "app_checkers_state_digest") (result i64)
                    (if (result i64) (i32.eq (global.get $moves) (i32.const 1))
                        (then (i64.const {d0}))
                        (else (i64.const 3735928559)))))"#
        );
        let mismatch_b = verify_wasm_bytes_against_expected(wat_b.as_bytes(), &fixture)
            .expect_err("Guest B must fail at move 2");
        assert_eq!(mismatch_b.step, 2);
        assert_eq!(mismatch_b.expected, fixture.expected_digests[1]);

        // Guest C (Init-only): no Checkers capability -> UNSUPPORTED
        let wat_c = r#"(module
            (func (export "app_init") (param i32 i32) (result i32) (i32.const 1))
        )"#;
        let mismatch_c = verify_wasm_bytes_against_expected(wat_c.as_bytes(), &fixture)
            .expect_err("Guest C must fail");
        assert!(mismatch_c.observed.contains("UNSUPPORTED"));
    }

    #[test]
    fn negative_test_perturbed_digest_reports_first_mismatch() {
        let json = include_str!("../../../fixtures/checkers-opening.json");
        let mut fixture = parse_fixture_json(json).expect("valid fixture");
        let wat_a = reference_wat(&fixture);
        let original = fixture.expected_digests[1].clone();
        fixture.expected_digests[1] = "0000000000000000".to_string();

        let mismatch = verify_wasm_bytes_against_expected(wat_a.as_bytes(), &fixture)
            .expect_err("must fail on perturbation");
        assert_eq!(mismatch.fixture_id, "checkers-opening-v1");
        assert_eq!(mismatch.step, 2);
        assert_eq!(mismatch.expected, "0000000000000000");
        assert_eq!(mismatch.observed, original);
    }

    #[test]
    fn negative_test_perturbed_move_reports_first_mismatch() {
        let json = include_str!("../../../fixtures/checkers-opening.json");
        let mut fixture = parse_fixture_json(json).expect("valid fixture");
        fixture.moves[0] = Move {
            from: [5, 4],
            to: [4, 5],
        };

        let replay = replay_fixture_data(&fixture).expect("perturbed move is still legal");
        let mismatch = compare_replay_against_fixture(&fixture, "native", &replay)
            .expect_err("must fail on perturbed move");
        assert_eq!(mismatch.fixture_id, "checkers-opening-v1");
        assert_eq!(mismatch.step, 1);
        assert_ne!(mismatch.expected, mismatch.observed);
    }

    #[test]
    fn rejects_unsupported_target() {
        let json = include_str!("../../../fixtures/checkers-opening.json");
        let fixture = parse_fixture_json(json).expect("valid fixture");
        let targets = vec!["native".to_string(), "invalid-target".to_string()];
        let mismatch = verify_fixture(&fixture, &targets).expect_err("must reject unsupported");
        assert_eq!(mismatch.target, "invalid-target");
        assert_eq!(mismatch.step, 0);
        assert!(mismatch.observed.contains("unsupported target"));
    }
}
