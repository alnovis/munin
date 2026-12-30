"""Check that each deliberate fault breaks a named test in a scratch copy."""

import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
SEARCH = "src/store/search.rs"
STORE = "src/store/mod.rs"
HISTORY = "history_matches_operations"
RANKING = "scope_and_limit_preserve_ranked_prefixes"

# Source, first match, replacement, expected failing property.
MUTATIONS = [
    (SEARCH, "AND (:inactive OR e.status = 'active')", "AND (:inactive OR 1)", HISTORY),
    (SEARCH, "(1..=max)", "(1..max)", RANKING),
    (SEARCH, "0.5_f64.powf", "1.0_f64.powf", "decay_is_monotone_and_deep_history_is_stable"),
    (STORE, "if old_owner != owner", "if false && old_owner != owner", HISTORY),
    (SEARCH, "WHEN 0 THEN e.project = :project", "WHEN 0 THEN 1", RANKING),
    (SEARCH, "ORDER BY score DESC",
     "AND e.id IN (SELECT id FROM entries ORDER BY id DESC LIMIT :limit) ORDER BY score DESC",
     RANKING),
    (STORE, "related_id, at) VALUES (?1, ?2, ?3, ?4)",
     "related_id, at) SELECT ?1, ?2, ?3, ?4 WHERE 0", HISTORY),
]


def run(directory):
    command = ["cargo", "test", "--offline", "--locked", "--test", "properties"]
    return subprocess.run(command, cwd=directory, text=True, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, env={**os.environ,
                          "CARGO_TARGET_DIR": str(directory / "target"),
                          "CARGO_TERM_COLOR": "never"})


def main():
    with tempfile.TemporaryDirectory(prefix="munin-mutants-") as tmp:
        directory = Path(tmp).resolve()
        for name in ["Cargo.toml", "Cargo.lock", "xtask/Cargo.toml"]:
            (directory / name).parent.mkdir(exist_ok=True)
            shutil.copyfile(ROOT / name, directory / name)
        for name in ["src", "tests", "xtask/src"]:
            shutil.copytree(ROOT / name, directory / name, symlinks=True)
        clean = run(directory)
        if clean.returncode:
            raise SystemExit(clean.stdout)
        for name, old, new, test in MUTATIONS:
            path = directory / name
            if path.resolve() != path or not path.is_file():
                raise SystemExit(f"expected a regular file: {path}")
            original = path.read_text()
            if old not in original:
                raise SystemExit(f"stale mutation in {name}: {old}")
            path.write_text(original.replace(old, new, 1))
            result = run(directory)
            path.write_text(original)
            if result.returncode == 0 or f"test {test} ... FAILED" not in result.stdout:
                raise SystemExit(f"{old} did not fail {test}\n{result.stdout}")
            print(f"caught by {test}: {old}", flush=True)


if __name__ == "__main__":
    main()
