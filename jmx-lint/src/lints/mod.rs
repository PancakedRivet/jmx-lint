mod engine;
mod http_client;
mod javascript;
mod jmeter_elements;
pub mod jmeter_version;
mod module_controller_links;
mod properties;
mod suppressions;
mod transaction_children;
mod transaction_names;
mod unique_result_names;

pub use engine::lint_file;

#[derive(clap::Args, Clone, Default)]
#[expect(clippy::struct_excessive_bools, reason = "Independent CLI flags")]
pub struct Lints {
    /// Check module controller links
    #[arg(long)]
    pub(crate) module_controller_links: bool,

    #[arg(long, help = "Check that user-set JMeter properties are read")]
    pub(crate) unused_properties: bool,

    #[arg(long, help = "Check that user-set JMeter variables are read")]
    pub(crate) unused_variables: bool,

    #[arg(
        long,
        help = "Check JSR223 samplers and processors for JavaScript engines"
    )]
    pub(crate) javascript_engine: bool,

    #[arg(
        long,
        help = "Check that HTTP samplers use HttpClient4 instead of Java"
    )]
    pub(crate) http_client: bool,

    #[arg(long, help = "Check that transaction controller labels end in .txn")]
    pub(crate) transaction_controller_names: bool,

    #[arg(
        long,
        help = "Check result labels against their transaction controller stem"
    )]
    pub(crate) transaction_child_names: bool,

    #[arg(
        long,
        help = "Check that sampler and transaction result names are unique"
    )]
    pub(crate) unique_result_names: bool,

    #[arg(
        long,
        value_name = "VERSION",
        help = "Check the JMeter version saved in each JMX file"
    )]
    pub(crate) jmeter_version: Option<jmeter_version::Version>,
}

impl Lints {
    pub(crate) fn selected(&self) -> Vec<Self> {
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
