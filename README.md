# jmx-lint

Checks JMeter JMX test plans for issues before execution. Available lint rules
are listed below.

[![Built with devenv](https://devenv.sh/assets/devenv-badge.svg)](https://devenv.sh)

## Usage

```sh
cargo build --release
./target/release/jmx-lint path/to/test-plan.jmx
./target/release/jmx-lint 'path/to/plans/*.jmx'
./target/release/jmx-lint path/to/plans other-plan.jmx
./target/release/jmx-lint --config path/to/config.yml path/to/test-plan.jmx
./target/release/jmx-lint --module-controller-links path/to/test-plan.jmx
./target/release/jmx-lint --unused-properties path/to/test-plan.jmx
./target/release/jmx-lint --unused-variables path/to/test-plan.jmx
./target/release/jmx-lint --javascript-engine path/to/test-plan.jmx
./target/release/jmx-lint --http-client path/to/test-plan.jmx
./target/release/jmx-lint --transaction-controller-names path/to/test-plan.jmx
./target/release/jmx-lint --transaction-child-names path/to/test-plan.jmx
./target/release/jmx-lint --unique-result-names path/to/test-plan.jmx
./target/release/jmx-lint --jmeter-version 5.6 path/to/test-plan.jmx
./target/release/jmx-lint --module-controller-links --unused-variables --concurrency 2 path/to/test-plan.jmx
./target/release/jmx-lint --help
```

Alternatively, run directly with `cargo run -- path/to/file.jmx`.

The Clap-based CLI accepts one or more JMX files, directories, or wildcard paths.
File arguments and wildcard matches must have the case-sensitive `.jmx`
extension; other files are errors.
A directory is scanned recursively for `.jmx` files. A quoted wildcard such as
`path/to/plans/*.jmx` matches files both in that directory and its descendants;
`*`, `?`, character classes, and `**` are supported in wildcard paths. Quote
wildcards so the shell does not expand them before the program sees them.
Both `/` and `\` are accepted as path separators, with absolute paths using
the host operating system's conventions. Wildcard matching is case-sensitive.
Directory symlinks found during a scan are not followed. An unmatched wildcard,
empty directory, or inaccessible path is an error. Overlapping inputs are
deduplicated. Use `--` before a path if its name starts with `-`.

Each file is analyzed independently. The program continues with other files
after a file or scan error, reports errors after analysis, and exits
unsuccessfully if any input has errors or findings. It does not perform
complete XML validation.

Select lint rules with command-line flags or a config file. Without either,
the program only parses the file. All selected rules report their findings after
the file has been analyzed, and the program exits with a nonzero status if
any issues are found. File-read and malformed XML errors can prevent analysis.
Selected lints run in parallel by default, with one worker per lint.
Use `--concurrency N` to limit the number running at once for each file; `N`
must be a positive integer. Files are processed sequentially, and each file is
read into memory once for linting.

## Configuration

Use `--config PATH` to read a YAML file, for example:

```yaml
linters:
  enable:
    - module-controller-links
    - unused-variables
run:
  concurrency: 2
  jmeter-version: "5.6"
```

Lint names are the CLI flags without `--`. Configured lints and CLI lint flags
are combined; `--concurrency` overrides the config value. Concurrency must be
a positive integer. Unknown settings and lint names, invalid YAML, and unreadable
config files are errors.

Setting `run.jmeter-version` enables the JMeter version lint; the CLI's
`--jmeter-version` overrides it. If `jmeter-version` appears in `linters.enable`,
provide a version in the config or on the command line.

Configuration is only loaded when `--config` is provided; there is no automatic
discovery. `--no-config` or `--no-config=true` prevents config loading and
conflicts with `--config`. `--no-config=false` permits `--config`.

## Suppressing findings

Add a `nolint:` directive to a JMeter element's **Comments** field, followed
by comma-separated lint names (the CLI flags without `--`). For example:

```text
nolint:javascript-engine, unused-variables
```

The directive suppresses the named findings on that element and all its
descendants. Child directives add to inherited suppressions; siblings are
unaffected. Reads and configuration in the suppressed subtree still contribute
to analysis of other elements. Multiple directives are supported; unknown or
empty lint names are reported as errors when lints are run. Lint names are
case-sensitive. Inheritance follows the saved JMX tree; Module and Include
controller references are not expanded.

## Available lints

### JMeter version

Enable with `--jmeter-version VERSION` or `run.jmeter-version` in the config.
The lint compares the expected version against the root `jmeter` attribute in
each file. It accepts an exact match or a prefix of whole dot-separated
components: for example, `5`, `5.6`, and `5.6.2` match `5.6.2`, but `5.60`
and `5.6.3` do not. Comparison is case-sensitive.

Missing, dynamic or undecodable versions and an incorrect root element are
errors. Add `nolint:jmeter-version` to the Test Plan's Comments field to
suppress this file-level finding.

### Module controller links

Enable with `--module-controller-links`.

Checks every module controller's saved path against
the test plan tree, including controllers in disabled parts of the plan. Disabled
target controllers are valid. Invalid links are reported with the module's
location, target path, and byte offset; the command exits unsuccessfully.
Target types are identified by a `testclass` (or XML element name) ending in
`Controller`, so plugin controller classes with other names cannot be verified.
The first saved path component is JMeter's synthetic tree root and is ignored.

### Unused properties

Enable with `--unused-properties`. The lint reports properties set with
`props.set(...)` or `props.setProperty(...)` that have no identifiable read.
It recognizes literal names in `props.get`, `props.getProperty`,
`props.getOrDefault`, `props.containsKey`, `${__P(...)}`, and
`${__property(...)}`, as well as Groovy property and bracket reads such as
`props.name` and `props['name']`. Errors identify each unused property and its setter
locations. Dynamic or unsupported property names are reported as errors
because their usage cannot be checked.

The analysis only examines the supplied JMX file, not external scripts.
It is a static check of property calls in XML content; it cannot determine
runtime control flow and may also inspect code-like text in non-script fields.
It is not a full parser for embedded scripting languages.

Both usage lints resolve simple local `def` or `String` names initialized from
literal strings (or another resolved local) within the same Groovy JSR223
script. Reassignments invalidate the local name. Scripts containing control
flow or blocks, and other expressions that cannot be resolved, are reported
as dynamic rather than guessed. Local names are not shared across scripts.

### Unused variables

Enable with `--unused-variables`. This lint is independent of the property
lint. It checks variables defined by `vars.put` or `vars.putObject`, Test Plan
and User Defined Variables, CSV Data Set Config, and built-in regex, boundary,
CSS, XPath, XPath2, JSON, and JMESPath extractors.

It recognizes `${name}`, `${__V(name)}`, `vars.get`, `vars.getObject`, scoped
extractor inputs, and ForEach controller inputs. Extractor match and group
variables also count as uses. Unused names and their definition locations are
errors. Dynamic names are reported as uncheckable; CSV names sourced from an
external header are also reported because external files are not inspected.

The check is static and matches names across the supplied file; it does not
model thread scope, execution order, disabled elements, external scripts, or
plugin extractors. Debug samplers do not count as uses.

### JavaScript engines

Enable with `--javascript-engine`. Reports JSR223 samplers, preprocessors and
postprocessors configured with a JavaScript engine, including disabled elements.
The check recognizes JavaScript, JS, ECMAScript, Nashorn, Rhino, and GraalJS
engine aliases, case-insensitively. Dynamic or undecodable language settings
are reported as uncheckable; custom engine aliases cannot be identified.

### HTTP client

Enable with `--http-client`. Reports HTTP samplers using the Java implementation
and recommends HttpClient4. Sampler settings take precedence over enabled,
scoped HTTP Request Defaults (including defaults declared later in the tree).
Disabled samplers are also checked. Unknown or dynamic implementations are
reported as uncheckable. If no implementation is specified, the result depends
on the external `jmeter.httpsampler` property; although JMeter 5.6.3 defaults
to HttpClient4, the lint reports this as uncheckable. JMeter 5.6.3 maps the
legacy `HttpClient3.1` implementation value to HttpClient4.

The check uses the static JMX tree; it does not expand Module or Include
Controllers or read external JMeter properties.

### Transaction controller names

Enable with `--transaction-controller-names`. Transaction controller labels
must end exactly in `.txn`, including in disabled parts of the plan. The
case-sensitive check examines the saved label without resolving expressions.
It reports invalid or undecodable labels with their byte offsets.

### Transaction child names

Enable with `--transaction-child-names`. Under `foo.bar.txn`, result-producing
samplers must be named `foo.bar.<name>`, where `<name>` is nonempty and contains
no dots. Nested transactions use `foo.bar.<name>.txn` and their samplers use
that nested stem. The check includes disabled elements and uses saved labels;
dynamic or undecodable labels and unknown plugin types are reported as
uncheckable.

The check recognizes common JMeter 5.6.3 built-in samplers and non-result elements;
unrecognized element types are reported as uncheckable.
Flow Control Actions do not produce results and are excluded. Module and Include
Controller targets are not expanded and are reported as uncheckable when they
occur within a transaction.

### Unique result names

Enable with `--unique-result-names`. Within each file, saved labels of samplers
and transaction controllers must be unique, including in disabled parts of the
plan. The comparison is case-sensitive and reports each duplicate's locations.
Flow Control Actions and other elements that do not produce results are excluded.
Suppressed elements still contribute to detecting duplicates on unsuppressed
elements.

Missing, dynamic or undecodable labels and unrecognized element types are
reported as uncheckable. Module and Include Controller targets are not expanded
and are reported as uncheckable. The lint checks saved labels; it cannot resolve
runtime changes or result labels generated dynamically by scripts or plugins.

## Source layout

- [`jmx-lint/src/lints/`](jmx-lint/src/lints/): lint rules, execution and suppressions.
- [`jmx-lint/src/config/`](jmx-lint/src/config/): configuration parsing and application.
- [`jmx-lint/src/main.rs`](jmx-lint/src/main.rs): CLI entry point.
- [`jmx-lint/src/paths.rs`](jmx-lint/src/paths.rs): input discovery.
- [`jmx-lint/tests/`](jmx-lint/tests/): CLI tests and fixtures.
