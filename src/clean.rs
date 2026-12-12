use crate::build::{find_project, validate_project};
use anyhow::Context;
use std::path::PathBuf;

#[derive(clap::Args)]
pub struct Clean {
    #[arg(short, long)]
    project: Option<PathBuf>,
}

impl Clean {
    pub fn clean_project(self) -> anyhow::Result<()> {
        let Clean { project } = self;

        let project = project.map_or_else(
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

        let config = crate::config::Config::get_config(&project)?.unwrap_or_default();
        let build_dir = project.join(&config.build_dir);

        anyhow::ensure!(build_dir.is_dir(), "no build directory to clean");

        // the config is already validated, but this deletes files, so check the
        // resolved path too (a symlinked build dir could point anywhere)
        let real_project = std::fs::canonicalize(&project)
            .with_context(|| format!("failed to resolve {project:?}"))?;
        let real_build = std::fs::canonicalize(&build_dir)
            .with_context(|| format!("failed to resolve {build_dir:?}"))?;
        anyhow::ensure!(
            real_build != real_project && real_build.starts_with(&real_project),
            "refusing to delete {real_build:?}: it is not inside the project {real_project:?}"
        );

        std::fs::remove_dir_all(&build_dir).context("failed to remove build directory")
    }
}
