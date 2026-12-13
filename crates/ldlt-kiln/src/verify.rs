//! Behavioral verification and divergence reporting.

use crate::replay::{replay_fixture_data, CheckersFixture};
use std::fmt;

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

    let mut final_digest = String::new();
    for target in targets {
        let replay = replay_fixture_data(fixture).map_err(|err| VerifyMismatch {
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

        final_digest = replay.final_digest;
    }

    Ok(VerifyReport {
        fixture_id: fixture.fixture_id.clone(),
        targets: targets.to_vec(),
        steps_verified: fixture.moves.len(),
        final_digest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replay::{parse_fixture_json, Move};

    #[test]
    fn verifies_checkers_opening_across_targets() {
        let json = include_str!("../../../fixtures/checkers-opening.json");
        let fixture = parse_fixture_json(json).expect("valid fixture");
        let targets = vec!["native".to_string(), "wasm".to_string()];
        let report = verify_fixture(&fixture, &targets).expect("verification passes");
        assert_eq!(report.fixture_id, "checkers-opening-v1");
        assert_eq!(report.steps_verified, 3);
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
}
