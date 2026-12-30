use std::collections::BTreeMap;
use std::path::{Component, Path};

use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Project {
    format: u32,
    project: String,
    check: String,
    docs: BTreeMap<String, String>,
    decisions: BTreeMap<String, Decision>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    status: Status,
    record: String,
    #[serde(default)]
    evidence: Vec<String>,
    replaced_by: Option<String>,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Status {
    Proposed,
    Accepted,
    Rejected,
    Superseded,
}

fn validate(root: &Path, text: &str) -> Result<(), String> {
    let project: Project = toml::from_str(text).map_err(|e| e.to_string())?;
    if project.format != 1 || project.project.trim().is_empty() || project.check.trim().is_empty() {
        return Err("expected format 1, nonempty project and check".into());
    }
    for role in [
        "context",
        "architecture",
        "requirements",
        "development",
        "security",
    ] {
        if !project.docs.contains_key(role) {
            return Err(format!("missing docs.{role}"));
        }
    }
    let file = |path: &str| {
        let mut current = root.to_path_buf();
        for part in Path::new(path).components() {
            if !matches!(part, Component::Normal(_)) {
                return Err(format!("expected a repository-relative path: {path}"));
            }
            current.push(part);
            if current.is_symlink() {
                return Err(format!("symbolic link in path: {path}"));
            }
        }
        if !current.is_file() {
            return Err(format!("missing file: {path}"));
        }
        Ok(())
    };
    for path in project.docs.values() {
        file(path)?;
    }
    for (id, decision) in &project.decisions {
        if !id
            .strip_prefix("ADR-")
            .is_some_and(|s| s.len() == 4 && s.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err(format!("expected ADR-NNNN, got {id}"));
        }
        file(&decision.record)?;
        if decision.status == Status::Accepted && decision.evidence.is_empty() {
            return Err(format!("{id}: accepted decisions need evidence"));
        }
        for path in &decision.evidence {
            file(path)?;
        }
        if (decision.status == Status::Superseded) != decision.replaced_by.is_some() {
            return Err(format!(
                "{id}: replaced_by is required only for superseded decisions"
            ));
        }
        let mut current = decision;
        for _ in 0..project.decisions.len() {
            let Some(next) = &current.replaced_by else {
                break;
            };
            current = project
                .decisions
                .get(next)
                .ok_or_else(|| format!("{id}: unknown successor {next}"))?;
        }
        if decision.status == Status::Superseded && current.status != Status::Accepted {
            return Err(format!(
                "{id}: replacement chain must end in an accepted decision"
            ));
        }
    }
    Ok(())
}

pub fn check(root: &Path) -> Result<(), String> {
    let path = root.join("project.toml");
    if path.is_symlink() || !path.is_file() {
        return Err("expected a regular manifest file".into());
    }
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    validate(root, &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_metadata_is_current() {
        check(&crate::workspace_root()).unwrap();
    }

    #[test]
    fn rejects_missing_evidence_and_cyclic_replacements() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("doc"), "").unwrap();
        let base = r#"format=1
project="demo"
check="make check"
[docs]
context="doc"
architecture="doc"
requirements="doc"
security="doc"
development="doc"
[decisions.ADR-0001]
record="doc"
"#;
        let check = |fields: &str| validate(tmp.path(), &format!("{base}{fields}"));
        assert!(check("status='accepted'\nevidence=['doc']").is_ok());
        assert!(check("status='accepted'").unwrap_err().contains("evidence"));
        assert!(
            check("status='accepted'\nevidence=['../doc']")
                .unwrap_err()
                .contains("relative")
        );
        assert!(
            check("status='superseded'\nreplaced_by='ADR-0001'")
                .unwrap_err()
                .contains("chain")
        );
        assert!(
            check("status='superseded'\nreplaced_by='ADR-0002'")
                .unwrap_err()
                .contains("unknown")
        );
    }
}
