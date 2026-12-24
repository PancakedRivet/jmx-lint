use std::fs;
use std::io;
use std::num::NonZeroUsize;
use std::path::Path;

use serde::Deserialize;

use crate::{Args, lints::jmeter_version};

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    linters: Linters,
    run: Run,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Linters {
    enable: Vec<Lint>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Run {
    concurrency: Option<NonZeroUsize>,
    #[serde(rename = "jmeter-version")]
    jmeter_version: Option<jmeter_version::Version>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Lint {
    ModuleControllerLinks,
    UnusedProperties,
    UnusedVariables,
    JavascriptEngine,
    HttpClient,
    TransactionControllerNames,
    TransactionChildNames,
    UniqueResultNames,
    JmeterVersion,
}

impl Config {
    pub fn read(path: &Path) -> io::Result<Self> {
        let contents = fs::read(path)?;
        serde_saphyr::from_slice(&contents)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }

    pub fn apply(self, args: &mut Args) -> Result<(), &'static str> {
        let mut require_jmeter_version = false;
        for lint in self.linters.enable {
            match lint {
                Lint::ModuleControllerLinks => args.lints.module_controller_links = true,
                Lint::UnusedProperties => args.lints.unused_properties = true,
                Lint::UnusedVariables => args.lints.unused_variables = true,
                Lint::JavascriptEngine => args.lints.javascript_engine = true,
                Lint::HttpClient => args.lints.http_client = true,
                Lint::TransactionControllerNames => args.lints.transaction_controller_names = true,
                Lint::TransactionChildNames => args.lints.transaction_child_names = true,
                Lint::UniqueResultNames => args.lints.unique_result_names = true,
                Lint::JmeterVersion => require_jmeter_version = true,
            }
        }

        args.concurrency = args.concurrency.or(self.run.concurrency);
        args.lints.jmeter_version = args.lints.jmeter_version.take().or(self.run.jmeter_version);
        if require_jmeter_version && args.lints.jmeter_version.is_none() {
            return Err("jmeter-version requires run.jmeter-version or --jmeter-version");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::{Args, Config};

    #[test]
    fn enables_all_lints_and_applies_concurrency_precedence() {
        let yaml = r#"
linters:
  enable:
    - module-controller-links
    - unused-properties
    - unused-variables
    - javascript-engine
    - http-client
    - transaction-controller-names
    - transaction-child-names
    - unique-result-names
    - jmeter-version
run:
  concurrency: 2
  jmeter-version: "5.6"
"#;
        for (extra, expected) in [(vec![], 2), (vec!["--concurrency", "3"], 3)] {
            let mut command = vec!["jmx-lint", "plan.jmx"];
            command.extend(extra);
            let mut args = Args::try_parse_from(command).expect("parse CLI");
            let config: Config = serde_saphyr::from_str(yaml).expect("parse config");
            config.apply(&mut args).expect("apply config");
            assert_eq!(args.lints.selected().len(), 9);
            assert_eq!(
                args.concurrency.map(std::num::NonZeroUsize::get),
                Some(expected)
            );
        }
    }

    #[test]
    fn rejects_ambiguous_or_invalid_settings() {
        for yaml in [
            "run:\n  concurrency: 1\n  concurrency: 2\n",
            "run:\n  concurrency: -1\n",
            "linters:\n  enable: [unknown-lint]\n",
            "linters:\n  enable: []\n---\nrun:\n  concurrency: 2\n",
        ] {
            assert!(serde_saphyr::from_str::<Config>(yaml).is_err(), "{yaml}");
        }
    }
}
