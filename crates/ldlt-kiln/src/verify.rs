//! Behavioral verification and divergence reporting.

use crate::replay::{replay_fixture_data, CheckersFixture, ReplayReport};
use std::fmt;
use std::path::PathBuf;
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

fn run_wasm_verify(fixture: &CheckersFixture) -> Result<ReplayReport, String> {
    let wasm_path = discover_wasm_path()?;
    let engine = Engine::default();
    let module = Module::from_file(&engine, &wasm_path)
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

    let app_init = instance
        .get_typed_func::<(i32, i32), i32>(&mut store, "app_init")
        .map_err(|e| format!("missing/invalid export app_init: {e}"))?;
    let init_ok = app_init
        .call(&mut store, (1280, 720))
        .map_err(|e| format!("trap in app_init: {e}"))?;
    if init_ok == 0 {
        return Err("app_init(1280, 720) returned 0".to_string());
    }

    if let Ok(open_checkers) = instance.get_typed_func::<(), i32>(&mut store, "app_open_checkers") {
        let opened = open_checkers
            .call(&mut store, ())
            .map_err(|e| format!("trap in app_open_checkers: {e}"))?;
        if opened == 0 {
            return Err("app_open_checkers() returned 0".to_string());
        }
    }

    let app_click = instance
        .get_typed_func::<(i32, i32), i32>(&mut store, "app_click")
        .map_err(|e| format!("UNSUPPORTED: missing/invalid export app_click: {e}"))?;

    let state_hash_fn = instance
        .get_typed_func::<(), i64>(&mut store, "app_checkers_state_hash")
        .or_else(|_| instance.get_typed_func::<(), i64>(&mut store, "app_state_digest"))
        .map_err(|e| {
            format!(
                "UNSUPPORTED: missing/invalid export app_checkers_state_hash/app_state_digest: {e}"
            )
        })?;

    let mut step_digests = Vec::with_capacity(fixture.moves.len());
    for (idx, mv) in fixture.moves.iter().enumerate() {
        app_click
            .call(&mut store, (mv.from[0] as i32, mv.from[1] as i32))
            .map_err(|e| format!("trap in app_click(from) at move {}: {e}", idx + 1))?;
        app_click
            .call(&mut store, (mv.to[0] as i32, mv.to[1] as i32))
            .map_err(|e| format!("trap in app_click(to) at move {}: {e}", idx + 1))?;
        let hash = state_hash_fn
            .call(&mut store, ())
            .map_err(|e| format!("trap in state hash at move {}: {e}", idx + 1))?
            as u64;
        step_digests.push(format!("{hash:016x}"));
    }

    let final_digest = step_digests.last().cloned().unwrap_or_default();
    Ok(ReplayReport {
        fixture_id: fixture.fixture_id.clone(),
        steps_executed: fixture.moves.len(),
        final_digest,
        step_digests,
    })
}

/// Verify a parsed fixture across the requested targets.
pub fn verify_fixture(
    fixture: &CheckersFixture,
    targets: &[String],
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
            "native" => replay_fixture_data(fixture),
            "wasm" | "wasm32-unknown-unknown" => run_wasm_verify(fixture),
            _ => unreachable!("validated above"),
        }
        .map_err(|err| VerifyMismatch {
            fixture_id: fixture.fixture_id.clone(),
            target: target.clone(),
            step: 1,
            expected: "legal replay".to_string(),
            observed: err,
        })?;

        for (idx, (expected, observed)) in fixture
            .expected_digests
            .iter()
            .zip(replay.step_digests.iter())
            .enumerate()
        {
            if expected != observed {
                return Err(VerifyMismatch {
                    fixture_id: fixture.fixture_id.clone(),
                    target: target.clone(),
                    step: idx + 1,
                    expected: expected.clone(),
                    observed: observed.clone(),
                });
            }
        }

        if fixture.expected_digests.len() != replay.step_digests.len() {
            return Err(VerifyMismatch {
                fixture_id: fixture.fixture_id.clone(),
                target: target.clone(),
                step: replay
                    .step_digests
                    .len()
                    .min(fixture.expected_digests.len())
                    + 1,
                expected: format!("{} digests", fixture.expected_digests.len()),
                observed: format!("{} digests", replay.step_digests.len()),
            });
        }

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
    use crate::replay::{parse_fixture_json, Move};

    #[test]
    fn verifies_checkers_opening_native() {
        let json = include_str!("../../../fixtures/checkers-opening.json");
        let fixture = parse_fixture_json(json).expect("valid fixture");
        let targets = vec!["native".to_string()];
        let report = verify_fixture(&fixture, &targets).expect("verification passes");
        assert_eq!(report.fixture_id, "checkers-opening-v1");
        assert_eq!(report.steps_verified, 3);
    }

    #[test]
    #[ignore = "requires prebuilt ldlt_brix_web.wasm"]
    fn verifies_checkers_opening_against_built_wasm() {
        let json = include_str!("../../../fixtures/checkers-opening.json");
        let fixture = parse_fixture_json(json).expect("valid fixture");
        let targets = vec!["native".to_string(), "wasm".to_string()];
        let report = verify_fixture(&fixture, &targets).expect("verification passes");
        assert_eq!(report.fixture_id, "checkers-opening-v1");
        assert_eq!(report.steps_verified, 3);
    }

    #[test]
    fn ablation_3_guests_via_wasmtime() {
        let json = include_str!("../../../fixtures/checkers-opening.json");
        let fixture = parse_fixture_json(json).expect("valid fixture");
        let native_report = replay_fixture_data(&fixture).expect("native replay");
        let d0 = u64::from_str_radix(&native_report.step_digests[0], 16).unwrap() as i64;
        let d1 = u64::from_str_radix(&native_report.step_digests[1], 16).unwrap() as i64;
        let d2 = u64::from_str_radix(&native_report.step_digests[2], 16).unwrap() as i64;

        let engine = Engine::default();

        // Guest A (Reference): valid app_init + Checkers moves -> PASS
        let wat_a = format!(
            r#"(module
                (global $clicks (mut i32) (i32.const 0))
                (func (export "app_init") (param i32 i32) (result i32) (i32.const 1))
                (func (export "app_click") (param i32 i32) (result i32)
                    (global.set $clicks (i32.add (global.get $clicks) (i32.const 1)))
                    (i32.const 1))
                (func (export "app_checkers_state_hash") (result i64)
                    (if (result i64) (i32.eq (global.get $clicks) (i32.const 2))
                        (then (i64.const {d0}))
                        (else
                            (if (result i64) (i32.eq (global.get $clicks) (i32.const 4))
                                (then (i64.const {d1}))
                                (else (i64.const {d2})))))))"#
        );
        let mod_a = Module::new(&engine, &wat_a).expect("valid WAT A");
        let rep_a = run_wasm_module_verify(&engine, &mod_a, &fixture).expect("Guest A must pass");
        assert_eq!(rep_a.step_digests, native_report.step_digests);

        // Guest B (Defective): valid app_init + wrong hash after move 2 -> FAIL at move 2
        let wat_b = format!(
            r#"(module
                (global $clicks (mut i32) (i32.const 0))
                (func (export "app_init") (param i32 i32) (result i32) (i32.const 1))
                (func (export "app_click") (param i32 i32) (result i32)
                    (global.set $clicks (i32.add (global.get $clicks) (i32.const 1)))
                    (i32.const 1))
                (func (export "app_checkers_state_hash") (result i64)
                    (if (result i64) (i32.eq (global.get $clicks) (i32.const 2))
                        (then (i64.const {d0}))
                        (else (i64.const 3735928559)))))"#
        );
        let mod_b = Module::new(&engine, &wat_b).expect("valid WAT B");
        let rep_b = run_wasm_module_verify(&engine, &mod_b, &fixture).expect("Guest B executes");
        assert_eq!(rep_b.step_digests[0], native_report.step_digests[0]);
        assert_ne!(rep_b.step_digests[1], native_report.step_digests[1]);

        // Guest C (Init-only): valid app_init + no Checkers capability -> UNSUPPORTED
        let wat_c = r#"(module
            (func (export "app_init") (param i32 i32) (result i32) (i32.const 1))
        )"#;
        let mod_c = Module::new(&engine, wat_c).expect("valid WAT C");
        let err_c =
            run_wasm_module_verify(&engine, &mod_c, &fixture).expect_err("Guest C must fail");
        assert!(err_c.contains("UNSUPPORTED"));
    }

    #[test]
    fn negative_test_perturbed_digest_reports_first_mismatch() {
        let json = include_str!("../../../fixtures/checkers-opening.json");
        let mut fixture = parse_fixture_json(json).expect("valid fixture");
        let original = fixture.expected_digests[1].clone();
        fixture.expected_digests[1] = "0000000000000000".to_string();

        let targets = vec!["native".to_string()];
        let mismatch = verify_fixture(&fixture, &targets).expect_err("must fail on perturbation");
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
            from: [2, 1],
            to: [3, 2],
        };

        let targets = vec!["native".to_string()];
        let mismatch = verify_fixture(&fixture, &targets).expect_err("must fail on perturbed move");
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
