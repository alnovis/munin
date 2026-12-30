use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The exit code gitleaks is told to use when it finds a secret; any other
/// failure of gitleaks exits with 1.
const LEAKS_FOUND: i32 = 99;

/// One scan that failed: what was scanned, whether gitleaks found secrets or
/// could not scan, and what it printed, with the secrets redacted.
pub struct Failure {
    pub scope: String,
    pub kind: FailureKind,
    pub report: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    Leaks,
    ScanError,
}

/// Scans for secrets with gitleaks in three places: the working copy (files
/// git tracks plus new files it does not ignore), the index, and the history
/// of HEAD.
pub fn scan(repo: &Path) -> Vec<Failure> {
    let mut failures = Vec::new();
    for file in working_copy_files(repo) {
        let scope = format!("working copy: {}", file.display());
        check(&mut failures, scope, gitleaks(repo, &["dir"], &file));
    }
    check(
        &mut failures,
        "index".to_string(),
        gitleaks(repo, &["git", "--staged"], Path::new(".")),
    );
    check(
        &mut failures,
        "history of HEAD".to_string(),
        gitleaks(repo, &["git", "--log-opts=HEAD"], Path::new(".")),
    );
    failures
}

/// Existing regular files git would commit, relative to `repo`. Paths that
/// were deleted, paths through a symbolic link (the file itself or any
/// directory above it) and submodules are left out, so nothing outside the
/// working copy is read.
pub fn working_copy_files(repo: &Path) -> Vec<PathBuf> {
    let output = run(command("git").current_dir(repo).args([
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
    ]));
    assert!(output.status.success(), "git ls-files failed");

    let mut files: Vec<PathBuf> = output
        .stdout
        .split(|&b| b == 0)
        .filter(|name| !name.is_empty())
        .map(path_from_git)
        .filter(|rel| inside_working_copy(repo, rel))
        .collect();
    files.sort();
    files.dedup();
    files
}

/// Git prints names as raw bytes; they are kept as they are, never repaired.
#[cfg(unix)]
fn path_from_git(name: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(std::ffi::OsStr::from_bytes(name))
}

#[cfg(not(unix))]
fn path_from_git(name: &[u8]) -> PathBuf {
    let name = String::from_utf8(name.to_vec())
        .unwrap_or_else(|_| panic!("git path {name:?} cannot be represented here"));
    PathBuf::from(name)
}

/// Every directory on the way is a real directory and the last component a
/// regular file; a symbolic link anywhere on the path leaves it out, and so
/// does a path that no longer exists. Any other error stops the scan rather
/// than leaving a file unchecked.
fn inside_working_copy(repo: &Path, rel: &Path) -> bool {
    let mut path = repo.to_path_buf();
    let mut components = rel.components().peekable();
    while let Some(component) = components.next() {
        path.push(component);
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return false,
            Err(e) => panic!("cannot inspect {path:?} for the secret scan: {e}"),
        };
        let last = components.peek().is_none();
        let ok = if last {
            meta.file_type().is_file()
        } else {
            meta.file_type().is_dir()
        };
        if !ok {
            return false;
        }
    }
    true
}

// A caller such as a Git hook can set GIT_DIR and GIT_INDEX_FILE.
// Keep scans and test fixtures bound to the selected working directory.
fn command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    for (name, _) in std::env::vars_os() {
        if name.as_encoded_bytes().starts_with(b"GIT_") {
            cmd.env_remove(name);
        }
    }
    cmd
}

fn gitleaks(repo: &Path, args: &[&str], target: &Path) -> Output {
    run(command("gitleaks")
        .current_dir(repo)
        .args(args)
        .args(["--no-banner", "--redact", "--verbose"])
        .arg(format!("--exit-code={LEAKS_FOUND}"))
        .arg("--")
        .arg(target))
}

fn check(failures: &mut Vec<Failure>, scope: String, output: Output) {
    if !output.status.success() {
        let kind = if output.status.code() == Some(LEAKS_FOUND) {
            FailureKind::Leaks
        } else {
            FailureKind::ScanError
        };
        let report = String::from_utf8_lossy(&output.stdout).into_owned()
            + &String::from_utf8_lossy(&output.stderr);
        failures.push(Failure {
            scope,
            kind,
            report,
        });
    }
}

fn run(command: &mut Command) -> Output {
    command
        .output()
        .unwrap_or_else(|e| panic!("cannot run {:?}: {e}", command.get_program()))
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    fn fake_token() -> String {
        ["ghp_", "Zq8Lm3Xv7Tb2Nw9Rk4Hs6Jd1Fc5Ya0Pe8Ug3"].concat()
    }

    fn leaking_line() -> String {
        format!("token = \"{}\"\n", fake_token())
    }

    /// A git repository in a fresh directory of its own, with git isolated
    /// from the user's global and system configuration and hooks.
    struct Repo {
        base: tempfile::TempDir,
    }

    impl Repo {
        fn new(name: &str) -> Repo {
            let base = tempfile::Builder::new().prefix(name).tempdir().unwrap();
            fs::create_dir(base.path().join("repo")).unwrap();
            fs::create_dir(base.path().join("outside")).unwrap();
            let repo = Repo { base };
            repo.git(&["init", "-q"]);
            repo.write("README.md", "clean\n");
            repo.commit("start");
            repo
        }

        fn path(&self) -> PathBuf {
            self.base.path().join("repo")
        }

        fn write(&self, rel: &str, text: &str) {
            fs::write(self.path().join(rel), text).unwrap();
        }

        fn git(&self, args: &[&str]) {
            let status = command("git")
                .current_dir(self.path())
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .args([
                    "-c",
                    "user.name=test",
                    "-c",
                    "user.email=test@example.com",
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?} failed");
        }

        fn commit(&self, message: &str) {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", message]);
        }

        /// Scopes where gitleaks found secrets; a scan that failed for any
        /// other reason fails the test, so it cannot pass for a finding.
        fn scopes(&self) -> Vec<String> {
            scan(&self.path())
                .into_iter()
                .map(|f| {
                    assert_eq!(
                        f.kind,
                        FailureKind::Leaks,
                        "{} could not be scanned:\n{}",
                        f.scope,
                        f.report
                    );
                    f.scope
                })
                .collect()
        }
    }

    #[test]
    fn a_clean_repository_passes() {
        let repo = Repo::new("clean");

        assert_eq!(repo.scopes(), Vec::<String>::new());
    }

    #[test]
    fn a_secret_in_a_new_untracked_file_is_found() {
        let repo = Repo::new("untracked");
        repo.write("config.toml", &leaking_line());

        assert_eq!(repo.scopes(), ["working copy: config.toml"]);
    }

    #[test]
    fn a_secret_in_a_modified_tracked_file_is_found() {
        let repo = Repo::new("modified");
        repo.write("README.md", &leaking_line());

        assert_eq!(repo.scopes(), ["working copy: README.md"]);
    }

    #[test]
    fn a_staged_secret_is_found_after_the_working_copy_was_fixed() {
        let repo = Repo::new("staged");
        repo.write("README.md", &leaking_line());
        repo.git(&["add", "README.md"]);
        repo.write("README.md", "clean again\n");

        assert_eq!(repo.scopes(), ["index"]);
    }

    #[test]
    fn a_secret_removed_in_a_later_commit_is_found_in_the_history() {
        let repo = Repo::new("history");
        repo.write("README.md", &leaking_line());
        repo.commit("leak");
        repo.write("README.md", "clean again\n");
        repo.commit("fix");

        assert_eq!(repo.scopes(), ["history of HEAD"]);
    }

    #[test]
    fn ignored_files_links_and_deleted_paths_are_not_scanned() {
        let repo = Repo::new("skipped");
        repo.write(".gitignore", ".env\n");
        repo.write(".env", &leaking_line());
        fs::write(repo.base.path().join("outside/secret.txt"), leaking_line()).unwrap();
        symlink(
            repo.base.path().join("outside/secret.txt"),
            repo.path().join("link.txt"),
        )
        .unwrap();
        repo.write("gone.txt", "clean\n");
        repo.commit("with gone.txt");
        fs::remove_file(repo.path().join("gone.txt")).unwrap();

        assert_eq!(
            working_copy_files(&repo.path()),
            [PathBuf::from(".gitignore"), PathBuf::from("README.md")]
        );
        assert_eq!(repo.scopes(), Vec::<String>::new());
    }

    #[test]
    fn a_link_in_place_of_a_parent_directory_is_not_followed() {
        let repo = Repo::new("parent-link");
        fs::create_dir(repo.path().join("sub")).unwrap();
        repo.write("sub/inner.txt", "clean\n");
        repo.commit("with sub/inner.txt");
        fs::create_dir(repo.base.path().join("outside/sub")).unwrap();
        fs::write(
            repo.base.path().join("outside/sub/inner.txt"),
            leaking_line(),
        )
        .unwrap();
        fs::remove_dir_all(repo.path().join("sub")).unwrap();
        symlink(
            repo.base.path().join("outside/sub"),
            repo.path().join("sub"),
        )
        .unwrap();

        assert!(!working_copy_files(&repo.path()).contains(&PathBuf::from("sub/inner.txt")));
        assert!(
            !repo.scopes().iter().any(|scope| scope.contains("sub")),
            "a file outside the working copy was scanned"
        );
    }

    #[test]
    fn a_file_named_like_an_option_is_scanned_as_a_path() {
        let repo = Repo::new("dash-name");
        repo.write("--exit-code=0", &leaking_line());

        assert_eq!(repo.scopes(), ["working copy: --exit-code=0"]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_name_that_is_not_utf8_is_scanned_as_it_is() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let repo = Repo::new("bytes-name");
        let name = OsStr::from_bytes(b"leak-\xff.txt");
        fs::write(repo.path().join(name), leaking_line()).unwrap();

        assert_eq!(
            working_copy_files(&repo.path()),
            [PathBuf::from("README.md"), PathBuf::from(name)]
        );
        assert_eq!(
            repo.scopes(),
            [format!("working copy: {}", Path::new(name).display())]
        );
    }

    #[test]
    fn a_path_that_cannot_be_inspected_stops_the_scan() {
        use std::os::unix::fs::PermissionsExt;

        let repo = Repo::new("unreadable");
        fs::create_dir(repo.path().join("locked")).unwrap();
        repo.write("locked/inner.txt", "clean\n");
        repo.commit("with locked/inner.txt");
        let locked = repo.path().join("locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();

        if locked.join("inner.txt").try_exists().is_ok() {
            // Privileged users can still traverse mode 000.
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
            return;
        }
        let outcome = std::panic::catch_unwind(|| working_copy_files(&repo.path()));
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();

        let message = *outcome
            .expect_err("an unreadable path was skipped silently")
            .downcast::<String>()
            .unwrap();
        assert!(
            message.contains("locked/inner.txt") && message.contains("for the secret scan"),
            "{message}"
        );
    }
}
