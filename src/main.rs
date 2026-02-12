use anyhow::{anyhow, Context, Result};
use clap::{Parser, Subcommand};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

mod envfiles;

#[derive(Parser, Debug)]
#[command(name = "source", version, about = "source-cli: profile-based .env loader and command runner")]
struct Cli {
    /// Project directory (defaults to current dir)
    #[arg(long, global = true)]
    dir: Option<PathBuf>,

    /// Profile name (e.g., dev, prod). Some subcommands accept it as positional too.
    #[arg(long, global = true)]
    profile: Option<String>,

    /// Override env var (repeatable). Example: --set FOO=bar
    #[arg(long, global = true, value_parser = parse_key_val)]
    set: Vec<(String, String)>,

    #[command(subcommand)]
    cmd: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Run a command with env loaded for the profile
    ///
    /// Example:
    ///   source run dev -- npm start
    Run {
        /// Profile name (positional). If omitted, uses --profile or "dev"
        profile: Option<String>,

        /// Command to execute after `--`
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },

    /// Alias of run (kept for ergonomics)
    Exec {
        profile: Option<String>,
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },

    /// Print the resolved environment for a profile
    ///
    /// Example:
    ///   source print dev
    Print {
        profile: Option<String>,

        /// Output in shell-friendly format (export KEY='VAL')
        #[arg(long)]
        shell: bool,

        /// Only print keys that start with this prefix
        #[arg(long)]
        prefix: Option<String>,
    },

    /// Diff two profiles (resolved env)
    ///
    /// Example:
    ///   source diff dev prod
    Diff {
        left: String,
        right: String,
    },

    /// Validate env files for a profile
    ///
    /// - Checks parseability
    /// - Shows which files were used / missing
    /// - With --strict, missing files become errors
    Validate {
        profile: Option<String>,

        /// Error if any expected file is missing (except .env and .env.<profile> are still optional unless you want strict)
        #[arg(long)]
        strict: bool,
    },
}

fn parse_key_val(s: &str) -> std::result::Result<(String, String), String> {
    let (k, v) = s
        .split_once('=')
        .ok_or_else(|| "expected KEY=VALUE".to_string())?;
    let k = k.trim().to_string();
    if k.is_empty() {
        return Err("KEY cannot be empty".into());
    }
    Ok((k, v.to_string()))
}

fn main() -> ExitCode {
    if let Err(e) = real_main() {
        eprintln!("error: {:#}", e);
        return ExitCode::from(1);
    }
    ExitCode::from(0)
}

fn real_main() -> Result<()> {
    let cli = Cli::parse();

    let dir = cli
        .dir
        .unwrap_or(std::env::current_dir().context("failed to get current dir")?);

    match cli.cmd {
        Commands::Run { profile, command } => {
            let profile = resolve_profile(profile, cli.profile);
            run_with_profile(&dir, &profile, &cli.set, &command)?;
        }
        Commands::Exec { profile, command } => {
            let profile = resolve_profile(profile, cli.profile);
            run_with_profile(&dir, &profile, &cli.set, &command)?;
        }
        Commands::Print {
            profile,
            shell,
            prefix,
        } => {
            let profile = resolve_profile(profile, cli.profile);
            let resolved = envfiles::load_profile_env(&dir, &profile, &cli.set)
                .with_context(|| format!("failed to load env for profile '{profile}'"))?;

            let mut keys: Vec<_> = resolved.keys().cloned().collect();
            keys.sort();

            for k in keys {
                if let Some(pref) = &prefix {
                    if !k.starts_with(pref) {
                        continue;
                    }
                }
                let v = resolved.get(&k).unwrap();
                if shell {
                    // safe-ish quoting for bash/zsh: single-quote and escape single quotes.
                    let quoted = shell_single_quote(v);
                    println!("export {}={}", k, quoted);
                } else {
                    println!("{}={}", k, v);
                }
            }
        }
        Commands::Diff { left, right } => {
            let left_env = envfiles::load_profile_env(&dir, &left, &cli.set)
                .with_context(|| format!("failed to load env for '{left}'"))?;
            let right_env = envfiles::load_profile_env(&dir, &right, &cli.set)
                .with_context(|| format!("failed to load env for '{right}'"))?;

            let mut all_keys: BTreeSet<String> = BTreeSet::new();
            all_keys.extend(left_env.keys().cloned());
            all_keys.extend(right_env.keys().cloned());

            for k in all_keys {
                let lv = left_env.get(&k);
                let rv = right_env.get(&k);
                if lv == rv {
                    continue;
                }
                match (lv, rv) {
                    (Some(l), Some(r)) => println!("~ {}: {} -> {}", k, l, r),
                    (None, Some(r)) => println!("+ {}={}", k, r),
                    (Some(l), None) => println!("- {}={}", k, l),
                    (None, None) => {}
                }
            }
        }
        Commands::Validate { profile, strict } => {
            let profile = resolve_profile(profile, cli.profile);
            let plan = envfiles::resolution_plan(&dir, &profile);

            println!("profile: {}", profile);
            println!("dir: {}", dir.display());
            println!("resolution order (later overrides earlier):");

            let mut missing: Vec<PathBuf> = vec![];

            for (idx, p) in plan.iter().enumerate() {
                let exists = p.exists();
                println!(
                    "  {}. {} {}",
                    idx + 1,
                    p.file_name()
                        .and_then(|x| x.to_str())
                        .unwrap_or("<invalid>"),
                    if exists { "(found)" } else { "(missing)" }
                );
                if !exists {
                    missing.push(p.clone());
                } else {
                    // attempt parse
                    envfiles::load_env_file(p).with_context(|| {
                        format!("failed parsing file: {}", p.display())
                    })?;
                }
            }

            if strict && !missing.is_empty() {
                return Err(anyhow!(
                    "missing expected env files: {}",
                    missing
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }

            // show duplicate keys across files (informational)
            let dups = envfiles::find_duplicates_across_files(&plan)?;
            if !dups.is_empty() {
                println!("\nkeys defined in multiple files (override will apply):");
                for (k, files) in dups {
                    let names: Vec<String> = files
                        .into_iter()
                        .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
                        .collect();
                    println!("  {}: {}", k, names.join(", "));
                }
            }

            println!("\nvalidate: ok");
        }
    }

    Ok(())
}

fn resolve_profile(positional: Option<String>, flag: Option<String>) -> String {
    positional
        .or(flag)
        .unwrap_or_else(|| "dev".to_string())
}

fn shell_single_quote(s: &str) -> String {
    // Wrap in single quotes; escape embedded single quotes: ' -> '\'' (close, escape, reopen)
    let mut out = String::from("'");
    for ch in s.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

fn run_with_profile(dir: &Path, profile: &str, sets: &[(String, String)], command: &[String]) -> Result<()> {
    if command.is_empty() {
        return Err(anyhow!("missing command (use `-- <cmd>`)"));
    }

    let resolved = envfiles::load_profile_env(dir, profile, sets)
        .with_context(|| format!("failed to load env for profile '{profile}'"))?;

    let mut cmd = Command::new(&command[0]);
    if command.len() > 1 {
        cmd.args(&command[1..]);
    }
    cmd.current_dir(dir);
    cmd.envs(resolved);

    // inherit stdio for interactive behavior
    let status = cmd.status().with_context(|| format!("failed to spawn {}", command[0]))?;

    // propagate exit code like a good CLI citizen
    match status.code() {
        Some(code) => std::process::exit(code),
        None => {
            // On Unix, terminated by signal
            #[cfg(unix)]
            {
                use std::os::unix::process::ExitStatusExt;
                if let Some(sig) = status.signal() {
                    // Conventional: 128 + signal
                    std::process::exit(128 + sig);
                }
            }
            std::process::exit(1);
        }
    }
}
