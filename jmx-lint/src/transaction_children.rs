use std::io;

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};

const SAMPLERS: &[&str] = &[
    "AccessLogSampler",
    "AjpSampler",
    "BeanShellSampler",
    "BoltSampler",
    "BSFSampler",
    "DebugSampler",
    "FTPSampler",
    "HTTPSampler",
    "HTTPSampler2",
    "HTTPSamplerProxy",
    "JavaSampler",
    "JDBCSampler",
    "JMSSampler",
    "JSR223Sampler",
    "JUnitSampler",
    "LDAPExtSampler",
    "LDAPSampler",
    "MailReaderSampler",
    "MongoScriptSampler",
    "PublisherSampler",
    "SmtpSampler",
    "SubscriberSampler",
    "SystemSampler",
    "TCPSampler",
];

const NON_RESULTS: &[&str] = &[
    "AnchorModifier",
    "Arguments",
    "AssertionVisualizer",
    "AuthManager",
    "BackendListener",
    "BeanShellAssertion",
    "BeanShellListener",
    "BeanShellPostProcessor",
    "BeanShellPreProcessor",
    "BeanShellTimer",
    "BoltConnectionElement",
    "BoundaryExtractor",
    "BSFAssertion",
    "BSFListener",
    "BSFPostProcessor",
    "BSFPreProcessor",
    "BSFTimer",
    "CacheManager",
    "CompareAssertion",
    "ComparisonVisualizer",
    "ConfigTestElement",
    "ConstantThroughputTimer",
    "ConstantTimer",
    "CookieManager",
    "CounterConfig",
    "CriticalSectionController",
    "CSVDataSet",
    "DebugPostProcessor",
    "DataSourceElement",
    "DNSCacheManager",
    "DurationAssertion",
    "ForeachController",
    "GaussianRandomTimer",
    "GenericController",
    "GraphAccumVisualizer",
    "GraphVisualizer",
    "HeaderManager",
    "HTMLAssertion",
    "HtmlExtractor",
    "HttpMirrorControl",
    "IfController",
    "InterleaveControl",
    "JavaConfig",
    "JDBCDataSource",
    "JDBCPostProcessor",
    "JDBCPreProcessor",
    "JMESPathAssertion",
    "JMESPathExtractor",
    "JSONPathAssertion",
    "JSONPostProcessor",
    "JSR223Assertion",
    "JSR223Listener",
    "JSR223PostProcessor",
    "JSR223PreProcessor",
    "JSR223Timer",
    "KeystoreConfig",
    "LoginConfig",
    "LoopController",
    "MailerResultCollector",
    "MailerVisualizer",
    "MD5HexAssertion",
    "MongoSourceElement",
    "OnceOnlyController",
    "OpenModelThreadGroupController",
    "PoissonRandomTimer",
    "PreciseThroughputTimer",
    "ProxyControl",
    "RandomController",
    "RandomOrderController",
    "RandomVariableConfig",
    "RecordingController",
    "RecordController",
    "RegexExtractor",
    "RegExUserParameters",
    "ResponseAssertion",
    "ResultAction",
    "ResultCollector",
    "ResultSaver",
    "RunTime",
    "SampleTimeout",
    "SimpleDataWriter",
    "SizeAssertion",
    "SMIMEAssertion",
    "SMIMEAssertionTestElement",
    "StatGraphVisualizer",
    "StatVisualizer",
    "RespTimeGraphVisualizer",
    "SubstitutionElement",
    "Summariser",
    "SummaryReport",
    "SwitchController",
    "SyncTimer",
    "TableVisualizer",
    "TestAction",
    "TestFragmentController",
    "TestPlan",
    "ThreadGroup",
    "SetupThreadGroup",
    "PostThreadGroup",
    "OpenModelThreadGroup",
    "ThroughputController",
    "UniformRandomTimer",
    "URLRewritingModifier",
    "UserParameters",
    "ViewResultsFullVisualizer",
    "WhileController",
    "XMLAssertion",
    "XMLSchemaAssertion",
    "XPathAssertion",
    "XPath2Assertion",
    "XPathExtractor",
    "XPath2Extractor",
];

#[derive(Clone)]
struct Transaction {
    name: String,
    stem: Option<String>,
    position: u64,
}

struct ChildScope(Option<Transaction>);

enum Frame {
    Root,
    Tree {
        scope: Option<Transaction>,
        pending: Option<ChildScope>,
    },
    Node {
        child_scope: Option<Transaction>,
    },
    Other,
}

enum Kind {
    Transaction,
    Sampler,
    Other,
    External,
    Unknown,
}

#[derive(Default)]
pub struct Collector {
    version: XmlVersion,
    stack: Vec<Frame>,
    diagnostics: Vec<String>,
}

fn invalid(error: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

fn classify(class: &str) -> Kind {
    if class.contains('.') && !class.starts_with("org.apache.jmeter.") {
        return Kind::Unknown;
    }
    let short = class.rsplit('.').next().unwrap_or(class);
    if short == "TransactionController" {
        Kind::Transaction
    } else if SAMPLERS.contains(&short) {
        Kind::Sampler
    } else if matches!(short, "ModuleController" | "IncludeController") {
        Kind::External
    } else if NON_RESULTS.contains(&short) {
        Kind::Other
    } else {
        Kind::Unknown
    }
}

fn child_segment<'a>(stem: &str, name: &'a str) -> Option<&'a str> {
    let suffix = name.strip_prefix(stem)?.strip_prefix('.')?;
    (!suffix.is_empty() && !suffix.contains('.')).then_some(suffix)
}

impl Collector {
    pub fn event(&mut self, event: &Event<'_>, position: u64, suppressed: bool) -> io::Result<()> {
        let previous = self.diagnostics.len();
        let result = self.process_event(event, position);
        if suppressed {
            self.diagnostics.truncate(previous);
        }
        result
    }

    fn process_event(&mut self, event: &Event<'_>, position: u64) -> io::Result<()> {
        match event {
            Event::Decl(declaration) => {
                self.version = declaration.xml_version().map_err(invalid)?;
            }
            Event::Start(element) => {
                let frame = self.start(element, position)?;
                self.stack.push(frame);
            }
            Event::Empty(element) => {
                let frame = self.start(element, position)?;
                self.stack.push(frame);
                self.end();
            }
            Event::End(_) => self.end(),
            _ => {}
        }
        Ok(())
    }

    fn start(&mut self, element: &BytesStart<'_>, position: u64) -> io::Result<Frame> {
        let tag = element.name().as_ref().to_owned();
        if self.stack.is_empty() && tag == "jmeterTestPlan" {
            return Ok(Frame::Root);
        }
        if tag == "hashTree" {
            return match self.stack.last_mut() {
                Some(Frame::Root) => Ok(Frame::Tree {
                    scope: None,
                    pending: None,
                }),
                Some(Frame::Tree { scope, pending }) => {
                    let child_scope = pending.take().map_or_else(|| {
                        if scope.is_some() {
                            self.diagnostics.push(format!(
                                "cannot verify transaction children: hashTree at byte {position} has no preceding element"
                            ));
                        }
                        scope.clone()
                    }, |child| child.0);
                    Ok(Frame::Tree {
                        scope: child_scope,
                        pending: None,
                    })
                }
                _ => Ok(Frame::Other),
            };
        }
        if let Some(Frame::Tree { scope, pending }) = self.stack.last_mut() {
            let scope = scope.clone();
            *pending = None;
            let child_scope = self.node(element, &tag, position, scope)?;
            return Ok(Frame::Node { child_scope });
        }
        Ok(Frame::Other)
    }

    fn end(&mut self) {
        if let Some(Frame::Node { child_scope }) = self.stack.pop()
            && let Some(Frame::Tree { pending, .. }) = self.stack.last_mut()
        {
            *pending = Some(ChildScope(child_scope));
        }
    }

    fn node(
        &mut self,
        element: &BytesStart<'_>,
        tag: &str,
        position: u64,
        scope: Option<Transaction>,
    ) -> io::Result<Option<Transaction>> {
        let mut class = None;
        let mut name = None;
        let mut class_error = None;
        let mut name_error = None;
        for attribute in element.attributes() {
            let attribute = attribute.map_err(invalid)?;
            match attribute.key.as_ref() {
                "testclass" => match attribute.normalized_value(self.version) {
                    Ok(value) => class = Some(value.into_owned()),
                    Err(error) => class_error = Some(error.to_string()),
                },
                "testname" => match attribute.normalized_value(self.version) {
                    Ok(value) => name = Some(value.into_owned()),
                    Err(error) => name_error = Some(error.to_string()),
                },
                _ => {}
            }
        }
        if let Some(error) = class_error {
            if scope.is_some() || matches!(classify(tag), Kind::Transaction) {
                self.diagnostics.push(format!(
                    "cannot identify element type at byte {position}: {error}"
                ));
            }
            if matches!(classify(tag), Kind::Transaction) {
                return Ok(Some(Transaction {
                    name: "<unknown>".to_owned(),
                    stem: None,
                    position,
                }));
            }
            return Ok(scope);
        }
        let class = class.as_deref().unwrap_or(tag);
        match classify(class) {
            Kind::Transaction => Ok(Some(self.transaction(
                name,
                name_error,
                position,
                scope.as_ref(),
            ))),
            Kind::Sampler if scope.is_some() => {
                if let Some(transaction) = &scope {
                    self.sampler(name, name_error, position, transaction);
                }
                Ok(scope)
            }
            Kind::External if scope.is_some() => {
                self.diagnostics.push(format!(
                    "cannot verify transaction children of {class} at byte {position}: referenced tree is not expanded"
                ));
                Ok(scope)
            }
            Kind::Unknown if scope.is_some() => {
                self.diagnostics.push(format!(
                    "cannot determine whether element {class:?} at byte {position} produces results"
                ));
                Ok(scope)
            }
            _ => Ok(scope),
        }
    }

    fn transaction(
        &mut self,
        name: Option<String>,
        error: Option<String>,
        position: u64,
        parent: Option<&Transaction>,
    ) -> Transaction {
        let name = match (name, error) {
            (_, Some(error)) => {
                self.diagnostics.push(format!(
                    "transaction controller at byte {position}: cannot decode label: {error}"
                ));
                return Transaction {
                    name: "<unknown>".to_owned(),
                    stem: None,
                    position,
                };
            }
            (Some(name), None) => name,
            (None, None) => String::new(),
        };
        let stem = name.strip_suffix(".txn").filter(|stem| !stem.is_empty());
        if stem.is_none() || name.contains("${") {
            self.diagnostics.push(format!(
                "transaction controller {name:?} at byte {position}: cannot verify children without a nonempty, static .txn stem"
            ));
            return Transaction {
                name,
                stem: None,
                position,
            };
        }
        if let Some(parent) = parent
            && let Some(parent_stem) = &parent.stem
            && stem
                .and_then(|stem| child_segment(parent_stem, stem))
                .is_none()
        {
            self.diagnostics.push(format!(
                "nested transaction controller {name:?} at byte {position}: expected {parent_stem}.<name>.txn under {:?} at byte {}",
                parent.name, parent.position
            ));
        }
        Transaction {
            stem: stem.map(str::to_owned),
            name,
            position,
        }
    }

    fn sampler(
        &mut self,
        name: Option<String>,
        error: Option<String>,
        position: u64,
        transaction: &Transaction,
    ) {
        let Some(stem) = &transaction.stem else {
            return;
        };
        if let Some(error) = error {
            self.diagnostics.push(format!(
                "sampler at byte {position}: cannot decode label: {error}"
            ));
        } else if let Some(name) = name {
            if name.contains("${") {
                self.diagnostics.push(format!(
                    "sampler {name:?} at byte {position}: cannot verify dynamic label under transaction {:?} at byte {}",
                    transaction.name, transaction.position
                ));
            } else if child_segment(stem, &name).is_none() {
                self.diagnostics.push(format!(
                    "sampler {name:?} at byte {position}: expected {stem}.<name> under transaction {:?} at byte {}",
                    transaction.name, transaction.position
                ));
            }
        } else {
            self.diagnostics.push(format!(
                "sampler at byte {position}: missing label; expected {stem}.<name> under transaction {:?} at byte {}",
                transaction.name, transaction.position
            ));
        }
    }

    pub fn diagnostics(self) -> Vec<String> {
        self.diagnostics
    }
}
