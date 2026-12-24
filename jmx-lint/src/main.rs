use std::fs::{self, File};
use std::io::{self, BufRead, BufReader};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use clap::Parser;
use quick_xml::events::Event;
use quick_xml::reader::Reader;

mod config;
mod http_client;
mod javascript;
mod jmeter_elements;
mod jmeter_version;
mod jmx;
mod paths;
mod properties;
mod suppressions;
mod transaction_children;
mod transaction_names;
mod unique_result_names;

use suppressions::Suppressions;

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

#[derive(clap::Args, Clone, Default)]
#[expect(clippy::struct_excessive_bools, reason = "Independent CLI flags")]
struct Lints {
    /// Check module controller links
    #[arg(long)]
    module_controller_links: bool,

    #[arg(long, help = "Check that user-set JMeter properties are read")]
    unused_properties: bool,

    #[arg(long, help = "Check that user-set JMeter variables are read")]
    unused_variables: bool,

    #[arg(
        long,
        help = "Check JSR223 samplers and processors for JavaScript engines"
    )]
    javascript_engine: bool,

    #[arg(
        long,
        help = "Check that HTTP samplers use HttpClient4 instead of Java"
    )]
    http_client: bool,

    #[arg(long, help = "Check that transaction controller labels end in .txn")]
    transaction_controller_names: bool,

    #[arg(
        long,
        help = "Check result labels against their transaction controller stem"
    )]
    transaction_child_names: bool,

    #[arg(
        long,
        help = "Check that sampler and transaction result names are unique"
    )]
    unique_result_names: bool,

    #[arg(
        long,
        value_name = "VERSION",
        help = "Check the JMeter version saved in each JMX file"
    )]
    jmeter_version: Option<jmeter_version::Version>,
}

impl Lints {
    fn selected(&self) -> Vec<Self> {
        [
            Self {
                module_controller_links: self.module_controller_links,
                ..Self::default()
            },
            Self {
                unused_properties: self.unused_properties,
                ..Self::default()
            },
            Self {
                unused_variables: self.unused_variables,
                ..Self::default()
            },
            Self {
                javascript_engine: self.javascript_engine,
                ..Self::default()
            },
            Self {
                http_client: self.http_client,
                ..Self::default()
            },
            Self {
                transaction_controller_names: self.transaction_controller_names,
                ..Self::default()
            },
            Self {
                transaction_child_names: self.transaction_child_names,
                ..Self::default()
            },
            Self {
                unique_result_names: self.unique_result_names,
                ..Self::default()
            },
            Self {
                jmeter_version: self.jmeter_version.clone(),
                ..Self::default()
            },
        ]
        .into_iter()
        .filter(|lint| {
            lint.module_controller_links
                || lint.unused_properties
                || lint.unused_variables
                || lint.javascript_engine
                || lint.http_client
                || lint.transaction_controller_names
                || lint.transaction_child_names
                || lint.unique_result_names
                || lint.jmeter_version.is_some()
        })
        .collect()
    }
}

fn run_parallel<T: Sync, R: Send>(
    items: &[T],
    concurrency: NonZeroUsize,
    run: impl Fn(&T) -> R + Sync,
) -> io::Result<Vec<R>> {
    let next = AtomicUsize::new(0);
    thread::scope(|scope| {
        let mut workers = Vec::new();
        let mut failure = None;
        for _ in 0..concurrency.get().min(items.len()) {
            let next = &next;
            let run = &run;
            match thread::Builder::new().spawn_scoped(scope, move || {
                let mut results = Vec::new();
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(index) else {
                        break;
                    };
                    results.push((index, run(item)));
                }
                results
            }) {
                Ok(worker) => workers.push(worker),
                Err(error) => {
                    failure = Some(error);
                    break;
                }
            }
        }
        let mut results = Vec::new();
        for worker in workers {
            match worker.join() {
                Ok(worker_results) => results.extend(worker_results),
                Err(_) => {
                    failure.get_or_insert_with(|| io::Error::other("lint worker panicked"));
                }
            }
        }
        if let Some(error) = failure {
            return Err(error);
        }
        results.sort_unstable_by_key(|(index, _)| *index);
        Ok(results.into_iter().map(|(_, result)| result).collect())
    })
}

fn lint_file(file: &Path, args: &Args) -> io::Result<Vec<String>> {
    let selected = args.lints.selected();
    if selected.is_empty() {
        return File::open(file).and_then(|file| {
            parse_xml(
                BufReader::new(file),
                args.lints.clone(),
                &Suppressions::default(),
            )
        });
    }
    let input = fs::read(file)?;
    let suppressions = Suppressions::read(input.as_slice())?;
    let concurrency = args.concurrency.map_or(selected.len(), NonZeroUsize::get);
    let concurrency =
        NonZeroUsize::new(concurrency).ok_or_else(|| io::Error::other("no lints selected"))?;
    let results = run_parallel(&selected, concurrency, |lint| {
        parse_xml(input.as_slice(), lint.clone(), &suppressions)
    })?;
    let mut diagnostics = suppressions.diagnostics;
    for result in results {
        diagnostics.extend(result?);
    }
    Ok(diagnostics)
}

fn validate_eof(open_elements: &[()], has_root: bool) -> io::Result<()> {
    let error = if !open_elements.is_empty() {
        Some("XML has unclosed elements")
    } else if !has_root {
        Some("XML has no root element")
    } else {
        None
    };
    if let Some(error) = error {
        return Err(io::Error::new(io::ErrorKind::InvalidData, error));
    }
    Ok(())
}

struct Collectors {
    module: Option<jmx::Collector>,
    properties: Option<properties::Collector>,
    variables: Option<properties::Collector>,
    javascript: Option<javascript::Collector>,
    http_client: Option<http_client::Collector>,
    transaction_names: Option<transaction_names::Collector>,
    transaction_children: Option<transaction_children::Collector>,
    unique_result_names: Option<unique_result_names::Collector>,
    jmeter_version: Option<jmeter_version::Collector>,
}

impl Collectors {
    fn new(lints: Lints) -> Self {
        Self {
            module: lints.module_controller_links.then(jmx::Collector::default),
            properties: lints.unused_properties.then(properties::Collector::default),
            variables: lints
                .unused_variables
                .then(properties::Collector::variables),
            javascript: lints.javascript_engine.then(javascript::Collector::default),
            http_client: lints.http_client.then(http_client::Collector::default),
            transaction_names: lints
                .transaction_controller_names
                .then(transaction_names::Collector::default),
            transaction_children: lints
                .transaction_child_names
                .then(transaction_children::Collector::default),
            unique_result_names: lints
                .unique_result_names
                .then(unique_result_names::Collector::default),
            jmeter_version: lints.jmeter_version.map(jmeter_version::Collector::new),
        }
    }

    fn event(
        &mut self,
        event: &Event<'_>,
        position: u64,
        suppressions: &Suppressions,
    ) -> io::Result<()> {
        if let Some(collector) = &mut self.module {
            collector.event(
                event,
                position,
                suppressions.contains("module-controller-links", position),
            )?;
        }
        if let Some(properties) = &mut self.properties {
            properties.event(
                event,
                position,
                suppressions.contains("unused-properties", position),
            )?;
        }
        if let Some(variables) = &mut self.variables {
            variables.event(
                event,
                position,
                suppressions.contains("unused-variables", position),
            )?;
        }
        if let Some(javascript) = &mut self.javascript {
            javascript.event(
                event,
                position,
                suppressions.contains("javascript-engine", position),
            )?;
        }
        if let Some(http_client) = &mut self.http_client {
            http_client.event(
                event,
                position,
                suppressions.contains("http-client", position),
            )?;
        }
        if let Some(transaction_names) = &mut self.transaction_names {
            transaction_names.event(
                event,
                position,
                suppressions.contains("transaction-controller-names", position),
            )?;
        }
        if let Some(transaction_children) = &mut self.transaction_children {
            transaction_children.event(
                event,
                position,
                suppressions.contains("transaction-child-names", position),
            )?;
        }
        if let Some(unique_result_names) = &mut self.unique_result_names {
            unique_result_names.event(
                event,
                position,
                suppressions.contains("unique-result-names", position),
            )?;
        }
        if let Some(jmeter_version) = &mut self.jmeter_version {
            jmeter_version.event(
                event,
                position,
                suppressions.contains("jmeter-version", position),
            )?;
        }
        Ok(())
    }

    fn diagnostics(self, suppressions: &Suppressions) -> Vec<String> {
        let mut diagnostics = self
            .module
            .map_or_else(Vec::new, |collector| collector.diagnostics(suppressions));
        if let Some(properties) = self.properties {
            diagnostics.extend(properties.diagnostics());
        }
        if let Some(variables) = self.variables {
            diagnostics.extend(variables.diagnostics());
        }
        if let Some(javascript) = self.javascript {
            diagnostics.extend(javascript.diagnostics());
        }
        if let Some(http_client) = self.http_client {
            diagnostics.extend(http_client.diagnostics(suppressions));
        }
        if let Some(transaction_names) = self.transaction_names {
            diagnostics.extend(transaction_names.diagnostics());
        }
        if let Some(transaction_children) = self.transaction_children {
            diagnostics.extend(transaction_children.diagnostics());
        }
        if let Some(unique_result_names) = self.unique_result_names {
            diagnostics.extend(unique_result_names.diagnostics());
        }
        if let Some(jmeter_version) = self.jmeter_version {
            diagnostics.extend(jmeter_version.diagnostics());
        }
        diagnostics
    }
}

fn parse_xml(
    input: impl BufRead,
    lints: Lints,
    suppressions: &Suppressions,
) -> io::Result<Vec<String>> {
    let mut reader = Reader::from_reader(input);
    reader.config_mut().check_comments = true;
    let mut buffer = Vec::new();
    let mut open_elements = Vec::new();
    let mut has_root = false;
    let mut collectors = Collectors::new(lints);

    loop {
        let position = reader.buffer_position();
        let event = reader.read_event_into(&mut buffer).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("XML error at byte {}: {error}", reader.error_position()),
            )
        })?;

        collectors.event(&event, position, suppressions)?;
        match event {
            Event::Start(ref element) | Event::Empty(ref element) => {
                if open_elements.is_empty() {
                    if has_root {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "XML has more than one root element",
                        ));
                    }
                    has_root = true;
                }
                for attribute in element.attributes() {
                    attribute.map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
                }
                if matches!(event, Event::Start(_)) {
                    open_elements.push(());
                }
            }
            Event::End(_) => {
                open_elements.pop();
            }
            Event::Text(ref text)
                if open_elements.is_empty()
                    && !text.bytes().all(|byte| byte.is_ascii_whitespace()) =>
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "XML contains text outside the root element",
                ));
            }
            Event::CData(_) | Event::GeneralRef(_) if open_elements.is_empty() => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "XML contains content outside the root element",
                ));
            }
            Event::Eof => {
                validate_eof(&open_elements, has_root)?;
                return Ok(collectors.diagnostics(suppressions));
            }
            _ => {}
        }
        buffer.clear();
    }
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
        match lint_file(&file, &args) {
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

#[cfg(test)]
mod tests {
    use super::{Lints, Suppressions, parse_xml as parse_document, run_parallel};
    use std::io::Cursor;
    use std::num::NonZeroUsize;
    use std::sync::Barrier;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn parse_xml(
        input: impl std::io::BufRead,
        module_controller_links: bool,
    ) -> std::io::Result<Vec<String>> {
        parse_document(
            input,
            Lints {
                module_controller_links,
                ..Lints::default()
            },
            &Suppressions::default(),
        )
    }

    #[test]
    fn parses_nested_and_empty_elements() {
        assert!(
            parse_xml(
                Cursor::new(r#"<?xml version="1.0"?><root><item id="1"/><item>text</item></root>"#),
                false
            )
            .is_ok()
        );
    }

    #[test]
    fn rejects_invalid_document_structure() {
        for xml in [
            "",
            "<root>",
            "<root></wrong>",
            "<root/><other/>",
            "text<root/>",
            "<root/>text",
            "<root attr/>",
        ] {
            for enabled in [false, true] {
                assert!(
                    parse_xml(Cursor::new(xml), enabled).is_err(),
                    "accepted {xml:?}"
                );
            }
        }
    }

    #[test]
    fn module_links_require_the_full_path_and_a_selected_target() {
        let valid = include_str!("../tests/fixtures/module-links-valid.jmx");
        let wrong_parent = valid.replace(
            r#"<stringProp name="2">Group</stringProp>"#,
            r#"<stringProp name="2">Other Group</stringProp>"#,
        );
        let errors = parse_xml(Cursor::new(wrong_parent), true).expect("parse XML");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("Other Group"));

        let empty_path = valid.replace(
            r#"<stringProp name="0">Synthetic root</stringProp>
            <stringProp name="1">Plan &amp; Test</stringProp>
            <stringProp name="2">Group</stringProp>
            <stringProp name="3"><![CDATA[Target &]]> &#79;ne</stringProp>"#,
            "",
        );
        let errors = parse_xml(Cursor::new(empty_path), true).expect("parse XML");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("<no target selected>"));
    }

    #[test]
    fn duplicate_paths_use_the_last_matching_element() {
        let valid = include_str!("../tests/fixtures/module-links-valid.jmx");
        let duplicate = valid.replace(
            r#"<GenericController testname="Target &amp; One" enabled="false"/>
        <hashTree/>"#,
            r#"<GenericController testname="Target &amp; One" enabled="false"/>
        <hashTree/>
        <HTTPSamplerProxy testname="Target &amp; One"/>
        <hashTree/>"#,
        );
        let errors = parse_xml(Cursor::new(duplicate), true).expect("parse XML");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("Forward link"));
    }

    #[test]
    fn skips_module_collector_when_lint_is_disabled() {
        let xml = "<jmeterTestPlan><hashTree><hashTree/></hashTree></jmeterTestPlan>";
        assert!(parse_xml(Cursor::new(xml), false).is_ok());
        let diagnostics = parse_xml(Cursor::new(xml), true).expect("parse XML");
        assert_eq!(diagnostics.len(), 1);
        assert!(diagnostics[0].contains("no preceding test element"));
    }

    #[test]
    fn parallel_workers_obey_limit_and_keep_result_order() {
        let items: Vec<_> = (0..6).collect();
        for limit in [1, 2, 3] {
            let barrier = Barrier::new(limit);
            let active = AtomicUsize::new(0);
            let peak = AtomicUsize::new(0);
            let results = run_parallel(
                &items,
                NonZeroUsize::new(limit).expect("positive limit"),
                |item| {
                    let running = active.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(running, Ordering::SeqCst);
                    if *item < limit {
                        barrier.wait();
                    }
                    active.fetch_sub(1, Ordering::SeqCst);
                    *item
                },
            )
            .expect("run workers");
            assert_eq!(peak.load(Ordering::SeqCst), limit);
            assert_eq!(results, items);
        }
    }
}
