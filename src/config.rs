use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Component, Path};

use crate::build::{BuildType, Generator};

pub const CONFIG_FILE: &str = ".cppx.json";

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
    pub fn new(run_target: Option<String>, cmake_options: Vec<String>) -> Self {
        Self {
            run_target,
            cmake_options,
            ..Default::default()
        }
    }

    pub fn get_config(project: &std::path::Path) -> anyhow::Result<Option<Self>> {
        let config = project.join(CONFIG_FILE);

        let contents = match fs::read_to_string(config) {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e).context("failed to read .cppx.json"),
        };

        let config: Self = serde_json::from_str(&contents).context("failed to parse .cppx.json")?;
        config.validate().context("invalid .cppx.json")?;

        Ok(Some(config))
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        if let Some(target) = &self.run_target {
            validate_name(target).map_err(|e| anyhow::anyhow!("run-target: {e}"))?;
        }
        validate_build_dir(&self.build_dir)
    }

    // write it as a json file
    pub fn make_config(self, project: &std::path::Path) -> anyhow::Result<()> {
        anyhow::ensure!(project.is_dir(), "{project:?} doesn't exist");

        let json = serde_json::to_string_pretty(&self)?;
        let file = project.join(CONFIG_FILE);

        std::fs::write(file, json)?;
        Ok(())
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
    use crate::build::BuildType;

    #[test]
    fn missing_file_is_none() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Config::get_config(dir.path()).unwrap().is_none());
    }

    #[test]
    fn partial_file_falls_back_to_defaults() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(CONFIG_FILE), r#"{ "jobs": 4 }"#).unwrap();

        let config = Config::get_config(dir.path()).unwrap().unwrap();
        assert_eq!(config.jobs, 4);
        assert!(Config::default().jobs == 0);
        assert_eq!(config.build_dir, std::path::PathBuf::from("build"));
        assert_eq!(config.profile, BuildType::Debug);
        assert!(config.run_target.is_none());
    }

    #[test]
    fn invalid_json_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(CONFIG_FILE), "{ nope").unwrap();
        assert!(Config::get_config(dir.path()).is_err());
    }

    #[test]
    fn unknown_keys_are_an_error() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(CONFIG_FILE), r#"{ "build_dir": "out" }"#).unwrap();
        assert!(Config::get_config(dir.path()).is_err());
    }

    #[test]
    fn enums_use_cli_spelling_and_accept_old_spelling() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CONFIG_FILE);

        fs::write(
            &path,
            r#"{ "generator": "ninja", "build-type": "release" }"#,
        )
        .unwrap();
        let config = Config::get_config(dir.path()).unwrap().unwrap();
        assert_eq!(config.profile, BuildType::Release);

        fs::write(
            &path,
            r#"{ "generator": "Ninja", "build-type": "Release" }"#,
        )
        .unwrap();
        assert!(Config::get_config(dir.path()).is_ok());

        fs::write(&path, r#"{ "generator": "VisualStudio" }"#).unwrap();
        assert!(Config::get_config(dir.path()).is_err());
    }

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
    fn bad_build_dir_in_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(CONFIG_FILE), r#"{ "build-dir": "" }"#).unwrap();
        assert!(Config::get_config(dir.path()).is_err());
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
    fn bad_run_target_in_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join(CONFIG_FILE),
            r#"{ "run-target": "my app" }"#,
        )
        .unwrap();
        assert!(Config::get_config(dir.path()).is_err());
    }

    #[test]
    fn round_trips_through_disk() {
        let dir = tempfile::tempdir().unwrap();
        Config::new(Some("app".into()), vec!["CMAKE_C_COMPILER=gcc".into()])
            .make_config(dir.path())
            .unwrap();

        let config = Config::get_config(dir.path()).unwrap().unwrap();
        assert_eq!(config.run_target.as_deref(), Some("app"));
        assert_eq!(config.cmake_options, ["CMAKE_C_COMPILER=gcc"]);
    }
}
