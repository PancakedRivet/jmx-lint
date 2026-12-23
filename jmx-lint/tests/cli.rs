use std::path::Path;
use std::process::Command;

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_jmx-lint"))
}

#[test]
fn parses_file_and_reports_invalid_xml() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for file in ["valid.jmx", "valid.xml"] {
        let output = cli().arg(fixtures.join(file)).output().expect("run CLI");
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).contains("Parsed"));
    }

    let output = cli()
        .arg(fixtures.join("invalid.jmx"))
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("invalid.jmx"));
}

#[test]
fn reports_argument_and_file_errors() {
    for args in [vec![], vec!["--unknown"], vec!["first.xml", "second.xml"]] {
        let output = cli().args(args).output().expect("run CLI");
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr).contains("Usage:"));
    }

    let output = cli()
        .arg("nonexistent-jmx-lint-test-file.xml")
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("nonexistent-jmx-lint-test-file.xml"));
}

#[test]
fn help_version_and_end_of_options() {
    for option in ["--help", "--version"] {
        let output = cli().arg(option).output().expect("run CLI");
        assert!(output.status.success());
        assert!(!output.stdout.is_empty());
    }

    let output = cli()
        .args(["--", "-not-an-option.xml"])
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("-not-an-option.xml"));
}
