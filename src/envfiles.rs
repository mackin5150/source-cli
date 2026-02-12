use anyhow::{Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Build the ordered list of env files for a profile.
/// Later files override earlier ones.
pub fn resolution_plan(dir: &Path, profile: &str) -> Vec<PathBuf> {
    vec![
        dir.join(".env"),
        dir.join(format!(".env.{profile}")),
        dir.join(".env.local"),
        dir.join(format!(".env.{profile}.local")),
    ]
}

/// Load and merge env for a profile, applying overrides.
/// Missing files are allowed.
pub fn load_profile_env(
    dir: &Path,
    profile: &str,
    overrides: &[(String, String)],
) -> Result<BTreeMap<String, String>> {
    let plan = resolution_plan(dir, profile);

    let mut merged: BTreeMap<String, String> = BTreeMap::new();

    for p in plan.iter() {
        if !p.exists() {
            continue;
        }
        let kvs = load_env_file(p).with_context(|| format!("parsing {}", p.display()))?;
        for (k, v) in kvs {
            merged.insert(k, v);
        }
    }

    // Apply CLI overrides last (highest precedence)
    for (k, v) in overrides {
        merged.insert(k.clone(), v.clone());
    }

    Ok(merged)
}

/// Parse a dotenv file into key/value pairs.
///
/// We use dotenvy’s parser (handles comments, basic quoting).
pub fn load_env_file(path: &Path) -> Result<Vec<(String, String)>> {
    let iter = dotenvy::from_filename_iter(path)
        .with_context(|| format!("failed reading {}", path.display()))?;

    let mut out = Vec::new();
    for item in iter {
        let (k, v) = item.with_context(|| format!("invalid line in {}", path.display()))?;
        out.push((k, v));
    }
    Ok(out)
}

/// Find keys defined in multiple files (informational for validate).
pub fn find_duplicates_across_files(plan: &[PathBuf]) -> Result<BTreeMap<String, Vec<PathBuf>>> {
    let mut key_to_files: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();

    for p in plan {
        if !p.exists() {
            continue;
        }
        let kvs = load_env_file(p)?;
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for (k, _) in kvs {
            // only record once per file even if repeated inside same file
            if seen.insert(k.clone()) {
                key_to_files.entry(k).or_default().push(p.clone());
            }
        }
    }

    key_to_files.retain(|_, files| files.len() > 1);
    Ok(key_to_files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use tempfile::tempdir;
    use std::fs;

    #[test]
    fn merge_order_works() -> Result<()> {
        let td = tempdir()?;
        let dir = td.path();

        fs::write(dir.join(".env"), "A=1\nB=base\n")?;
        fs::write(dir.join(".env.dev"), "B=dev\nC=3\n")?;
        fs::write(dir.join(".env.local"), "C=local\nD=4\n")?;
        fs::write(dir.join(".env.dev.local"), "D=devlocal\nE=5\n")?;

        let merged = load_profile_env(dir, "dev", &[])?;

        assert_eq!(merged.get("A").unwrap(), "1");
        assert_eq!(merged.get("B").unwrap(), "dev");       // overrides base
        assert_eq!(merged.get("C").unwrap(), "local");     // overrides dev
        assert_eq!(merged.get("D").unwrap(), "devlocal");  // overrides local
        assert_eq!(merged.get("E").unwrap(), "5");

        Ok(())
    }

    #[test]
    fn cli_overrides_win() -> Result<()> {
        let td = tempdir()?;
        let dir = td.path();

        fs::write(dir.join(".env"), "X=1\n")?;
        fs::write(dir.join(".env.dev"), "X=2\n")?;

        let merged = load_profile_env(dir, "dev", &[("X".into(), "999".into())])?;
        assert_eq!(merged.get("X").unwrap(), "999");
        Ok(())
    }

    #[test]
    fn resolution_plan_is_correct() {
        let dir = Path::new("/tmp/project");
        let plan = resolution_plan(dir, "prod");
        let names: Vec<String> = plan
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert_eq!(
            names,
            vec![
                ".env",
                ".env.prod",
                ".env.local",
                ".env.prod.local",
            ]
        );
    }
}
