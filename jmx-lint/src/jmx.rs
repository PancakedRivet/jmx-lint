use std::io;

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};

use crate::suppressions::Suppressions;

#[derive(Clone)]
struct Node {
    path: Vec<String>,
    class: String,
    traversable: bool,
}

struct Module {
    location: Vec<String>,
    target: Option<Vec<String>>,
    position: u64,
    uncheckable: bool,
}

struct Tree {
    path: Vec<String>,
    traversable: bool,
    pending: Option<Node>,
}

enum Kind {
    Other,
    Tree(Tree),
    Module(usize),
    Path(usize),
    PathPart { module: usize, value: String },
}

struct Frame {
    tag: String,
    kind: Kind,
}

#[derive(Default)]
pub struct Collector {
    stack: Vec<Frame>,
    nodes: Vec<Node>,
    modules: Vec<Module>,
    version: XmlVersion,
    errors: Vec<String>,
    unknown_nodes: bool,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn attributes(
    element: &BytesStart<'_>,
    version: XmlVersion,
    position: u64,
) -> io::Result<(Attributes, Vec<String>)> {
    let mut result = Attributes::default();
    let mut errors = Vec::new();
    for attribute in element.attributes() {
        let attribute = attribute.map_err(|error| invalid(error.to_string()))?;
        let destination = match attribute.key.as_ref() {
            "testname" => &mut result.testname,
            "testclass" => &mut result.testclass,
            "name" => &mut result.name,
            _ => continue,
        };
        match attribute.normalized_value(version) {
            Ok(value) => *destination = Some(value.into_owned()),
            Err(error) => errors.push(format!(
                "cannot decode XML attribute {:?} at byte {position}: {error}",
                attribute.key.as_ref()
            )),
        }
    }
    Ok((result, errors))
}

#[derive(Default)]
struct Attributes {
    testname: Option<String>,
    testclass: Option<String>,
    name: Option<String>,
}

fn is_module(class: &str) -> bool {
    class.rsplit('.').next() == Some("ModuleController")
}

impl Collector {
    pub fn event(&mut self, event: &Event<'_>, position: u64, suppressed: bool) -> io::Result<()> {
        let previous = self.errors.len();
        let result = self.process_event(event, position);
        if suppressed {
            self.errors.truncate(previous);
        }
        result
    }

    fn process_event(&mut self, event: &Event<'_>, position: u64) -> io::Result<()> {
        match event {
            Event::Decl(declaration) => {
                self.version = declaration
                    .xml_version()
                    .map_err(|error| invalid(error.to_string()))?;
            }
            Event::Start(element) => self.start(element, position)?,
            Event::Empty(element) => {
                self.start(element, position)?;
                self.end();
            }
            Event::End(_) => self.end(),
            Event::Text(text) => {
                if let Some(Frame {
                    kind: Kind::PathPart { value, .. },
                    ..
                }) = self.stack.last_mut()
                {
                    value.push_str(&text.xml_content(self.version));
                }
            }
            Event::CData(text) => {
                if let Some(Frame {
                    kind: Kind::PathPart { value, .. },
                    ..
                }) = self.stack.last_mut()
                {
                    value.push_str(&text.xml_content(self.version));
                }
            }
            Event::GeneralRef(reference) => {
                if let Some(Frame {
                    kind: Kind::PathPart { module, value },
                    ..
                }) = self.stack.last_mut()
                {
                    if let Some(character) = reference
                        .resolve_char_ref()
                        .map_err(|error| invalid(error.to_string()))?
                    {
                        value.push(character);
                    } else {
                        let character = match reference.as_ref() {
                            "amp" => '&',
                            "lt" => '<',
                            "gt" => '>',
                            "apos" => '\'',
                            "quot" => '"',
                            name => {
                                self.errors.push(format!(
                                    "unsupported entity reference &{name}; in module path at byte {position}"
                                ));
                                let module = self
                                    .modules
                                    .get_mut(*module)
                                    .ok_or_else(|| invalid("invalid module index"))?;
                                module.uncheckable = true;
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

    fn start(&mut self, element: &BytesStart<'_>, position: u64) -> io::Result<()> {
        let tag = element.name().as_ref().to_owned();
        let (attrs, errors) = attributes(element, self.version, position)?;
        let incomplete = !errors.is_empty();
        self.errors.extend(errors);
        let kind = match self.stack.last_mut() {
            Some(Frame {
                tag: parent,
                kind: Kind::Tree(tree),
            }) if parent == "hashTree" && tag == "hashTree" => {
                if let Some(node) = tree.pending.take() {
                    Kind::Tree(Tree {
                        path: node.path,
                        traversable: node.traversable,
                        pending: None,
                    })
                } else {
                    self.errors.push(format!(
                        "JMX hashTree at byte {position} has no preceding test element"
                    ));
                    Kind::Other
                }
            }
            Some(Frame {
                kind: Kind::Tree(tree),
                ..
            }) => {
                let class = attrs.testclass.unwrap_or_else(|| tag.clone());
                let module = is_module(&class);
                let mut path = tree.path.clone();
                path.push(attrs.testname.unwrap_or_default());
                let node = Node {
                    path: path.clone(),
                    class,
                    traversable: tree.traversable && !module && !incomplete,
                };
                self.unknown_nodes |= incomplete;
                tree.pending = Some(node.clone());
                self.nodes.push(node);
                if module {
                    let index = self.modules.len();
                    self.modules.push(Module {
                        location: path,
                        target: None,
                        position,
                        uncheckable: incomplete,
                    });
                    Kind::Module(index)
                } else {
                    Kind::Other
                }
            }
            Some(Frame { tag: parent, .. }) if parent == "jmeterTestPlan" && tag == "hashTree" => {
                Kind::Tree(Tree {
                    path: Vec::new(),
                    traversable: true,
                    pending: None,
                })
            }
            Some(Frame {
                kind: Kind::Module(index),
                ..
            }) if incomplete => {
                let module = self
                    .modules
                    .get_mut(*index)
                    .ok_or_else(|| invalid("invalid module index"))?;
                module.uncheckable = true;
                Kind::Other
            }
            Some(Frame {
                kind: Kind::Module(index),
                ..
            }) if tag == "collectionProp"
                && attrs.name.as_deref() == Some("ModuleController.node_path") =>
            {
                let index = *index;
                self.begin_path(index)?
            }
            Some(Frame {
                kind: Kind::Path(index),
                ..
            }) if incomplete || tag == "stringProp" => {
                if incomplete {
                    let module = self
                        .modules
                        .get_mut(*index)
                        .ok_or_else(|| invalid("invalid module index"))?;
                    module.uncheckable = true;
                    Kind::Other
                } else {
                    Kind::PathPart {
                        module: *index,
                        value: String::new(),
                    }
                }
            }
            _ => Kind::Other,
        };
        self.stack.push(Frame { tag, kind });
        Ok(())
    }

    fn begin_path(&mut self, index: usize) -> io::Result<Kind> {
        let module = self
            .modules
            .get_mut(index)
            .ok_or_else(|| invalid("invalid module index"))?;
        if module.target.is_some() {
            module.uncheckable = true;
            self.errors.push(format!(
                "module controller {:?} at byte {} has multiple node paths",
                module.location.join(" > "),
                module.position
            ));
            Ok(Kind::Other)
        } else {
            module.target = Some(Vec::new());
            Ok(Kind::Path(index))
        }
    }

    fn end(&mut self) {
        if let Some(Frame {
            kind: Kind::PathPart { module, value },
            ..
        }) = self.stack.pop()
            && let Some(target) = self
                .modules
                .get_mut(module)
                .and_then(|module| module.target.as_mut())
        {
            target.push(value);
        }
    }

    pub fn diagnostics(&self, suppressions: &Suppressions) -> Vec<String> {
        let mut diagnostics = self.errors.clone();
        diagnostics.extend(self.modules.iter().filter_map(|module| {
            if module.uncheckable
                || suppressions.contains("module-controller-links", module.position)
            {
                return None;
            }
            let target = module.target.as_deref().unwrap_or_default();
            // JMeter skips the synthetic GUI root, the first path component.
            let path = target.get(1..).unwrap_or_default();
            let valid = !path.is_empty()
                && self
                    .nodes
                    .iter()
                    .rev()
                    .find(|node| node.traversable && node.path == path)
                    .is_some_and(|node| {
                        node.class
                            .rsplit('.')
                            .next()
                            .is_some_and(|class| class.ends_with("Controller") && !is_module(class))
                    });
            if valid {
                None
            } else {
                let target = if target.is_empty() {
                    "<no target selected>".to_owned()
                } else {
                    target.join(" > ")
                };
                let issue = if !path.is_empty() && self.unknown_nodes {
                    "could not verify target path due to undecodable XML attributes"
                } else {
                    "invalid target path"
                };
                Some(format!(
                    "module controller {:?} at byte {}: {issue}: {}",
                    module.location.join(" > "),
                    module.position,
                    target
                ))
            }
        }));
        diagnostics
    }
}
