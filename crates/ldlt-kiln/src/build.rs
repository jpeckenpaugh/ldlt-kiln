//! Build orchestration for Kiln recipes.

use crate::manifest::Recipe;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Result of a `kiln build` invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildReport {
    pub appliance: String,
    pub version: String,
    pub target: String,
    pub runtime: String,
    pub status: &'static str,
    pub artifact_path: String,
    pub sha256: String,
}

impl BuildReport {
    /// Render the build report as a JSON string.
    pub fn to_json(&self) -> String {
        format!(
            "{{\"command\":\"build\",\"appliance\":\"{}\",\"version\":\"{}\",\"target\":\"{}\",\"runtime\":\"{}\",\"status\":\"{}\",\"artifact_path\":\"{}\",\"sha256\":\"{}\"}}",
            self.appliance,
            self.version,
            self.target,
            self.runtime,
            self.status,
            self.artifact_path,
            self.sha256
        )
    }
}

/// Execute a build for the given recipe and target triple.
pub fn execute_build(recipe: &Recipe, target: &str) -> Result<BuildReport, String> {
    let workspace = discover_appliance_workspace()?;
    execute_build_in_dir(recipe, target, &workspace)
}

/// Execute a build for the given recipe and target triple in a specific workspace directory.
pub fn execute_build_in_dir(
    recipe: &Recipe,
    target: &str,
    workspace: &Path,
) -> Result<BuildReport, String> {
    let target = target.trim();
    if target != "native" && target != "wasm32-unknown-unknown" {
        return Err(format!(
            "unsupported build target `{target}`; expected `native` or `wasm32-unknown-unknown`"
        ));
    }

    if !workspace.join("Cargo.toml").is_file() {
        return Err(format!(
            "could not locate appliance workspace at {}; set LDLT_BRIX_DIR",
            workspace.display()
        ));
    }

    let mut cmd = Command::new("cargo");
    cmd.args(["build", "--release", "--locked", "-p", "ldlt-brix-web"])
        .current_dir(workspace);
    if target == "wasm32-unknown-unknown" {
        cmd.args(["--target", "wasm32-unknown-unknown"]);
    }

    let output = cmd
        .output()
        .map_err(|e| format!("failed to invoke cargo build: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "cargo build failed for target `{target}` ({}): {}",
            output.status,
            stderr.trim()
        ));
    }

    let artifact = if target == "wasm32-unknown-unknown" {
        workspace.join("target/wasm32-unknown-unknown/release/ldlt_brix_web.wasm")
    } else {
        workspace.join("target/release/libldlt_brix_web.rlib")
    };
    let bytes = std::fs::read(&artifact).map_err(|e| {
        format!(
            "build succeeded but failed to read artifact `{}`: {e}",
            artifact.display()
        )
    })?;
    let sha256 = crate::package::sha256_hex(&bytes);

    Ok(BuildReport {
        appliance: recipe.appliance_name.clone(),
        version: recipe.appliance_version.clone(),
        target: target.to_string(),
        runtime: recipe.appliance_runtime.clone(),
        status: "ok",
        artifact_path: artifact.display().to_string(),
        sha256,
    })
}

fn discover_appliance_workspace() -> Result<PathBuf, String> {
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
    let default_path = PathBuf::from("../ldlt-brix");
    if default_path.join("Cargo.toml").is_file() {
        return Ok(default_path);
    }
    Err(format!(
        "could not locate appliance workspace at {}; set LDLT_BRIX_DIR",
        default_path.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn rejects_empty_and_unsupported_targets() {
        let recipe = test_recipe();
        let err = execute_build_in_dir(&recipe, "", Path::new("."))
            .expect_err("empty target must be rejected");
        assert!(err.contains("unsupported build target"));

        let err = execute_build_in_dir(&recipe, "mips-unknown-linux-gnu", Path::new("."))
            .expect_err("unsupported target must be rejected");
        assert!(err.contains("unsupported build target"));
    }

    #[test]
    fn fails_when_workspace_is_missing() {
        let recipe = test_recipe();
        let err = execute_build_in_dir(
            &recipe,
            "native",
            Path::new("/nonexistent/ldlt-brix-workspace"),
        )
        .expect_err("missing workspace must fail");
        assert!(err.contains("could not locate appliance workspace"));
    }
}
