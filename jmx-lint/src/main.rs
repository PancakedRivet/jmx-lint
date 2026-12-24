use std::io;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;

mod config;
mod lints;
mod paths;

use lints::Lints;

#[derive(Parser)]
#[command(version, about = "Parse and lint JMX files")]
struct Args {
    /// JMX files, directories, or quoted recursive wildcard paths
    #[arg(value_name = "PATH", required = true)]
    files: Vec<PathBuf>,

    #[command(flatten)]
    lints: Lints,

    /// Read configuration from a YAML file
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,

    /// Do not read a configuration file
    #[arg(long, num_args = 0..=1, require_equals = true, default_missing_value = "true", default_value_t = false, action = clap::ArgAction::Set)]
    no_config: bool,

    /// Maximum number of lints to run concurrently (default: all selected lints)
    #[arg(long, value_name = "N")]
    concurrency: Option<NonZeroUsize>,
}

fn main() -> ExitCode {
    let mut args = Args::parse();
    if args.no_config && args.config.is_some() {
        eprintln!("jmx-lint: --config cannot be combined with --no-config=true");
        return ExitCode::from(2);
    }
    if let Some(path) = args.config.clone() {
        match config::Config::read(&path).and_then(|config| {
            config
                .apply(&mut args)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
        }) {
            Ok(()) => {}
            Err(error) => {
                eprintln!("jmx-lint: {}: {error}", path.display());
                return ExitCode::FAILURE;
            }
        }
    }
    let discovery = paths::Discovery::from_inputs(&args.files);
    let mut errors = discovery.errors;
    for file in discovery.files {
        match lints::lint_file(&file, &args.lints, args.concurrency) {
            Ok(diagnostics) if diagnostics.is_empty() => {
                println!("Parsed {}", file.display());
            }
            Ok(diagnostics) => {
                for diagnostic in diagnostics {
                    errors.push(format!("{}: {diagnostic}", file.display()));
                }
            }
            Err(error) => {
                errors.push(format!("{}: {error}", file.display()));
            }
        }
    }
    if errors.is_empty() {
        ExitCode::SUCCESS
    } else {
        for error in errors {
            eprintln!("jmx-lint: {error}");
        }
        ExitCode::FAILURE
    }
}
