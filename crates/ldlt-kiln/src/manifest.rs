//! Recipe and manifest parsing and validation.

use std::fmt;
use std::fs;
use std::path::Path;

/// Parsed Kiln build and verification recipe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipe {
    pub schema: u32,
    pub appliance_name: String,
    pub appliance_version: String,
    pub appliance_runtime: String,
    pub tick_hz: u32,
    pub seed: u64,
    pub display_width: u32,
    pub display_height: u32,
    pub display_format: String,
    pub display_target_hz: u32,
    pub verification_scenario: String,
    pub verification_compare: Vec<String>,
}

/// Errors returned when parsing or validating a recipe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestError {
    pub message: String,
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "manifest error: {}", self.message)
    }
}

impl std::error::Error for ManifestError {}

impl Recipe {
    /// Load and parse a recipe from a TOML file.
    pub fn from_file(path: &Path) -> Result<Self, ManifestError> {
        let content = fs::read_to_string(path).map_err(|e| ManifestError {
            message: format!("failed to read {}: {e}", path.display()),
        })?;
        Self::parse_toml(&content)
    }

    /// Parse a recipe from TOML text.
    pub fn parse_toml(input: &str) -> Result<Self, ManifestError> {
        let mut schema: Option<u32> = None;
        let mut appliance_name = String::new();
        let mut appliance_version = String::new();
        let mut appliance_runtime = String::new();
        let mut tick_hz: u32 = 0;
        let mut seed: u64 = 0;
        let mut display_width: u32 = 0;
        let mut display_height: u32 = 0;
        let mut display_format = String::new();
        let mut display_target_hz: u32 = 0;
        let mut verification_scenario = String::new();
        let mut verification_compare: Vec<String> = Vec::new();

        let mut section = "";

        for (idx, raw_line) in input.lines().enumerate() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                section = &line[1..line.len() - 1];
                continue;
            }
            let (key, val) = line.split_once('=').ok_or_else(|| ManifestError {
                message: format!("line {}: expected key = value", idx + 1),
            })?;
            let key = key.trim();
            let val = val.trim();

            match (section, key) {
                ("", "schema") => {
                    schema = Some(val.parse::<u32>().map_err(|e| ManifestError {
                        message: format!("invalid schema: {e}"),
                    })?);
                }
                ("appliance", "name") => appliance_name = unquote(val)?,
                ("appliance", "version") => appliance_version = unquote(val)?,
                ("appliance", "runtime") => appliance_runtime = unquote(val)?,
                ("simulation", "tick_hz") => {
                    tick_hz = val.parse::<u32>().map_err(|e| ManifestError {
                        message: format!("invalid tick_hz: {e}"),
                    })?;
                }
                ("simulation", "seed") => {
                    seed = val.parse::<u64>().map_err(|e| ManifestError {
                        message: format!("invalid seed: {e}"),
                    })?;
                }
                ("display", "width") => {
                    display_width = val.parse::<u32>().map_err(|e| ManifestError {
                        message: format!("invalid width: {e}"),
                    })?;
                }
                ("display", "height") => {
                    display_height = val.parse::<u32>().map_err(|e| ManifestError {
                        message: format!("invalid height: {e}"),
                    })?;
                }
                ("display", "format") => display_format = unquote(val)?,
                ("display", "target_hz") => {
                    display_target_hz = val.parse::<u32>().map_err(|e| ManifestError {
                        message: format!("invalid target_hz: {e}"),
                    })?;
                }
                ("verification", "scenario") => verification_scenario = unquote(val)?,
                ("verification", "compare") => verification_compare = parse_string_array(val)?,
                _ => {}
            }
        }

        let recipe = Self {
            schema: schema.ok_or_else(|| ManifestError {
                message: "missing schema".to_string(),
            })?,
            appliance_name,
            appliance_version,
            appliance_runtime,
            tick_hz,
            seed,
            display_width,
            display_height,
            display_format,
            display_target_hz,
            verification_scenario,
            verification_compare,
        };
        recipe.validate()?;
        Ok(recipe)
    }

    fn validate(&self) -> Result<(), ManifestError> {
        if self.schema != 1 {
            return Err(ManifestError {
                message: format!("unsupported schema version: {}", self.schema),
            });
        }
        if self.appliance_name.is_empty() {
            return Err(ManifestError {
                message: "appliance.name must not be empty".to_string(),
            });
        }
        if self.tick_hz == 0 {
            return Err(ManifestError {
                message: "simulation.tick_hz must be > 0".to_string(),
            });
        }
        Ok(())
    }
}

fn unquote(val: &str) -> Result<String, ManifestError> {
    if val.len() >= 2 && val.starts_with('"') && val.ends_with('"') {
        Ok(val[1..val.len() - 1].to_string())
    } else {
        Err(ManifestError {
            message: format!("expected quoted string, got `{val}`"),
        })
    }
}

fn parse_string_array(val: &str) -> Result<Vec<String>, ManifestError> {
    if !(val.starts_with('[') && val.ends_with(']')) {
        return Err(ManifestError {
            message: format!("expected array, got `{val}`"),
        });
    }
    let inner = val[1..val.len() - 1].trim();
    if inner.is_empty() {
        return Ok(Vec::new());
    }
    inner.split(',').map(|item| unquote(item.trim())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_checkers_demo_recipe() {
        let toml = include_str!("../../../recipes/checkers-demo.toml");
        let recipe = Recipe::parse_toml(toml).expect("valid recipe");
        assert_eq!(recipe.schema, 1);
        assert_eq!(recipe.appliance_name, "checkers-demo");
        assert_eq!(recipe.appliance_version, "0.1.0");
        assert_eq!(recipe.appliance_runtime, "direct");
        assert_eq!(recipe.tick_hz, 60);
        assert_eq!(recipe.seed, 42);
        assert_eq!(recipe.display_width, 1280);
        assert_eq!(recipe.display_height, 720);
        assert_eq!(recipe.display_format, "rgba8888");
        assert_eq!(recipe.display_target_hz, 10);
        assert_eq!(
            recipe.verification_scenario,
            "fixtures/checkers-opening.json"
        );
        assert_eq!(
            recipe.verification_compare,
            vec!["canonical-state", "events"]
        );
    }

    #[test]
    fn rejects_unsupported_schema() {
        let toml = "schema = 2\n[appliance]\nname = \"x\"\n[simulation]\ntick_hz = 60\n";
        let err = Recipe::parse_toml(toml).expect_err("should reject schema 2");
        assert!(err.message.contains("unsupported schema"));
    }
}
