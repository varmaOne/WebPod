//! Developer mode: fetch the source, optionally update dependencies, test,
//! build, verify and install, all from the Hub.

use crate::{err, Result};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub label: &'static str,
    /// Shell command, run from `dir`.
    pub command: String,
    pub dir: PathBuf,
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Where a build in `source_dir` leaves the app.
pub fn built_app(source_dir: &Path) -> PathBuf {
    source_dir.join("dist/WebPod.app")
}

/// The pipeline, in order. Any failing step stops it, so only tested, verified builds get installed.
pub fn steps(source_dir: &Path, update_deps: bool) -> Vec<Step> {
    let dir = source_dir.to_path_buf();
    let step = |label, command: &str| Step { label, command: command.into(), dir: dir.clone() };
    let mut steps = vec![if source_dir.join(".git").exists() {
        step("Fetch source", "git pull --ff-only")
    } else {
        Step {
            label: "Fetch source",
            command: format!("git clone {}.git {}", crate::REPO_URL, quote(&dir.to_string_lossy())),
            dir: dir.parent().map(Path::to_path_buf).unwrap_or_default(),
        }
    }];
    if update_deps {
        steps.push(step("Update dependencies", "cargo update"));
    }
    steps.push(step("Run tests", "cargo test --workspace"));
    steps.push(step("Build", "./scripts/package.sh"));
    steps.push(step("Verify build", "codesign --verify --deep --strict dist/WebPod.app"));
    steps
}

/// Run the steps, streaming output lines to `log`.
pub fn run(steps: &[Step], mut log: impl FnMut(&str)) -> Result<()> {
    for step in steps {
        log(&format!("==> {}: {}", step.label, step.command));
        std::fs::create_dir_all(&step.dir)?;
        // A login shell, because apps launched from Finder do not inherit the terminal's PATH (cargo, git).
        let mut child = Command::new("/bin/zsh")
            .args(["-lc", &format!("export PATH=\"$HOME/.cargo/bin:$PATH\"; {{ {}; }} 2>&1", step.command)])
            .current_dir(&step.dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()?;
        for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(|l| l.ok()) {
            log(&line);
        }
        if !child.wait()?.success() {
            return err(format!("{} failed", step.label));
        }
    }
    Ok(())
}

/// Replace `target` (the installed app) with `built`, keeping the old one as
/// `<name>.previous.app` so a bad build can be rolled back with [`restore_previous`].
pub fn install(built: &Path, target: &Path) -> Result<()> {
    if !built.join("Contents/Info.plist").exists() {
        return err("build produced no app");
    }
    let previous = previous_path(target);
    let staged = target.with_extension("staged.app");
    let _ = std::fs::remove_dir_all(&staged);
    let copied = Command::new("/usr/bin/ditto").arg(built).arg(&staged).status()?;
    if !copied.success() {
        return err("could not copy the new build into place");
    }
    let _ = std::fs::remove_dir_all(&previous);
    std::fs::rename(target, &previous)?;
    if let Err(e) = std::fs::rename(&staged, target) {
        let _ = std::fs::rename(&previous, target);
        return Err(e.into());
    }
    Ok(())
}

pub fn previous_path(target: &Path) -> PathBuf {
    target.with_extension("previous.app")
}

/// Swap the installed app with the one kept by the last [`install`].
pub fn restore_previous(target: &Path) -> Result<()> {
    let previous = previous_path(target);
    if !previous.exists() {
        return err("there is no previous build to restore");
    }
    let broken = target.with_extension("broken.app");
    let _ = std::fs::remove_dir_all(&broken);
    std::fs::rename(target, &broken)?;
    std::fs::rename(&previous, target)?;
    let _ = std::fs::remove_dir_all(&broken);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn app(dir: &Path, marker: &str) {
        fs::create_dir_all(dir.join("Contents")).unwrap();
        fs::write(dir.join("Contents/Info.plist"), marker).unwrap();
    }

    #[test]
    fn pipeline_order() {
        let root = crate::test_paths().root;
        let labels = |s: Vec<Step>| s.iter().map(|s| s.label).collect::<Vec<_>>();
        let fresh = steps(&root.join("src"), true);
        assert!(fresh[0].command.starts_with("git clone https://github.com/varmaOne/WebPod.git '"));
        assert_eq!(fresh[0].dir, root);
        assert_eq!(labels(fresh), ["Fetch source", "Update dependencies", "Run tests", "Build", "Verify build"]);
        fs::create_dir_all(root.join("src/.git")).unwrap();
        let existing = steps(&root.join("src"), false);
        assert_eq!(existing[0].command, "git pull --ff-only");
        assert_eq!(labels(existing), ["Fetch source", "Run tests", "Build", "Verify build"]);
    }

    #[test]
    fn a_failing_step_stops_the_pipeline() {
        let dir = crate::test_paths().root;
        let step = |command: &str| Step { label: "step", command: command.into(), dir: dir.clone() };
        let mut lines = Vec::new();
        let result = run(&[step("echo one"), step("echo two >&2; false"), step("echo three")], |l| lines.push(l.to_string()));
        assert!(result.is_err());
        assert!(lines.contains(&"one".to_string()) && lines.contains(&"two".to_string()));
        assert!(!lines.contains(&"three".to_string()));
    }

    #[test]
    fn install_and_roll_back() {
        let root = crate::test_paths().root;
        let (built, target) = (root.join("dist/WebPod.app"), root.join("Applications/WebPod.app"));
        app(&built, "new");
        app(&target, "old");
        install(&built, &target).unwrap();
        assert_eq!(fs::read_to_string(target.join("Contents/Info.plist")).unwrap(), "new");
        restore_previous(&target).unwrap();
        assert_eq!(fs::read_to_string(target.join("Contents/Info.plist")).unwrap(), "old");
        assert!(restore_previous(&target).is_err());
        assert!(install(&root.join("missing.app"), &target).is_err());
        assert_eq!(fs::read_to_string(target.join("Contents/Info.plist")).unwrap(), "old");
    }
}
