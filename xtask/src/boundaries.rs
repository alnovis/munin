use std::fs;
use std::path::Path;

use syn::visit::{self, Visit};

const DIRECT: &[&str] = &[
    "clap",
    "libc",
    "regex",
    "rmcp",
    "rusqlite",
    "schemars",
    "serde",
    "serde_json",
    "sha2",
    "thiserror",
    "tokio",
    "toml",
];

// Check package names, including renamed dependencies and platform-specific ones.
fn dependencies(table: &toml::Table, errors: &mut Vec<String>) {
    for section in ["dependencies", "build-dependencies", "dev-dependencies"] {
        if let Some(deps) = table.get(section).and_then(toml::Value::as_table) {
            for (key, spec) in deps {
                let name = spec
                    .get("package")
                    .and_then(toml::Value::as_str)
                    .unwrap_or(key);
                let allowed = match section {
                    "dependencies" => DIRECT.contains(&name) && key == name,
                    "dev-dependencies" => name == "tempfile",
                    _ => false,
                };
                if !allowed {
                    errors.push(format!(
                        "Cargo.toml: review {section}.{key} ({name}) against ADR 0001"
                    ));
                }
            }
        }
    }
    if let Some(targets) = table.get("target").and_then(toml::Value::as_table) {
        for target in targets.values() {
            dependencies(target.as_table().unwrap(), errors);
        }
    }
}

struct Paths<'a> {
    file: &'a Path,
    errors: &'a mut Vec<String>,
}

impl Paths<'_> {
    fn check(&mut self, ident: &syn::Ident) {
        let name = ident.to_string();
        let storage = self.file.starts_with("src/store");
        let forbidden = match name.trim_start_matches("r#") {
            "rusqlite" => !storage && self.file != Path::new("src/error.rs"),
            "mcp" | "rmcp" | "clap" | "render" | "hook" => {
                storage || self.file == Path::new("src/model.rs")
            }
            "store" => self.file == Path::new("src/model.rs"),
            _ => false,
        };
        if forbidden {
            self.errors.push(format!(
                "{}:{}: {ident} crosses the boundary in ADR 0001",
                self.file.display(),
                ident.span().start().line
            ));
        }
    }
}

impl<'ast> Visit<'ast> for Paths<'_> {
    fn visit_path_segment(&mut self, node: &'ast syn::PathSegment) {
        self.check(&node.ident);
        visit::visit_path_segment(self, node);
    }

    fn visit_use_tree(&mut self, node: &'ast syn::UseTree) {
        match node {
            syn::UseTree::Path(p) => self.check(&p.ident),
            syn::UseTree::Name(n) => self.check(&n.ident),
            syn::UseTree::Rename(r) => self.check(&r.ident),
            _ => {}
        }
        visit::visit_use_tree(self, node);
    }

    fn visit_item_extern_crate(&mut self, node: &'ast syn::ItemExternCrate) {
        self.check(&node.ident);
    }
}

pub fn violations(root: &Path) -> Vec<String> {
    let mut errors = Vec::new();
    let manifest = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    dependencies(&manifest.parse().unwrap(), &mut errors);
    for path in super::rust_files(&root.join("src")) {
        let file = path.strip_prefix(root).unwrap();
        let source = fs::read_to_string(&path).unwrap();
        let ast = syn::parse_file(&source).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        Paths {
            file,
            errors: &mut errors,
        }
        .visit_file(&ast);
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boundaries_hold() {
        let errors = violations(&super::super::workspace_root());
        assert!(errors.is_empty(), "{}", errors.join("\n"));
    }

    #[test]
    fn detects_qualified_paths_and_renamed_imports() {
        let mut errors = Vec::new();
        for (file, source) in [
            ("src/store/mod.rs", "use crate::{model, mcp as transport};"),
            ("src/model.rs", "type Db = rusqlite::Connection;"),
            ("src/main.rs", "use rusqlite as db;"),
        ] {
            Paths {
                file: Path::new(file),
                errors: &mut errors,
            }
            .visit_file(&syn::parse_file(source).unwrap());
        }
        assert_eq!(errors.len(), 3, "{errors:?}");
    }

    #[test]
    fn checks_target_and_build_dependencies() {
        let mut errors = Vec::new();
        dependencies(
            &r#"
            [target.'cfg(unix)'.dependencies]
            serde = { package = "other", version = "1" }
            [build-dependencies]
            clap = "4"
        "#
            .parse()
            .unwrap(),
            &mut errors,
        );
        assert_eq!(errors.len(), 2);
    }
}
