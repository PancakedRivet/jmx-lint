# jmx-lint

Increases confidence in JMX file execution after running it though some basic lints

[![Built with devenv](https://devenv.sh/assets/devenv-badge.svg)](https://devenv.sh)

## Usage

```sh
cargo build --release
./target/release/jmx-lint path/to/test-plan.jmx
./target/release/jmx-lint --help
```

Alternatively, run directly with `cargo run -- path/to/file.xml`.

The Clap-based CLI accepts one XML file, including JMeter JMX files. Use `--` before
the path if its name starts with `-`. It reports file and XML parsing errors
with a nonzero exit status. It currently parses the document but does not
apply JMX-specific lint rules or perform complete XML validation.
