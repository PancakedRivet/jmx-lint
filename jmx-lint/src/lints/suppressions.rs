use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, BufRead};

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;

const LINTS: &[&str] = &[
    "module-controller-links",
    "unused-properties",
    "unused-variables",
    "javascript-engine",
    "http-client",
    "transaction-controller-names",
    "transaction-child-names",
    "unique-result-names",
    "jmeter-version",
];

#[derive(Default)]
pub struct Suppressions {
    nodes: Vec<Node>,
    ranges: BTreeMap<String, Vec<(u64, u64)>>,
    pub diagnostics: Vec<String>,
}

struct Node {
    start: u64,
    end: u64,
    lints: BTreeSet<String>,
}

enum Frame {
    Root,
    Tree {
        owner: Option<usize>,
        pending: Option<usize>,
    },
    Node {
        start: u64,
        lints: BTreeSet<String>,
    },
    Comment {
        text: String,
        valid: bool,
        position: u64,
    },
    Other,
}

fn invalid(error: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

impl Suppressions {
    pub fn contains(&self, lint: &str, position: u64) -> bool {
        let Some(ranges) = self.ranges.get(lint) else {
            return false;
        };
        let index = ranges.partition_point(|(start, _)| *start <= position);
        index
            .checked_sub(1)
            .and_then(|index| ranges.get(index))
            .is_some_and(|(_, end)| position < *end)
    }

    pub fn read(input: impl BufRead) -> io::Result<Self> {
        let mut reader = Reader::from_reader(input);
        reader.config_mut().check_comments = true;
        let mut buffer = Vec::new();
        let mut frames = Vec::new();
        let mut result = Self::default();
        let mut version = XmlVersion::default();
        loop {
            let position = reader.buffer_position();
            let event = reader.read_event_into(&mut buffer).map_err(|error| {
                invalid(format!(
                    "XML error at byte {}: {error}",
                    reader.error_position()
                ))
            })?;
            match event {
                Event::Decl(declaration) => version = declaration.xml_version().map_err(invalid)?,
                Event::Start(ref element) | Event::Empty(ref element) => {
                    let frame = result.start(element, position, version, &mut frames)?;
                    frames.push(frame);
                    if matches!(event, Event::Empty(_)) {
                        result.end(&mut frames, reader.buffer_position());
                    }
                }
                Event::End(_) => result.end(&mut frames, reader.buffer_position()),
                Event::Text(text) => {
                    if let Some(Frame::Comment { text: value, .. }) = frames.last_mut() {
                        value.push_str(&text.xml_content(version));
                    }
                }
                Event::CData(text) => {
                    if let Some(Frame::Comment { text: value, .. }) = frames.last_mut() {
                        value.push_str(&text.xml_content(version));
                    }
                }
                Event::GeneralRef(reference) => {
                    if let Some(Frame::Comment { text, valid, .. }) = frames.last_mut() {
                        if let Some(character) = reference.resolve_char_ref().map_err(invalid)? {
                            text.push(character);
                        } else {
                            let character = match reference.as_ref() {
                                "amp" => Some('&'),
                                "lt" => Some('<'),
                                "gt" => Some('>'),
                                "apos" => Some('\''),
                                "quot" => Some('"'),
                                name => {
                                    result.diagnostics.push(format!(
                                        "cannot read lint suppression comment: unsupported entity &{name}; at byte {position}"
                                    ));
                                    *valid = false;
                                    None
                                }
                            };
                            if let Some(character) = character {
                                text.push(character);
                            }
                        }
                    }
                }
                Event::Eof => break,
                _ => {}
            }
            buffer.clear();
        }
        result.build_ranges();
        Ok(result)
    }

    fn build_ranges(&mut self) {
        for node in std::mem::take(&mut self.nodes) {
            for lint in node.lints {
                self.ranges
                    .entry(lint)
                    .or_default()
                    .push((node.start, node.end));
            }
        }
        for ranges in self.ranges.values_mut() {
            ranges.sort_unstable();
            let mut merged: Vec<(u64, u64)> = Vec::new();
            for (start, end) in std::mem::take(ranges) {
                if let Some((_, previous_end)) = merged.last_mut()
                    && start <= *previous_end
                {
                    *previous_end = (*previous_end).max(end);
                } else {
                    merged.push((start, end));
                }
            }
            *ranges = merged;
        }
    }

    fn start(
        &mut self,
        element: &BytesStart<'_>,
        position: u64,
        version: XmlVersion,
        frames: &mut [Frame],
    ) -> io::Result<Frame> {
        let tag = element.name();
        if frames.is_empty() && tag.as_ref() == "jmeterTestPlan" {
            return Ok(Frame::Root);
        }
        if tag.as_ref() == "hashTree" {
            match frames.last_mut() {
                Some(Frame::Root) => {
                    return Ok(Frame::Tree {
                        owner: None,
                        pending: None,
                    });
                }
                Some(Frame::Tree { pending, .. }) => {
                    return Ok(Frame::Tree {
                        owner: pending.take(),
                        pending: None,
                    });
                }
                _ => {}
            }
        }
        if let Some(Frame::Tree { pending, .. }) = frames.last_mut() {
            *pending = None;
            return Ok(Frame::Node {
                start: position,
                lints: BTreeSet::new(),
            });
        }
        if tag.as_ref() == "stringProp" && matches!(frames.last(), Some(Frame::Node { .. })) {
            for attribute in element.attributes() {
                let attribute = attribute.map_err(invalid)?;
                if attribute.key.as_ref() == "name" {
                    match attribute.normalized_value(version) {
                        Ok(value) if value == "TestPlan.comments" => {
                            return Ok(Frame::Comment {
                                text: String::new(),
                                valid: true,
                                position,
                            });
                        }
                        Err(error) => self.diagnostics.push(format!(
                            "cannot verify lint suppression: cannot decode property name at byte {position}: {error}"
                        )),
                        _ => {}
                    }
                    break;
                }
            }
        }
        Ok(Frame::Other)
    }

    fn end(&mut self, frames: &mut Vec<Frame>, end: u64) {
        match frames.pop() {
            Some(Frame::Node { start, lints }) => {
                let index = if lints.is_empty() {
                    None
                } else {
                    let index = self.nodes.len();
                    self.nodes.push(Node { start, end, lints });
                    Some(index)
                };
                if let Some(Frame::Tree { pending, .. }) = frames.last_mut() {
                    *pending = index;
                }
            }
            Some(Frame::Tree {
                owner: Some(index), ..
            }) => {
                if let Some(node) = self.nodes.get_mut(index) {
                    node.end = end;
                }
            }
            Some(Frame::Comment {
                text,
                valid: true,
                position,
            }) => {
                if let Some(Frame::Node { lints, .. }) = frames.last_mut() {
                    Self::parse_comment(&text, position, lints, &mut self.diagnostics);
                }
            }
            _ => {}
        }
    }

    fn parse_comment(
        text: &str,
        position: u64,
        lints: &mut BTreeSet<String>,
        diagnostics: &mut Vec<String>,
    ) {
        for line in text.lines() {
            for (offset, _) in line.match_indices("nolint:") {
                if line
                    .get(..offset)
                    .and_then(|prefix| prefix.chars().next_back())
                    .is_some_and(|character| {
                        character.is_ascii_alphanumeric() || matches!(character, '_' | '-')
                    })
                {
                    continue;
                }
                let Some(mut remaining) = line.get(offset.saturating_add("nolint:".len())..) else {
                    continue;
                };
                loop {
                    remaining = remaining.trim_start();
                    let len = remaining
                        .bytes()
                        .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
                        .count();
                    let name = remaining.get(..len).unwrap_or_default();
                    if name.is_empty() {
                        diagnostics.push(format!("empty nolint name at byte {position}"));
                        break;
                    }
                    if LINTS.contains(&name) {
                        lints.insert(name.to_owned());
                    } else {
                        diagnostics
                            .push(format!("unknown nolint name {name:?} at byte {position}"));
                    }
                    let Some(rest) = remaining.get(len..) else {
                        break;
                    };
                    if let Some(rest) = rest.trim_start().strip_prefix(',') {
                        remaining = rest;
                    } else {
                        break;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Suppressions;

    #[test]
    fn scopes_inherited_and_overlapping_suppressions() {
        let xml = r#"<jmeterTestPlan><hashTree>
          <TestPlan><stringProp name="TestPlan.comments">nolint:unused-properties</stringProp></TestPlan>
          <hashTree>
            <GenericController><stringProp name="TestPlan.comments">nolint:javascript-engine</stringProp></GenericController>
            <hashTree><JSR223Sampler testname="inside"/><hashTree/></hashTree>
            <JSR223Sampler testname="beside"/><hashTree/>
            <GenericController><stringProp name="TestPlan.comments">nolint:http-client</stringProp></GenericController>
            <JSR223Sampler testname="after-unpaired"/><hashTree>
              <HTTPSamplerProxy testname="nested sibling"/><hashTree/>
            </hashTree>
          </hashTree>
          <TestPlan testname="outside"/><hashTree/>
        </hashTree></jmeterTestPlan>"#;
        let suppressions = Suppressions::read(xml.as_bytes()).expect("read suppressions");
        let position = |text| u64::try_from(xml.find(text).expect("find marker")).expect("offset");

        assert!(suppressions.contains("unused-properties", position("inside")));
        assert!(suppressions.contains("unused-properties", position("beside")));
        assert!(!suppressions.contains("unused-properties", position("outside")));
        assert!(suppressions.contains(
            "javascript-engine",
            position("<hashTree><JSR223Sampler testname=\"inside\"")
        ));
        assert!(suppressions.contains("javascript-engine", position("inside")));
        assert!(!suppressions.contains("javascript-engine", position("beside")));
        assert!(!suppressions.contains("http-client", position("nested sibling")));
    }

    #[test]
    fn suppresses_structural_findings_only_inside_the_subtree() {
        let xml = r#"<jmeterTestPlan><hashTree><TestPlan/><hashTree>
          <GenericController><stringProp name="TestPlan.comments">nolint:module-controller-links</stringProp></GenericController>
          <hashTree><hashTree/></hashTree>
          <hashTree/>
        </hashTree></hashTree></jmeterTestPlan>"#;
        let suppressions = Suppressions::read(xml.as_bytes()).expect("read suppressions");
        let diagnostics = crate::lints::engine::parse_xml(
            xml.as_bytes(),
            crate::lints::Lints {
                module_controller_links: true,
                ..crate::lints::Lints::default()
            },
            &suppressions,
        )
        .expect("parse XML");
        assert_eq!(diagnostics.len(), 1);
        assert!(diagnostics[0].contains("no preceding test element"));
    }
}
