//! Host execution orchestration for Kiln recipes.

use crate::manifest::Recipe;
use crate::replay::{replay_fixture, ReplayReport};
use std::path::Path;

/// Result of a `kiln run` invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunReport {
    pub appliance: String,
    pub host: String,
    pub replay: ReplayReport,
}

impl RunReport {
    /// Render the run report as a JSON string.
    pub fn to_json(&self) -> String {
        format!(
            "{{\"command\":\"run\",\"appliance\":\"{}\",\"host\":\"{}\",\"fixture_id\":\"{}\",\"steps_executed\":{},\"final_digest\":\"{}\"}}",
            self.appliance,
            self.host,
            self.replay.fixture_id,
            self.replay.steps_executed,
            self.replay.final_digest
        )
    }
}

/// Execute the recipe's verification scenario on the specified host.
pub fn execute_run(recipe: &Recipe, host: &str, recipe_dir: &Path) -> Result<RunReport, String> {
    let host = host.trim();
    if host != "headless" && host != "terminal" {
        return Err(format!(
            "unsupported host `{host}`; expected `headless` or `terminal`"
        ));
    }
    let scenario_path = recipe_dir.join(&recipe.verification_scenario);
    let replay = replay_fixture(&scenario_path)?;
    Ok(RunReport {
        appliance: recipe.appliance_name.clone(),
        host: host.to_string(),
        replay,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn test_recipe() -> Recipe {
        Recipe {
            schema: 1,
            appliance_name: "checkers-demo".to_string(),
            appliance_version: "0.1.0".to_string(),
            appliance_runtime: "direct".to_string(),
            tick_hz: 60,
            seed: 42,
            display_width: 1280,
            display_height: 720,
            display_format: "rgba8888".to_string(),
            display_target_hz: 10,
            verification_scenario: "fixtures/checkers-opening.json".to_string(),
            verification_compare: vec!["canonical-state".to_string()],
        }
    }

    #[test]
    fn rejects_unsupported_host() {
        let recipe = test_recipe();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let err = execute_run(&recipe, "banana", &root).expect_err("banana must be rejected");
        assert!(err.contains("unsupported host"));
        let err = execute_run(&recipe, "", &root).expect_err("empty host must be rejected");
        assert!(err.contains("unsupported host"));
    }

    #[test]
    fn accepts_headless_and_terminal_hosts() {
        let recipe = test_recipe();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let report = execute_run(&recipe, "headless", &root).expect("headless should succeed");
        assert_eq!(report.host, "headless");
        let report = execute_run(&recipe, "terminal", &root).expect("terminal should succeed");
        assert_eq!(report.host, "terminal");
    }
}
