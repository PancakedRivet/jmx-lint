use std::io;

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};

enum Frame {
    Element {
        description: String,
    },
    Language {
        description: String,
        value: String,
        valid: bool,
    },
    Other,
}

#[derive(Default)]
pub struct Collector {
    stack: Vec<Frame>,
    version: XmlVersion,
    diagnostics: Vec<String>,
}

fn invalid(error: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

fn component(class: &str) -> Option<&'static str> {
    match class.rsplit('.').next()? {
        "JSR223Sampler" => Some("JSR223 sampler"),
        "JSR223PreProcessor" => Some("JSR223 preprocessor"),
        "JSR223PostProcessor" => Some("JSR223 postprocessor"),
        _ => None,
    }
}

fn is_javascript(language: &str) -> bool {
    [
        "javascript",
        "js",
        "ecmascript",
        "nashorn",
        "rhino",
        "graal.js",
        "graal-js",
        "graaljs",
        "graaljspolyglot",
    ]
    .iter()
    .any(|name| language.eq_ignore_ascii_case(name))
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
                if let Some(Frame::Language { value, .. }) = self.stack.last_mut() {
                    value.push_str(&text.xml_content(self.version));
                }
            }
            Event::CData(text) => {
                if let Some(Frame::Language { value, .. }) = self.stack.last_mut() {
                    value.push_str(&text.xml_content(self.version));
                }
            }
            Event::GeneralRef(reference) => {
                if let Some(Frame::Language {
                    description,
                    value,
                    valid,
                }) = self.stack.last_mut()
                {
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
                                    "{description}: cannot verify script language; unsupported entity &{name}; at byte {position}"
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
    ) -> io::Result<Option<String>> {
        for attribute in element.attributes() {
            let attribute = attribute.map_err(invalid)?;
            if attribute.key.as_ref() == name {
                return match attribute.normalized_value(self.version) {
                    Ok(value) => Ok(Some(value.into_owned())),
                    Err(error) => {
                        let context = match self.stack.last() {
                            Some(Frame::Element { description }) => format!(" in {description}"),
                            _ => String::new(),
                        };
                        self.diagnostics.push(format!(
                            "cannot verify script language{context}: cannot decode XML attribute {name:?} at byte {position}: {error}"
                        ));
                        Ok(None)
                    }
                };
            }
        }
        Ok(None)
    }

    fn start(&mut self, element: &BytesStart<'_>, position: u64) -> io::Result<()> {
        let tag = element.name().as_ref().to_owned();
        let class = self.attribute(element, "testclass", position)?;
        let kind = component(&tag).or_else(|| class.as_deref().and_then(component));
        let frame = if let Some(kind) = kind {
            let name = self.attribute(element, "testname", position)?;
            let description = name.map_or_else(
                || format!("{kind} at byte {position}"),
                |name| format!("{kind} {name:?} at byte {position}"),
            );
            Frame::Element { description }
        } else if tag == "stringProp" && matches!(self.stack.last(), Some(Frame::Element { .. })) {
            let name = self.attribute(element, "name", position)?;
            if name.as_deref() == Some("scriptLanguage") {
                if let Some(Frame::Element { description }) = self.stack.last() {
                    Frame::Language {
                        description: description.clone(),
                        value: String::new(),
                        valid: true,
                    }
                } else {
                    Frame::Other
                }
            } else {
                Frame::Other
            }
        } else {
            Frame::Other
        };
        self.stack.push(frame);
        Ok(())
    }

    fn end(&mut self) {
        if let Some(Frame::Language {
            description,
            value,
            valid: true,
        }) = self.stack.pop()
        {
            let language = value.trim();
            if is_javascript(language) {
                self.diagnostics
                    .push(format!("{description}: JavaScript engine {language:?}"));
            } else if language.contains("${") {
                self.diagnostics.push(format!(
                    "{description}: cannot verify dynamic script language {language:?}"
                ));
            }
        }
    }

    pub fn diagnostics(self) -> Vec<String> {
        self.diagnostics
    }
}
