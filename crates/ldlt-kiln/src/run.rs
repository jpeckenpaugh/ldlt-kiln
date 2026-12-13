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
    if host.trim().is_empty() {
        return Err("host must not be empty".to_string());
    }
    let scenario_path = recipe_dir.join(&recipe.verification_scenario);
    let replay = replay_fixture(&scenario_path)?;
    Ok(RunReport {
        appliance: recipe.appliance_name.clone(),
        host: host.to_string(),
        replay,
    })
}
