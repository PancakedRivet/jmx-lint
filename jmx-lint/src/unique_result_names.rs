use std::collections::BTreeMap;
use std::io;

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};

use crate::jmeter_elements::{Kind, classify};

enum Context {
    Root,
    Tree,
    Other,
}

struct Occurrence {
    kind: &'static str,
    position: u64,
    suppressed: bool,
}

#[derive(Default)]
pub struct Collector {
    version: XmlVersion,
    stack: Vec<Context>,
    names: BTreeMap<String, Vec<Occurrence>>,
    diagnostics: Vec<String>,
}

fn invalid(error: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

impl Collector {
    pub fn event(&mut self, event: &Event<'_>, position: u64, suppressed: bool) -> io::Result<()> {
        match event {
            Event::Decl(declaration) => {
                self.version = declaration.xml_version().map_err(invalid)?;
            }
            Event::Start(element) => {
                let tag = element.name();
                let tree = tag.as_ref() == "hashTree"
                    && matches!(self.stack.last(), Some(Context::Root | Context::Tree));
                if matches!(self.stack.last(), Some(Context::Tree)) && !tree {
                    self.check(element, position, suppressed)?;
                }
                self.stack.push(
                    if self.stack.is_empty() && tag.as_ref() == "jmeterTestPlan" {
                        Context::Root
                    } else if tree {
                        Context::Tree
                    } else {
                        Context::Other
                    },
                );
            }
            Event::Empty(element)
                if matches!(self.stack.last(), Some(Context::Tree))
                    && element.name().as_ref() != "hashTree" =>
            {
                self.check(element, position, suppressed)?;
            }
            Event::End(_) => {
                self.stack.pop();
            }
            _ => {}
        }
        Ok(())
    }

    fn check(
        &mut self,
        element: &BytesStart<'_>,
        position: u64,
        suppressed: bool,
    ) -> io::Result<()> {
        let tag = element.name().as_ref().to_owned();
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
            if !suppressed {
                self.diagnostics.push(format!(
                    "cannot identify element type at byte {position}: {error}"
                ));
            }
            return Ok(());
        }
        let class = class.as_deref().unwrap_or(&tag);
        let kind = match classify(class) {
            Kind::Sampler => "sampler",
            Kind::Transaction => "transaction controller",
            Kind::External => {
                if !suppressed {
                    self.diagnostics.push(format!(
                        "cannot verify result names from {class} at byte {position}: referenced tree is not expanded"
                    ));
                }
                return Ok(());
            }
            Kind::Unknown => {
                if !suppressed {
                    self.diagnostics.push(format!(
                        "cannot determine whether element {class:?} at byte {position} produces results"
                    ));
                }
                return Ok(());
            }
            Kind::Other => return Ok(()),
        };
        if let Some(error) = name_error {
            if !suppressed {
                self.diagnostics.push(format!(
                    "{kind} at byte {position}: cannot decode result name: {error}"
                ));
            }
        } else if let Some(name) = name.filter(|name| !name.is_empty()) {
            if name.contains("${") {
                if !suppressed {
                    self.diagnostics.push(format!(
                        "{kind} {name:?} at byte {position}: cannot verify dynamic result name"
                    ));
                }
            } else {
                self.names.entry(name).or_default().push(Occurrence {
                    kind,
                    position,
                    suppressed,
                });
            }
        } else if !suppressed {
            self.diagnostics
                .push(format!("{kind} at byte {position}: missing result name"));
        }
        Ok(())
    }

    pub fn diagnostics(mut self) -> Vec<String> {
        for (name, occurrences) in self.names {
            if occurrences.len() < 2 || occurrences.iter().all(|item| item.suppressed) {
                continue;
            }
            let locations = occurrences
                .iter()
                .map(|item| {
                    let suffix = if item.suppressed { " (suppressed)" } else { "" };
                    format!("{} at byte {}{suffix}", item.kind, item.position)
                })
                .collect::<Vec<_>>()
                .join("; ");
            self.diagnostics
                .push(format!("duplicate result name {name:?}: {locations}"));
        }
        self.diagnostics
    }
}
