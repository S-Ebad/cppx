use serde::{Deserialize, Serialize};
use std::path::{Component, Path};

use crate::build::{BuildType, Generator};

// missing fields fall back to Default, so a hand-written config can be partial,
// but unknown keys (usually typos) are an error rather than silently ignored
#[derive(Serialize, Deserialize, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    #[serde(rename = "run-target")]
    pub run_target: Option<String>,

    pub generator: Option<Generator>,

    /// 0 means every available core.
    pub jobs: u16,

    #[serde(rename = "build-dir")]
    pub build_dir: std::path::PathBuf,

    #[serde(rename = "build-type")]
    pub profile: BuildType,

    #[serde(default, rename = "cmake-options")]
    pub cmake_options: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            generator: None,
            jobs: 0,
            build_dir: std::path::PathBuf::from("build"),
            profile: BuildType::default(),
            cmake_options: Vec::default(),
            run_target: None,
        }
    }
}

impl Config {
    // nothing loads a config yet; the cppx.toml loader will call this
    #[allow(dead_code)]
    pub fn validate(&self) -> anyhow::Result<()> {
        if let Some(target) = &self.run_target {
            validate_name(target).map_err(|e| anyhow::anyhow!("run-target: {e}"))?;
        }
        validate_build_dir(&self.build_dir)
    }
}

/// Names become CMake project/target names and file names, so only letters,
/// digits, `-` and `_` are allowed. A leading `-` would read as a flag.
pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("name cannot be empty".to_string());
    }
    if name.starts_with('-') {
        return Err(format!("{name:?} cannot start with '-'"));
    }
    if let Some(bad) = name
        .chars()
        .find(|c| !(c.is_ascii_alphanumeric() || *c == '-' || *c == '_'))
    {
        return Err(format!(
            "{name:?} contains {bad:?}; only ASCII letters, digits, '-' and '_' are allowed"
        ));
    }
    Ok(())
}

/// The build dir gets deleted by `cppx clean`, so it must stay strictly inside
/// the project: relative, non-empty, and without `..`.
#[allow(dead_code)] // only reached through Config::validate
pub fn validate_build_dir(dir: &Path) -> anyhow::Result<()> {
    let mut has_name = false;
    for component in dir.components() {
        match component {
            Component::Normal(_) => has_name = true,
            Component::CurDir => {}
            _ => anyhow::bail!(
                "build-dir {dir:?} must be a relative path inside the project (no '..', no absolute paths)"
            ),
        }
    }
    anyhow::ensure!(
        has_name,
        "build-dir {dir:?} must name a directory inside the project, not the project root"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_dir_must_stay_inside_project() {
        for bad in [
            "",
            ".",
            "./",
            "..",
            "../out",
            "build/../..",
            "/",
            "/tmp/build",
        ] {
            assert!(
                validate_build_dir(Path::new(bad)).is_err(),
                "{bad:?} accepted"
            );
        }
        for good in ["build", "./build", "out/cmake", "build/"] {
            assert!(
                validate_build_dir(Path::new(good)).is_ok(),
                "{good:?} rejected"
            );
        }
    }

    #[test]
    fn names_allow_only_letters_digits_dash_underscore() {
        for good in ["app", "my-app", "my_app", "2fast", "A1"] {
            assert!(validate_name(good).is_ok(), "{good:?} rejected");
        }
        for bad in [
            "", "my app", "c++thing", "my.app", "a/b", "-app", "héllo", "a!",
        ] {
            assert!(validate_name(bad).is_err(), "{bad:?} accepted");
        }
    }

    #[test]
    fn validate_checks_run_target_and_build_dir() {
        assert!(Config::default().validate().is_ok());

        let bad_target = Config {
            run_target: Some("my app".into()),
            ..Default::default()
        };
        assert!(bad_target.validate().is_err());

        let bad_dir = Config {
            build_dir: "..".into(),
            ..Default::default()
        };
        assert!(bad_dir.validate().is_err());
    }
}
