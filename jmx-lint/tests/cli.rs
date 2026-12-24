use std::path::Path;
use std::process::Command;

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_jmx-lint"))
}

#[test]
fn parses_file_and_reports_invalid_xml() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let output = cli()
        .arg(fixtures.join("valid.jmx"))
        .output()
        .expect("run CLI");
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("Parsed"));

    let output = cli()
        .arg(fixtures.join("invalid.jmx"))
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("invalid.jmx"));
}

#[test]
fn rejects_non_jmx_files_without_skipping_other_inputs() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for lints in [&[][..], &["--unique-result-names"][..]] {
        let output = cli()
            .args(lints)
            .arg(fixtures.join("valid.xml"))
            .arg(fixtures.join("missing.JMX"))
            .arg(fixtures.join("missing"))
            .arg(fixtures.join("valid.jmx"))
            .output()
            .expect("run CLI");
        assert_eq!(output.status.code(), Some(1));
        let errors = String::from_utf8_lossy(&output.stderr);
        for name in ["valid.xml", "missing.JMX", "missing"] {
            assert!(errors.contains(name), "missing {name:?} in {errors}");
        }
        assert_eq!(errors.matches("file must have a .jmx extension").count(), 3);
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains("valid.jmx"));
        assert!(!stdout.contains("valid.xml"));
    }

    let output = cli()
        .arg(fixtures.join("multi/valid/*"))
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(errors.contains("ignored.xml"));
    assert!(errors.contains("file must have a .jmx extension"));
    assert!(!errors.contains("XML error"));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("root.jmx"));
    assert!(stdout.contains("grandchild.jmx"));
}

#[test]
fn reports_argument_and_file_errors() {
    for args in [vec![], vec!["--unknown"]] {
        let output = cli().args(args).output().expect("run CLI");
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr).contains("Usage:"));
    }

    let output = cli()
        .arg("nonexistent-jmx-lint-test-file.jmx")
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(errors.contains("nonexistent-jmx-lint-test-file.jmx"));
    assert!(!errors.contains("file must have a .jmx extension"));
}

#[test]
fn recursively_expands_paths_and_avoids_duplicate_files() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR"));
    let valid = project.join("tests/fixtures/multi/valid");
    let relative_patterns = [
        "tests/fixtures/multi/valid/*.jmx",
        "tests\\fixtures\\multi\\valid\\*.jmx",
        "tests/fixtures/multi/valid/**/*.jmx",
    ];
    for pattern in relative_patterns {
        let output = cli()
            .current_dir(project)
            .arg(pattern)
            .output()
            .expect("run CLI");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        for name in ["root.jmx", "child.jmx", "grandchild.jmx"] {
            assert!(stdout.contains(name), "missing {name} in {stdout}");
        }
        assert_eq!(stdout.lines().count(), 3);
    }

    let absolute_windows = format!("{}\\*.jmx", valid.display()).replace('/', "\\");
    let output = cli()
        .arg(&absolute_windows)
        .arg(&valid)
        .arg(valid.join("root.jmx"))
        .output()
        .expect("run CLI");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).lines().count(), 3);

    let output = cli()
        .arg(valid.join("n*/c*.jmx"))
        .output()
        .expect("run CLI");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("child.jmx"));
    assert!(!String::from_utf8_lossy(&output.stdout).contains("root.jmx"));
}

#[test]
fn continues_after_discovery_parsing_and_lint_errors() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/multi");
    let output = cli()
        .arg("--transaction-controller-names")
        .arg(fixtures.join("fail/*.jmx"))
        .arg(fixtures.join("valid/root.jmx"))
        .arg(fixtures.join("valid/no-match-*.jmx"))
        .arg(fixtures.join("empty"))
        .arg(fixtures.join("missing.jmx"))
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&output.stderr);
    for expected in [
        "invalid.jmx",
        "lint.jmx",
        "Bad label",
        "no matching files",
        "no matching JMX files",
        "missing.jmx",
    ] {
        assert!(errors.contains(expected), "missing {expected} in {errors}");
    }
    assert!(String::from_utf8_lossy(&output.stdout).contains("root.jmx"));

    let output = cli()
        .arg(fixtures.join("valid/[invalid.jmx"))
        .arg(fixtures.join("valid/root.jmx"))
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    assert!(!output.stderr.is_empty());
    assert!(String::from_utf8_lossy(&output.stdout).contains("root.jmx"));
}

#[test]
fn help_version_and_end_of_options() {
    for option in ["--help", "--version"] {
        let output = cli().arg(option).output().expect("run CLI");
        assert!(output.status.success());
        assert!(!output.stdout.is_empty());
        if option == "--help" {
            assert!(String::from_utf8_lossy(&output.stdout).contains("Parse and lint JMX files"));
            assert!(String::from_utf8_lossy(&output.stdout).contains("--module-controller-links"));
            assert!(String::from_utf8_lossy(&output.stdout).contains("--unused-properties"));
            assert!(String::from_utf8_lossy(&output.stdout).contains("--unused-variables"));
            assert!(String::from_utf8_lossy(&output.stdout).contains("--concurrency"));
            assert!(String::from_utf8_lossy(&output.stdout).contains("--config"));
            assert!(String::from_utf8_lossy(&output.stdout).contains("--no-config"));
            assert!(String::from_utf8_lossy(&output.stdout).contains("--javascript-engine"));
            assert!(String::from_utf8_lossy(&output.stdout).contains("--http-client"));
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("--transaction-controller-names")
            );
            assert!(String::from_utf8_lossy(&output.stdout).contains("--transaction-child-names"));
            assert!(String::from_utf8_lossy(&output.stdout).contains("--unique-result-names"));
            assert!(String::from_utf8_lossy(&output.stdout).contains("--jmeter-version"));
        }
    }

    let output = cli()
        .args(["--", "-not-an-option.jmx"])
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("-not-an-option.jmx"));
}

#[test]
fn checks_jmeter_versions_and_test_plan_suppressions() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let file = fixtures.join("jmeter-version.jmx");
    for version in ["5", "5.6", "5.6.2"] {
        let output = cli()
            .args(["--jmeter-version", version])
            .arg(&file)
            .output()
            .expect("run CLI");
        assert!(
            output.status.success(),
            "{version}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    for version in ["6", "5.60", "5.6.3", "5.6.20", "5.6.2.0", "5.6."] {
        let output = cli()
            .args(["--jmeter-version", version])
            .arg(&file)
            .output()
            .expect("run CLI");
        assert_eq!(output.status.code(), Some(1), "{version}");
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(
            errors.contains("5.6.2") && errors.contains(version),
            "{errors}"
        );
        assert!(errors.contains("at byte "));
    }
    for version in ["", "  "] {
        let output = cli()
            .args(["--jmeter-version", version])
            .arg(&file)
            .output()
            .expect("run CLI");
        assert_eq!(output.status.code(), Some(2));
    }

    let suppressed = fixtures.join("jmeter-version-suppressed.jmx");
    let child_suppressed = fixtures.join("jmeter-version-child-suppressed.jmx");
    let lints = ["--jmeter-version", "5.6.3", "--javascript-engine"];
    let output = cli()
        .args(lints)
        .arg(&file)
        .arg(&suppressed)
        .arg(&child_suppressed)
        .arg(fixtures.join("valid.jmx"))
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(errors.contains("JavaScript engine"));
    assert!(errors.contains("jmeter-version.jmx"));
    assert!(errors.contains("jmeter-version-child-suppressed.jmx"));
    assert!(errors.contains("missing JMeter version"));
    assert!(!errors.lines().any(|line| {
        line.contains("jmeter-version-suppressed.jmx") && line.contains("does not match")
    }));
    let serial = cli()
        .args(lints)
        .args(["--concurrency", "1"])
        .arg(&file)
        .arg(&suppressed)
        .arg(&child_suppressed)
        .arg(fixtures.join("valid.jmx"))
        .output()
        .expect("run CLI");
    assert_eq!(serial.stderr, output.stderr);
    assert!(cli().arg(&file).output().expect("run CLI").status.success());
}

#[test]
fn configures_jmeter_version_and_cli_override() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let file = fixtures.join("jmeter-version.jmx");
    let configs = fixtures.join("config");
    let run = |config: &str, version: Option<&str>| {
        let mut command = cli();
        command.arg("--config").arg(configs.join(config));
        if let Some(version) = version {
            command.args(["--jmeter-version", version]);
        }
        command.arg(&file).output().expect("run CLI")
    };
    assert!(run("jmeter-version-auto.yml", None).status.success());
    let mismatch = run("jmeter-version.yml", None);
    assert_eq!(mismatch.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&mismatch.stderr).contains("5.6.3"));
    assert!(run("jmeter-version.yml", Some("5.6.2")).status.success());
    let missing = run("jmeter-version-required.yml", None);
    assert_eq!(missing.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("requires run.jmeter-version"));
    assert!(
        run("jmeter-version-required.yml", Some("5.6"))
            .status
            .success()
    );
    let empty = run("jmeter-version-empty.yml", None);
    assert_eq!(empty.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&empty.stderr).contains("must not be empty"));
}

#[test]
fn loads_explicit_config_and_combines_it_with_cli_lints() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let file = fixtures.join("unique-result-names.jmx");
    let config = fixtures.join("config/valid.yml");
    let configured = cli()
        .arg("--config")
        .arg(&config)
        .arg("--unique-result-names")
        .arg(&file)
        .output()
        .expect("run CLI");
    assert_eq!(configured.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&configured.stderr);
    for expected in [
        "JavaScript engine",
        "label must end in",
        "duplicate result name \"shared\"",
    ] {
        assert!(
            errors.contains(expected),
            "missing {expected:?} in {errors}"
        );
    }

    let explicit = cli()
        .args([
            "--javascript-engine",
            "--transaction-controller-names",
            "--unique-result-names",
            "--concurrency",
            "1",
        ])
        .arg(&file)
        .output()
        .expect("run CLI");
    assert_eq!(configured.stderr, explicit.stderr);

    let override_config = cli()
        .args(["--no-config=false", "--config"])
        .arg(&config)
        .args(["--unique-result-names", "--concurrency", "3"])
        .arg(&file)
        .output()
        .expect("run CLI");
    assert_eq!(configured.stderr, override_config.stderr);

    let relative = cli()
        .current_dir(fixtures.join("config"))
        .args(["--config", "valid.yml", "--unique-result-names"])
        .arg(&file)
        .output()
        .expect("run CLI");
    assert_eq!(configured.stderr, relative.stderr);
}

#[test]
fn rejects_invalid_config_and_honors_no_config() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let file = fixtures.join("valid.jmx");
    let configs = fixtures.join("config");
    for name in [
        "missing.yml",
        "bad-yaml.yml",
        "unknown-lint.yml",
        "unknown-key.yml",
        "bad-concurrency.yml",
    ] {
        let output = cli()
            .arg("--config")
            .arg(configs.join(name))
            .arg(&file)
            .output()
            .expect("run CLI");
        assert_eq!(output.status.code(), Some(1), "{name}");
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(errors.contains(name), "{errors}");
        assert!(output.stdout.is_empty(), "{name}");
    }

    for option in [
        None,
        Some("--no-config"),
        Some("--no-config=true"),
        Some("--no-config=false"),
    ] {
        let mut command = cli();
        command.current_dir(&configs);
        if let Some(option) = option {
            command.arg(option);
        }
        let output = command.arg(&file).output().expect("run CLI");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    for option in ["--no-config", "--no-config=true"] {
        let output = cli()
            .args([option, "--config"])
            .arg(configs.join("missing.yml"))
            .arg(&file)
            .output()
            .expect("run CLI");
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr).contains("cannot be combined"));
        assert!(output.stdout.is_empty());
    }
    let output = cli()
        .arg("--no-config=invalid")
        .arg(&file)
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn checks_unique_result_names_with_suppressions_and_multiple_lints() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let file = fixtures.join("unique-result-names.jmx");
    let output = cli()
        .arg("--unique-result-names")
        .arg(&file)
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&output.stderr);
    for expected in [
        "duplicate result name \"A & B\"",
        "duplicate result name \"shared\"",
        "duplicate result name \"same-txn\"",
        "duplicate result name \"suppressed-first\"",
        "duplicate result name \"suppressed-last\"",
        "cannot verify dynamic result name",
        "cannot decode result name",
        "cannot determine whether element \"com.example.CustomSampler\"",
        "cannot identify element type",
        "ModuleController",
        "IncludeController",
    ] {
        assert!(
            errors.contains(expected),
            "missing {expected:?} in {errors}"
        );
    }
    assert_eq!(errors.matches("missing result name").count(), 2);
    assert_eq!(errors.matches("duplicate result name").count(), 5);
    let shared = errors
        .lines()
        .find(|line| line.contains("duplicate result name \"shared\""))
        .expect("shared duplicate");
    assert_eq!(shared.matches("at byte ").count(), 5);
    assert!(shared.contains("transaction controller at byte "));
    for name in ["suppressed-first", "suppressed-last"] {
        let line = errors
            .lines()
            .find(|line| line.contains(name))
            .expect("duplicate");
        assert_eq!(line.matches("at byte ").count(), 2);
        assert!(line.contains("(suppressed)"));
    }
    for unexpected in [
        "fully-suppressed",
        "SuppressedPlugin",
        "duplicate result name \"not a duplicate\"",
        "duplicate result name \"Shared\"",
    ] {
        assert!(
            !errors.contains(unexpected),
            "unexpected {unexpected:?} in {errors}"
        );
    }
    assert!(cli().arg(&file).output().expect("run CLI").status.success());

    let valid = cli()
        .arg("--unique-result-names")
        .arg(fixtures.join("unique-result-names-valid.jmx"))
        .arg(fixtures.join("transaction-children-valid.jmx"))
        .output()
        .expect("run CLI");
    assert!(
        valid.status.success(),
        "{}",
        String::from_utf8_lossy(&valid.stderr)
    );

    let lints = ["--unique-result-names", "--javascript-engine"];
    let combined = cli().args(lints).arg(&file).output().expect("run CLI");
    assert_eq!(combined.status.code(), Some(1));
    let combined_errors = String::from_utf8_lossy(&combined.stderr);
    assert!(combined_errors.contains("duplicate result name \"shared\""));
    assert!(combined_errors.contains("JavaScript"));
    let serial = cli()
        .args(lints)
        .args(["--concurrency", "1"])
        .arg(&file)
        .output()
        .expect("run CLI");
    assert_eq!(serial.stderr, combined.stderr);
}

#[test]
fn checks_user_variables_independently() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let valid = cli()
        .arg("--unused-variables")
        .arg(fixtures.join("variables-valid.jmx"))
        .output()
        .expect("run CLI");
    assert!(
        valid.status.success(),
        "{}",
        String::from_utf8_lossy(&valid.stderr)
    );

    let file = fixtures.join("variables-invalid.jmx");
    let output = cli()
        .arg("--unused-variables")
        .arg(&file)
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&output.stderr);
    for expected in [
        "variable \"unusedConfigured\"",
        "variable \"unusedCsv\"",
        "variable \"unusedJson\"",
        "variable \"unusedRegex\"",
        "variable \"var-only\"",
        "CSV variable names require an external header",
        "dynamic or unsupported variable write",
        "dynamic or unsupported variable read",
        "at byte ",
    ] {
        assert!(
            errors.contains(expected),
            "missing {expected:?} in {errors}"
        );
    }
    assert!(!errors.contains("property \"property-only\""));
    assert!(!errors.contains("Broken module"));

    let output = cli()
        .arg("--unused-properties")
        .arg(&file)
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(errors.contains("property \"property-only\""));
    assert!(!errors.contains("variable \"var-only\""));

    let output = cli()
        .args([
            "--unused-variables",
            "--unused-properties",
            "--module-controller-links",
        ])
        .arg(&file)
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(errors.contains("variable \"var-only\""));
    assert!(errors.contains("property \"property-only\""));
    assert!(errors.contains("Broken module"));

    let output = cli().arg(&file).output().expect("run CLI");
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
}

#[test]
fn checks_user_set_properties_when_requested() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let valid = cli()
        .arg("--unused-properties")
        .arg(fixtures.join("properties-valid.jmx"))
        .output()
        .expect("run CLI");
    assert!(
        valid.status.success(),
        "{}",
        String::from_utf8_lossy(&valid.stderr)
    );

    let invalid = fixtures.join("properties-invalid.jmx");
    let output = cli()
        .arg("--unused-properties")
        .arg(&invalid)
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&output.stderr);
    for expected in [
        "property \"unread\"",
        "Broken properties",
        "at byte ",
        "dynamic or unsupported property write",
        "dynamic or unsupported property read",
    ] {
        assert!(
            errors.contains(expected),
            "missing {expected:?} in {errors}"
        );
    }
    assert_eq!(errors.matches("property \"unread\"").count(), 1);
    assert!(!errors.contains("property \"used\""));
    assert!(!errors.contains("Broken module"));

    let combined = cli()
        .args(["--module-controller-links", "--unused-properties"])
        .arg(&invalid)
        .output()
        .expect("run CLI");
    assert_eq!(combined.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&combined.stderr);
    assert!(errors.contains("Broken module"));
    assert!(errors.contains("property \"unread\""));

    let module_only = cli()
        .arg("--module-controller-links")
        .arg(&invalid)
        .output()
        .expect("run CLI");
    assert_eq!(module_only.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&module_only.stderr);
    assert!(errors.contains("Broken module"));
    assert!(!errors.contains("property \"unread\""));

    let disabled = cli().arg(&invalid).output().expect("run CLI");
    assert!(disabled.status.success());
    assert!(disabled.stderr.is_empty());

    let malformed = cli()
        .arg("--unused-properties")
        .arg(fixtures.join("invalid.jmx"))
        .output()
        .expect("run CLI");
    assert_eq!(malformed.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&malformed.stderr).contains("XML error"));
}

#[test]
fn validates_module_controller_paths() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let output = cli()
        .arg("--module-controller-links")
        .arg(fixtures.join("module-links-valid.jmx"))
        .output()
        .expect("run CLI");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let output = cli()
        .arg(fixtures.join("module-links-invalid.jmx"))
        .arg("--module-controller-links")
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let errors = String::from_utf8_lossy(&output.stderr);
    for expected in [
        "module-links-invalid.jmx",
        "Renamed target",
        "Old name",
        "No target",
        "<no target selected>",
        "Points to sampler",
        "Request",
        "Points to module",
        "at byte ",
    ] {
        assert!(
            errors.contains(expected),
            "missing {expected:?} in {errors}"
        );
    }
    assert_eq!(errors.matches("invalid target path").count(), 4);

    let output = cli()
        .arg(fixtures.join("module-links-invalid.jmx"))
        .output()
        .expect("run CLI");
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
}

#[test]
fn resolves_constant_local_names_for_both_lints() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let valid = cli()
        .args(["--unused-variables", "--unused-properties"])
        .arg(fixtures.join("local-names-valid.jmx"))
        .output()
        .expect("run CLI");
    assert!(
        valid.status.success(),
        "{}",
        String::from_utf8_lossy(&valid.stderr)
    );

    let uncertain = cli()
        .args(["--unused-variables", "--unused-properties"])
        .arg(fixtures.join("local-names-uncertain.jmx"))
        .output()
        .expect("run CLI");
    assert_eq!(uncertain.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&uncertain.stderr);
    for expected in [
        "variable \"conditional\"",
        "property \"conditionalProp\"",
        "dynamic or unsupported variable read",
        "dynamic or unsupported property read",
        "Conditional",
        "Other script",
        "Other language",
    ] {
        assert!(
            errors.contains(expected),
            "missing {expected:?} in {errors}"
        );
    }
}

#[test]
fn reports_all_lint_findings_after_recoverable_errors() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/multiple-findings.jmx");
    let output = cli()
        .args([
            "--module-controller-links",
            "--unused-properties",
            "--unused-variables",
        ])
        .arg(&file)
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let errors = String::from_utf8_lossy(&output.stderr);
    for expected in [
        "Ambiguous module",
        "multiple node paths",
        "Missing module",
        "invalid target path",
        "property \"unusedProperty\"",
        "variable \"unusedVariable\"",
        "Later script",
    ] {
        assert!(
            errors.contains(expected),
            "missing {expected:?} in {errors}"
        );
    }

    assert_eq!(errors.matches("no preceding test element").count(), 2);

    let output = cli()
        .arg("--unused-variables")
        .arg(&file)
        .output()
        .expect("run CLI");
    let errors = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1));
    assert!(errors.contains("variable \"unusedVariable\""));
    assert!(!errors.contains("Ambiguous module"));
    assert!(!errors.contains("unusedProperty"));
}

#[test]
fn continues_after_unsupported_entities_without_analyzing_partial_values() {
    let file =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/recoverable-entities.jmx");
    let output = cli()
        .args([
            "--module-controller-links",
            "--unused-properties",
            "--unused-variables",
        ])
        .arg(file)
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&output.stderr);
    for expected in [
        "unsupported entity reference &unresolved; in module path",
        "unsupported entity reference &unresolved; in property analysis",
        "unsupported entity reference &unresolved; in variable analysis",
        "cannot decode XML attribute",
        "Later module",
        "invalid target path",
        "property \"laterProperty\"",
        "variable \"laterVariable\"",
    ] {
        assert!(
            errors.contains(expected),
            "missing {expected:?} in {errors}"
        );
    }

    for unexpected in [
        "Undecodable module",
        "Undecodable path attribute",
        "CSV variable names require an external header",
        "partialProperty",
        "partialVariable",
    ] {
        assert!(
            !errors.contains(unexpected),
            "unexpected {unexpected:?} in {errors}"
        );
    }
}

#[test]
fn concurrency_keeps_findings_consistent_and_rejects_invalid_limits() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/multiple-findings.jmx");
    let lints = [
        "--module-controller-links",
        "--unused-properties",
        "--unused-variables",
    ];
    let default = cli().args(lints).arg(&file).output().expect("run CLI");
    assert_eq!(default.status.code(), Some(1));
    for limit in ["1", "2", "3", "10"] {
        let output = cli()
            .args(lints)
            .args(["--concurrency", limit])
            .arg(&file)
            .output()
            .expect("run CLI");
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(output.stderr, default.stderr, "limit {limit}");
    }
    for limit in ["0", "-1", "invalid"] {
        let output = cli()
            .args(["--concurrency", limit])
            .arg(&file)
            .output()
            .expect("run CLI");
        assert_eq!(output.status.code(), Some(2), "limit {limit}");
    }
    let output = cli()
        .args(["--concurrency", "2"])
        .arg(&file)
        .output()
        .expect("run CLI");
    assert!(output.status.success());

    let malformed = file.with_file_name("invalid.jmx");
    let output = cli()
        .args(lints)
        .args(["--concurrency", "2"])
        .arg(malformed)
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("XML error"));
}

#[test]
fn detects_javascript_engines_independently_and_with_other_lints() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/javascript-engines.jmx");
    let output = cli()
        .arg("--javascript-engine")
        .arg(&file)
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&output.stderr);
    for expected in [
        "JSR223 sampler \"JavaScript sampler\"",
        "JSR223 preprocessor \"JS preprocessor\"",
        "JSR223 postprocessor \"Disabled postprocessor\"",
        "JSR223 postprocessor \"Later postprocessor\"",
        "Dynamic language",
        "cannot verify dynamic script language",
        "Undecodable language",
        "Undecodable field",
        "unsupported entity",
        "cannot decode XML attribute",
        "at byte ",
    ] {
        assert!(
            errors.contains(expected),
            "missing {expected:?} in {errors}"
        );
    }
    assert_eq!(errors.matches("JavaScript engine").count(), 4);
    assert!(!errors.contains("Groovy sampler"));
    assert!(!errors.contains("Ignored listener"));
    assert!(!errors.contains("unusedProperty"));

    let disabled = cli().arg(&file).output().expect("run CLI");
    assert!(disabled.status.success());
    let groovy = cli()
        .arg("--javascript-engine")
        .arg(file.with_file_name("local-names-valid.jmx"))
        .output()
        .expect("run CLI");
    assert!(groovy.status.success());

    let lints = ["--javascript-engine", "--unused-properties"];
    let combined = cli().args(lints).arg(&file).output().expect("run CLI");
    assert_eq!(combined.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&combined.stderr);
    assert!(errors.contains("JavaScript sampler"));
    assert!(errors.contains("property \"unusedProperty\""));
    let serial = cli()
        .args(lints)
        .args(["--concurrency", "1"])
        .arg(&file)
        .output()
        .expect("run CLI");
    assert_eq!(serial.stderr, combined.stderr);
}

#[test]
fn checks_transaction_controller_name_suffixes() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let file = fixtures.join("transaction-names.jmx");
    let output = cli()
        .arg("--transaction-controller-names")
        .arg(&file)
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&output.stderr);
    for expected in [
        "Missing suffix",
        "Wrong.TXN",
        "${label}",
        "Trailing.txn ",
        "transaction controller \"\"",
        "missing label",
        "Disabled controller",
        "cannot decode label",
        "cannot determine transaction controller type",
        "Full class",
        "Later failure",
        "at byte ",
    ] {
        assert!(
            errors.contains(expected),
            "missing {expected:?} in {errors}"
        );
    }
    assert_eq!(errors.matches("label must end in \".txn\"").count(), 9);
    for unexpected in [
        "Valid.txn",
        "Encoded.txn",
        "Not a transaction",
        "Not a node",
        "Directly suppressed",
        "Suppressed descendant",
        "Other lint",
    ] {
        assert!(
            !errors.contains(unexpected),
            "unexpected {unexpected:?} in {errors}"
        );
    }

    let valid = cli()
        .arg("--transaction-controller-names")
        .arg(fixtures.join("transaction-names-valid.jmx"))
        .output()
        .expect("run CLI");
    assert!(
        valid.status.success(),
        "{}",
        String::from_utf8_lossy(&valid.stderr)
    );
    assert!(cli().arg(&file).output().expect("run CLI").status.success());

    let lints = ["--transaction-controller-names", "--javascript-engine"];
    let combined = cli().args(lints).arg(&file).output().expect("run CLI");
    assert_eq!(combined.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&combined.stderr);
    assert!(errors.contains("Later failure"));
    assert!(errors.contains("Other lint"));
    let serial = cli()
        .args(lints)
        .args(["--concurrency", "1"])
        .arg(&file)
        .output()
        .expect("run CLI");
    assert_eq!(serial.stderr, combined.stderr);
}

#[test]
fn suppresses_selected_findings_on_nodes_and_descendants() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/suppressions.jmx");
    let lints = [
        "--module-controller-links",
        "--unused-properties",
        "--unused-variables",
        "--javascript-engine",
        "--http-client",
    ];
    let output = cli().args(lints).arg(&file).output().expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&output.stderr);
    for expected in [
        "Reported module",
        "property \"sharedProperty\"",
        "variable \"sharedVariable\"",
        "Reported script",
        "variable \"selectiveVariable\"",
        "Selective script",
        "Inherited Java",
        "Suppressed default",
        "unknown nolint name \"unknown-lint\"",
        "empty nolint name",
    ] {
        assert!(
            errors.contains(expected),
            "missing {expected:?} in {errors}"
        );
    }
    for unexpected in [
        "Suppressed module",
        "Suppressed script",
        "suppressedProperty",
        "suppressedVariable",
        "selectiveProperty",
        "usedBySuppressed",
        "Suppressed HTTP",
        "Unsuppressed child",
        "not-a-directive",
    ] {
        assert!(
            !errors.contains(unexpected),
            "unexpected {unexpected:?} in {errors}"
        );
    }
    let serial = cli()
        .args(lints)
        .args(["--concurrency", "1"])
        .arg(&file)
        .output()
        .expect("run CLI");
    assert_eq!(serial.status.code(), Some(1));
    assert_eq!(serial.stderr, output.stderr);

    let valid = cli()
        .args(lints)
        .arg(file.with_file_name("suppressions-valid.jmx"))
        .output()
        .expect("run CLI");
    assert!(
        valid.status.success(),
        "{}",
        String::from_utf8_lossy(&valid.stderr)
    );
    assert!(valid.stderr.is_empty());
}

#[test]
fn inherits_suppressions_through_subtrees_without_affecting_siblings() {
    let file =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/suppression-subtrees.jmx");
    let lints = [
        "--module-controller-links",
        "--unused-properties",
        "--unused-variables",
        "--javascript-engine",
        "--http-client",
    ];
    let output = cli().args(lints).arg(&file).output().expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&output.stderr);
    for expected in [
        "Outside module",
        "property \"reportedProperty\"",
        "variable \"reportedVariable\"",
        "Second child",
        "Outside sibling",
        "Reported child HTTP",
    ] {
        assert!(
            errors.contains(expected),
            "missing {expected:?} in {errors}"
        );
    }
    for unexpected in [
        "First child",
        "Nested script",
        "Nested HTTP",
        "Nested module",
        "JSR223 sampler \"Second child\"",
        "ignoredProperty",
        "ignoredVariable",
        "nestedVariable",
        "usedOutside",
    ] {
        assert!(
            !errors.contains(unexpected),
            "unexpected {unexpected:?} in {errors}"
        );
    }
    let serial = cli()
        .args(lints)
        .args(["--concurrency", "1"])
        .arg(&file)
        .output()
        .expect("run CLI");
    assert_eq!(serial.status.code(), Some(1));
    assert_eq!(serial.stderr, output.stderr);
}

#[test]
fn detects_java_http_clients_and_scoped_defaults() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/http-clients.jmx");
    let output = cli()
        .arg("--http-client")
        .arg(&file)
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&output.stderr);
    for expected in [
        "Inherited Java",
        "Group Java default",
        "Explicit Java",
        "Sampler default override",
        "Sampler Java default",
        "Legacy Java alias",
        "External default",
        "jmeter.httpsampler",
        "Dynamic",
        "${client}",
        "Undecodable value",
        "Undecodable field",
        "unsupported entity",
        "cannot decode XML attribute",
        "unsupported enabled value",
        "Uncertain default",
        "at byte ",
    ] {
        assert!(
            errors.contains(expected),
            "missing {expected:?} in {errors}"
        );
    }

    assert_eq!(errors.matches("uses Java implementation").count(), 4);
    for unexpected in [
        "Explicit HTTP",
        "Inherited HTTP",
        "Legacy HTTP alias",
        "Other lint",
    ] {
        assert!(
            !errors.contains(unexpected),
            "unexpected {unexpected:?} in {errors}"
        );
    }
    assert!(cli().arg(&file).output().expect("run CLI").status.success());
    let valid = cli()
        .arg("--http-client")
        .arg(file.with_file_name("http-client-valid.jmx"))
        .output()
        .expect("run CLI");
    assert!(
        valid.status.success(),
        "{}",
        String::from_utf8_lossy(&valid.stderr)
    );

    let lints = ["--http-client", "--javascript-engine"];
    let combined = cli().args(lints).arg(&file).output().expect("run CLI");
    let errors = String::from_utf8_lossy(&combined.stderr);
    assert_eq!(combined.status.code(), Some(1));
    assert!(errors.contains("Inherited Java"));
    assert!(errors.contains("Other lint"));
    let serial = cli()
        .args(lints)
        .args(["--concurrency", "1"])
        .arg(&file)
        .output()
        .expect("run CLI");
    assert_eq!(serial.stderr, combined.stderr);
}

#[test]
fn checks_transaction_child_labels_and_uncheckable_elements() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let file = fixtures.join("transaction-children.jmx");
    let output = cli()
        .arg("--transaction-child-names")
        .arg(&file)
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&output.stderr);
    for expected in [
        "sampler \"foo.bar.too.many\"",
        "sampler \"wrong.prefix\"",
        "sampler \"foo.bar.\"",
        "missing label; expected foo.bar.<name>",
        "cannot verify dynamic label",
        "cannot decode label",
        "sampler \"foo.bar.wrong\"",
        "expected foo.bar.nested.<name>",
        "nested transaction controller \"foo.bar.too.deep.txn\"",
        "com.example.CustomNode",
        "com.example.CustomSampler",
        "ModuleController",
        "IncludeController",
        "cannot identify element type",
        "sampler \"Later failure\"",
        "sampler \"foo.bar.outside\"",
        "expected other.<name>",
        "transaction controller \"missing suffix\"",
        "transaction controller \"${dynamic}.txn\"",
        "at byte ",
    ] {
        assert!(
            errors.contains(expected),
            "missing {expected:?} in {errors}"
        );
    }
    for unexpected in [
        "foo.bar.request",
        "Flow action is ignored",
        "foo.bar.publish",
        "foo.bar.debug",
        "foo.bar.inside",
        "foo.bar.nested.request",
        "foo.bar.too.deep.valid",
        "Suppressed sampler",
        "Suppressed descendant",
        "Suppressed plugin",
        "uncheckable child",
        "fresh.valid",
        "outside any transaction",
        "Other lint",
    ] {
        assert!(
            !errors.contains(unexpected),
            "unexpected {unexpected:?} in {errors}"
        );
    }
    assert_eq!(errors.lines().count(), 17, "{errors}");

    let valid = cli()
        .arg("--transaction-child-names")
        .arg(fixtures.join("transaction-children-valid.jmx"))
        .output()
        .expect("run CLI");
    assert!(
        valid.status.success(),
        "{}",
        String::from_utf8_lossy(&valid.stderr)
    );
    assert!(cli().arg(&file).output().expect("run CLI").status.success());

    let lints = ["--transaction-child-names", "--javascript-engine"];
    let combined = cli().args(lints).arg(&file).output().expect("run CLI");
    assert_eq!(combined.status.code(), Some(1));
    let combined_errors = String::from_utf8_lossy(&combined.stderr);
    assert!(combined_errors.contains("Later failure"));
    assert!(combined_errors.contains("Other lint"));
    let serial = cli()
        .args(lints)
        .args(["--concurrency", "1"])
        .arg(&file)
        .output()
        .expect("run CLI");
    assert_eq!(serial.stderr, combined.stderr);
}
