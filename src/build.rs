use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf, process::Command};

use crate::config::{CONFIG_FILE, Config};

#[derive(clap::Args)]
pub struct Build {
    #[arg(short, long)]
    project: Option<PathBuf>,

    #[arg(long)]
    profile: Option<BuildType>,

    #[arg(long)]
    reconfigure: bool,

    /// Parallel build jobs; 0 means every available core
    #[arg(short, long)]
    jobs: Option<u16>,

    /// Use every available core (same as -j 0)
    #[arg(long, conflicts_with = "jobs")]
    parallel: bool,

    #[arg(short = 'G')]
    generator: Option<Generator>,

    #[arg(long)]
    clean_first: bool,

    #[arg(short = 'D')]
    cmake_options: Vec<String>,

    #[arg(long)]
    build_args: Vec<String>,

    #[arg(long)]
    config_args: Vec<String>,
}

// spelled the same in .cppx.json as on the command line; the capitalised
// aliases keep configs written by older cppx versions working
#[derive(Serialize, Deserialize, clap::ValueEnum, Clone, Copy, Default, Debug, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum BuildType {
    #[default]
    #[serde(alias = "Debug")]
    Debug,
    #[serde(alias = "Release")]
    Release,
}

#[derive(Serialize, Deserialize, clap::ValueEnum, Debug, Clone, Copy)]
#[serde(rename_all = "kebab-case")]
pub enum Generator {
    #[serde(alias = "Makefile")]
    Makefile,
    #[serde(alias = "Ninja")]
    Ninja,
}

impl Generator {
    fn as_str(self) -> &'static str {
        match self {
            Generator::Makefile => "Unix Makefiles",
            Generator::Ninja => "Ninja",
        }
    }
}

impl BuildType {
    pub fn as_str(self) -> &'static str {
        match self {
            BuildType::Release => "Release",
            BuildType::Debug => "Debug",
        }
    }
}

pub fn find_project(base_path: &std::path::Path) -> Option<PathBuf> {
    let resolved_path = fs::canonicalize(base_path).ok()?;
    let has_cmake = |dir: &&std::path::Path| dir.join("CMakeLists.txt").is_file();

    // a .cppx.json marks the real root, even when a subdirectory (add_subdirectory)
    // has a CMakeLists.txt of its own
    resolved_path
        .ancestors()
        .filter(has_cmake)
        .find(|dir| dir.join(CONFIG_FILE).is_file())
        .or_else(|| resolved_path.ancestors().find(has_cmake))
        .map(|dir| dir.to_path_buf())
}

pub fn validate_project(path: &std::path::Path) -> anyhow::Result<()> {
    anyhow::ensure!(path.is_dir(), "{path:?} does not exist");
    anyhow::ensure!(
        path.join("CMakeLists.txt").is_file(),
        "{path:?} does not contain a CMakeLists.txt"
    );

    Ok(())
}

#[cfg(unix)]
fn link_file(src: &std::path::Path, dst: &std::path::Path) -> anyhow::Result<()> {
    let parent = dst
        .parent()
        .ok_or_else(|| anyhow::anyhow!("destination has no parent"))?;
    let relative = pathdiff::diff_paths(src, parent)
        .ok_or_else(|| anyhow::anyhow!("failed to compute relative path"))?;

    std::os::unix::fs::symlink(&relative, dst).context("failed to create symlink")
}

// symlinks need admin rights or developer mode on Windows, so copy instead;
// it is refreshed after every build anyway
#[cfg(windows)]
fn link_file(src: &std::path::Path, dst: &std::path::Path) -> anyhow::Result<()> {
    fs::copy(src, dst)
        .map(|_| ())
        .context("failed to copy compile_commands.json")
}

fn link_compile_commands(
    src: impl AsRef<std::path::Path>,
    dst: impl AsRef<std::path::Path>,
) -> anyhow::Result<()> {
    let src = src.as_ref();
    let dst = dst.as_ref();

    if !src.is_file() {
        return Ok(());
    }

    if dst.symlink_metadata().is_ok() {
        fs::remove_file(dst).with_context(|| format!("failed to delete {dst:?}"))?;
    }

    link_file(src, dst)
}

/// What a finished build hands to `run`.
pub struct BuildOutput {
    /// `<build-dir>/<Profile>`, the CMake binary directory.
    pub build_dir: PathBuf,
    pub profile: BuildType,
    pub run_target: Option<String>,
}

impl Build {
    pub fn build_project(mut self) -> anyhow::Result<BuildOutput> {
        let project = self.project.map_or_else(
            || {
                let cwd = std::env::current_dir().context("failed to get current directory")?;

                find_project(&cwd)
                    .context("could not determine project directory (missing CMakeLists.txt)")
            },
            |path| {
                validate_project(&path)?;
                Ok(path)
            },
        )?;

        let jobs: u16;
        let profile: BuildType;
        let build_dir_rel: std::path::PathBuf;
        let run_target: Option<String>;
        let build: PathBuf;
        let configure_flags_given: bool;

        {
            let mut config = Config::get_config(&project)?.unwrap_or_default();
            let requested = if self.parallel {
                0
            } else {
                self.jobs.unwrap_or(config.jobs)
            };

            // 0 means "all cores", resolved here so a config stays portable
            jobs = if requested == 0 {
                std::thread::available_parallelism()
                    .map(|n| u16::try_from(n.get()).unwrap_or(u16::MAX))
                    .unwrap_or_else(|_| {
                        eprintln!(
                            "warning: could not detect available parallelism, defaulting to 1"
                        );
                        1
                    })
            } else {
                requested
            };

            profile = self.profile.unwrap_or(config.profile);
            let profile_str = profile.as_str();

            build_dir_rel = config.build_dir.join(profile_str);

            build = config.build_dir;
            run_target = config.run_target;

            configure_flags_given = self.generator.is_some()
                || !self.cmake_options.is_empty()
                || !self.config_args.is_empty();

            self.generator = self.generator.or(config.generator);

            config.cmake_options.extend(self.cmake_options);
            config
                .cmake_options
                .push(format!("CMAKE_BUILD_TYPE={}", profile_str));

            self.cmake_options = config.cmake_options;
        }

        // relative
        let build_dir = project.join(&build_dir_rel);

        // generate project if it isn't generated already
        if !build_dir.join("CMakeCache.txt").exists() || self.reconfigure {
            let status = Command::new("cmake")
                .arg("-B")
                .arg(&build_dir_rel)
                .args(
                    self.generator
                        .map(|g| ["-G", g.as_str()])
                        .into_iter()
                        .flatten(),
                )
                .args(
                    self.cmake_options
                        .into_iter()
                        .flat_map(|opt| ["-D".to_string(), opt]),
                )
                .args(self.config_args)
                .current_dir(&project)
                .status()
                .context("failed to run cmake")?;

            anyhow::ensure!(status.success(), "cmake configure failed with {}", status);
        } else if configure_flags_given {
            eprintln!(
                "warning: {} is already configured, so -G, -D and --config-args were ignored (pass --reconfigure to apply them)",
                build_dir_rel.display()
            );
        }

        let status = Command::new("cmake")
            .arg("--build")
            .arg(&build_dir_rel)
            .arg("-j")
            .arg(jobs.to_string())
            // multi-config generators (Ninja Multi-Config) ignore
            // CMAKE_BUILD_TYPE and pick the config here; single-config ones ignore this
            .arg("--config")
            .arg(profile.as_str())
            .args(self.clean_first.then_some("--clean-first"))
            .args(self.build_args)
            .current_dir(&project)
            .status()
            .context("failed to run cmake")?;

        anyhow::ensure!(status.success(), "cmake build failed with {}", status);
        {
            let src = build_dir.join("compile_commands.json");
            let dst = project.join(&build).join("compile_commands.json");

            link_compile_commands(src, dst)?;
        }

        Ok(BuildOutput {
            build_dir,
            profile,
            run_target,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(path: &std::path::Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }

    #[test]
    fn finds_nearest_cmakelists() {
        let dir = tempfile::tempdir().unwrap();
        touch(&dir.path().join("CMakeLists.txt"));
        fs::create_dir_all(dir.path().join("src/deep")).unwrap();

        let found = find_project(&dir.path().join("src/deep")).unwrap();
        assert_eq!(found, fs::canonicalize(dir.path()).unwrap());
    }

    #[test]
    fn prefers_directory_with_config_over_nested_cmakelists() {
        let dir = tempfile::tempdir().unwrap();
        touch(&dir.path().join("CMakeLists.txt"));
        touch(&dir.path().join(CONFIG_FILE));
        touch(&dir.path().join("sub/CMakeLists.txt"));

        let found = find_project(&dir.path().join("sub")).unwrap();
        assert_eq!(found, fs::canonicalize(dir.path()).unwrap());
    }

    #[test]
    fn no_project_found() {
        let dir = tempfile::tempdir().unwrap();
        assert!(validate_project(dir.path()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn compile_commands_symlink_is_relative() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("build/Debug/compile_commands.json");
        let dst = dir.path().join("build/compile_commands.json");
        touch(&src);

        link_compile_commands(&src, &dst).unwrap();
        assert_eq!(
            fs::read_link(&dst).unwrap(),
            PathBuf::from("Debug/compile_commands.json")
        );

        // re-linking over an existing link must work
        link_compile_commands(&src, &dst).unwrap();
    }
}
