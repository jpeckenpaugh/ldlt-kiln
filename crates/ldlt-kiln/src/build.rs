//! Build orchestration for Kiln recipes.

use crate::manifest::Recipe;

/// Result of a `kiln build` invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildReport {
    pub appliance: String,
    pub version: String,
    pub target: String,
    pub runtime: String,
    pub status: &'static str,
}

impl BuildReport {
    /// Render the build report as a JSON string.
    pub fn to_json(&self) -> String {
        format!(
            "{{\"command\":\"build\",\"appliance\":\"{}\",\"version\":\"{}\",\"target\":\"{}\",\"runtime\":\"{}\",\"status\":\"{}\"}}",
            self.appliance, self.version, self.target, self.runtime, self.status
        )
    }
}

/// Execute a build for the given recipe and target triple.
pub fn execute_build(recipe: &Recipe, target: &str) -> Result<BuildReport, String> {
    if target.trim().is_empty() {
        return Err("target triple must not be empty".to_string());
    }
    Ok(BuildReport {
        appliance: recipe.appliance_name.clone(),
        version: recipe.appliance_version.clone(),
        target: target.to_string(),
        runtime: recipe.appliance_runtime.clone(),
        status: "ok",
    })
}
