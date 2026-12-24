use std::io;

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};

use super::suppressions::Suppressions;

#[derive(Default)]
enum Implementation {
    #[default]
    Unset,
    Value(String),
    Unknown,
}

enum Kind {
    Sampler,
    Defaults,
    Other,
}

struct Node {
    kind: Kind,
    description: String,
    position: u64,
    scope: usize,
    children: Option<usize>,
    enabled: bool,
    implementation: Implementation,
}

struct Scope {
    parent: Option<usize>,
    nodes: Vec<usize>,
    pending: Option<usize>,
}

enum Frame {
    Tree(usize),
    Node(usize),
    Implementation {
        node: usize,
        value: String,
        valid: bool,
    },
    Other,
}

enum Attribute {
    Missing,
    Value(String),
    Invalid,
}

#[derive(Default)]
pub struct Collector {
    stack: Vec<Frame>,
    scopes: Vec<Scope>,
    nodes: Vec<Node>,
    diagnostics: Vec<String>,
    version: XmlVersion,
}

fn invalid(error: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

fn class_is(value: &str, names: &[&str]) -> bool {
    value
        .rsplit('.')
        .next()
        .is_some_and(|name| names.contains(&name))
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
            Event::Start(element) => self.start(element, position)?,
            Event::Empty(element) => {
                self.start(element, position)?;
                self.end();
            }
            Event::End(_) => self.end(),
            Event::Text(text) => {
                if let Some(Frame::Implementation { value, .. }) = self.stack.last_mut() {
                    value.push_str(&text.xml_content(self.version));
                }
            }
            Event::CData(text) => {
                if let Some(Frame::Implementation { value, .. }) = self.stack.last_mut() {
                    value.push_str(&text.xml_content(self.version));
                }
            }
            Event::GeneralRef(reference) => {
                if let Some(Frame::Implementation { value, valid, .. }) = self.stack.last_mut() {
                    if let Some(character) = reference.resolve_char_ref().map_err(invalid)? {
                        value.push(character);
                    } else {
                        let character = match reference.as_ref() {
                            "amp" => '&',
                            "lt" => '<',
                            "gt" => '>',
                            "apos" => '\'',
                            "quot" => '"',
                            name => {
                                self.diagnostics.push(format!(
                                    "cannot verify HTTP implementation: unsupported entity &{name}; at byte {position}"
                                ));
                                *valid = false;
                                return Ok(());
                            }
                        };
                        value.push(character);
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn attribute(
        &mut self,
        element: &BytesStart<'_>,
        name: &str,
        position: u64,
    ) -> io::Result<Attribute> {
        for attribute in element.attributes() {
            let attribute = attribute.map_err(invalid)?;
            if attribute.key.as_ref() == name {
                return match attribute.normalized_value(self.version) {
                    Ok(value) => Ok(Attribute::Value(value.into_owned())),
                    Err(error) => {
                        self.diagnostics.push(format!(
                            "cannot verify HTTP implementation: cannot decode XML attribute {name:?} at byte {position}: {error}"
                        ));
                        Ok(Attribute::Invalid)
                    }
                };
            }
        }
        Ok(Attribute::Missing)
    }

    fn start(&mut self, element: &BytesStart<'_>, position: u64) -> io::Result<()> {
        let tag = element.name().as_ref().to_owned();
        let frame = match self.stack.last() {
            Some(Frame::Tree(scope)) if tag == "hashTree" => {
                let parent = *scope;
                let owner = self
                    .scopes
                    .get_mut(parent)
                    .and_then(|scope| scope.pending.take());
                if owner.is_none() {
                    self.diagnostics.push(format!(
                        "cannot verify HTTP defaults: hashTree at byte {position} has no preceding test element"
                    ));
                }
                let child = self.new_scope(Some(parent));
                if let Some(node) = owner.and_then(|index| self.nodes.get_mut(index)) {
                    node.children = Some(child);
                }
                Frame::Tree(child)
            }
            Some(Frame::Tree(scope)) => {
                let scope = *scope;
                self.node(element, &tag, scope, position)?
            }
            Some(Frame::Node(node)) if tag == "stringProp" => {
                let node = *node;
                self.property(element, node, position)?
            }
            _ if tag == "hashTree" && self.stack.len() == 1 => Frame::Tree(self.new_scope(None)),
            _ => Frame::Other,
        };
        self.stack.push(frame);
        Ok(())
    }

    fn new_scope(&mut self, parent: Option<usize>) -> usize {
        let index = self.scopes.len();
        self.scopes.push(Scope {
            parent,
            nodes: Vec::new(),
            pending: None,
        });
        index
    }

    fn node(
        &mut self,
        element: &BytesStart<'_>,
        tag: &str,
        scope: usize,
        position: u64,
    ) -> io::Result<Frame> {
        let class = self.attribute(element, "testclass", position)?;
        let gui = self.attribute(element, "guiclass", position)?;
        let sampler_names = ["HTTPSamplerProxy", "HTTPSampler", "HTTPSampler2"];
        let is_sampler = class_is(tag, &sampler_names)
            || matches!(&class, Attribute::Value(value) if class_is(value, &sampler_names));
        let is_config = class_is(tag, &["ConfigTestElement"])
            || matches!(&class, Attribute::Value(value) if class_is(value, &["ConfigTestElement"]));
        let is_defaults = is_config
            && matches!(&gui, Attribute::Value(value) if class_is(value, &["HttpDefaultsGui", "SimpleConfigGui"]));
        let unknown_kind =
            matches!(class, Attribute::Invalid) || (is_config && matches!(gui, Attribute::Invalid));
        let kind = if is_sampler {
            Kind::Sampler
        } else if is_defaults || unknown_kind {
            Kind::Defaults
        } else {
            Kind::Other
        };
        let name = self.attribute(element, "testname", position)?;
        let description = match name {
            Attribute::Value(name) => format!("{name:?} at byte {position}"),
            Attribute::Missing | Attribute::Invalid => format!("at byte {position}"),
        };
        let enabled = self.attribute(element, "enabled", position)?;
        let (enabled, unknown_enabled) = match enabled {
            Attribute::Missing => (true, false),
            Attribute::Value(value) if value.eq_ignore_ascii_case("true") => (true, false),
            Attribute::Value(value) if value.eq_ignore_ascii_case("false") => (false, false),
            Attribute::Value(value) => {
                self.diagnostics.push(format!(
                    "cannot verify HTTP implementation: unsupported enabled value {value:?} at byte {position}"
                ));
                (true, true)
            }
            Attribute::Invalid => (true, true),
        };
        let index = self.nodes.len();
        self.nodes.push(Node {
            kind,
            description,
            position,
            scope,
            children: None,
            enabled,
            implementation: if unknown_kind || unknown_enabled {
                Implementation::Unknown
            } else {
                Implementation::Unset
            },
        });
        let tree = self
            .scopes
            .get_mut(scope)
            .ok_or_else(|| invalid("invalid HTTP scope"))?;
        tree.nodes.push(index);
        tree.pending = Some(index);
        Ok(Frame::Node(index))
    }

    fn property(
        &mut self,
        element: &BytesStart<'_>,
        node: usize,
        position: u64,
    ) -> io::Result<Frame> {
        if self
            .nodes
            .get(node)
            .is_none_or(|node| matches!(node.kind, Kind::Other))
        {
            return Ok(Frame::Other);
        }
        match self.attribute(element, "name", position)? {
            Attribute::Value(name) if name == "HTTPSampler.implementation" => {
                Ok(Frame::Implementation {
                    node,
                    value: String::new(),
                    valid: true,
                })
            }
            Attribute::Invalid => {
                if let Some(node) = self.nodes.get_mut(node) {
                    node.implementation = Implementation::Unknown;
                }
                Ok(Frame::Other)
            }
            _ => Ok(Frame::Other),
        }
    }

    fn end(&mut self) {
        if let Some(Frame::Implementation { node, value, valid }) = self.stack.pop()
            && let Some(node) = self.nodes.get_mut(node)
            && !matches!(node.implementation, Implementation::Unknown)
        {
            node.implementation = if valid {
                Implementation::Value(value)
            } else {
                Implementation::Unknown
            };
        }
    }

    fn defaults_in_scope(&self, index: usize) -> Option<&Node> {
        let scope = self.scopes.get(index)?;
        scope.nodes.iter().filter_map(|index| self.nodes.get(*index)).find(|node| {
            matches!(node.kind, Kind::Defaults)
                && node.enabled
                && !matches!(&node.implementation, Implementation::Unset)
                && !matches!(&node.implementation, Implementation::Value(value) if value.is_empty())
        })
    }

    fn effective_implementation<'a>(
        &'a self,
        sampler: &'a Node,
    ) -> Option<(&'a Implementation, &'a str)> {
        if !matches!(&sampler.implementation, Implementation::Unset)
            && !matches!(&sampler.implementation, Implementation::Value(value) if value.is_empty())
        {
            return Some((&sampler.implementation, &sampler.description));
        }
        if let Some(defaults) = sampler
            .children
            .and_then(|scope| self.defaults_in_scope(scope))
        {
            return Some((&defaults.implementation, &defaults.description));
        }
        let mut current = Some(sampler.scope);
        while let Some(scope) = current {
            if let Some(defaults) = self.defaults_in_scope(scope) {
                return Some((&defaults.implementation, &defaults.description));
            }
            current = self.scopes.get(scope).and_then(|scope| scope.parent);
        }
        None
    }

    pub fn diagnostics(mut self, suppressions: &Suppressions) -> Vec<String> {
        for sampler in self.nodes.iter().filter(|node| {
            matches!(node.kind, Kind::Sampler)
                && !suppressions.contains("http-client", node.position)
        }) {
            match self.effective_implementation(sampler) {
                Some((Implementation::Value(value), source))
                    if value == "Java" || value == "HTTPSampler" =>
                {
                    self.diagnostics.push(format!(
                        "HTTP sampler {} uses Java implementation (configured {}); use HttpClient4",
                        sampler.description, source
                    ));
                }
                Some((Implementation::Value(value), _))
                    if value == "HttpClient4" || value == "HttpClient3.1" => {}
                Some((Implementation::Value(value), source)) => {
                    self.diagnostics.push(format!(
                        "HTTP sampler {}: cannot verify HTTP implementation {value:?} (configured {source})",
                        sampler.description
                    ));
                }
                Some((Implementation::Unknown, source)) => {
                    self.diagnostics.push(format!(
                        "HTTP sampler {}: cannot verify HTTP implementation (configured {source})",
                        sampler.description
                    ));
                }
                Some((Implementation::Unset, _)) | None => {
                    self.diagnostics.push(format!(
                        "HTTP sampler {}: cannot verify HTTP implementation; depends on external jmeter.httpsampler (JMeter 5.6.3 defaults to HttpClient4)",
                        sampler.description
                    ));
                }
            }
        }
        self.diagnostics
    }
}
