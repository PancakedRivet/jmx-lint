use std::io;
use std::str::FromStr;

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
#[serde(try_from = "String")]
pub struct Version(String);

impl TryFrom<String> for Version {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value.trim().is_empty() {
            Err("JMeter version must not be empty".to_owned())
        } else {
            Ok(Self(value))
        }
    }
}

impl FromStr for Version {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::try_from(value.to_owned())
    }
}

enum Context {
    Root,
    Tree,
    Other,
}

pub struct Collector {
    expected: Version,
    xml_version: XmlVersion,
    stack: Vec<Context>,
    saw_test_plan: bool,
    suppressed: bool,
    diagnostics: Vec<String>,
}

fn invalid(error: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

impl Collector {
    pub fn new(expected: Version) -> Self {
        Self {
            expected,
            xml_version: XmlVersion::default(),
            stack: Vec::new(),
            saw_test_plan: false,
            suppressed: false,
            diagnostics: Vec::new(),
        }
    }

    pub fn event(&mut self, event: &Event<'_>, position: u64, suppressed: bool) -> io::Result<()> {
        match event {
            Event::Decl(declaration) => {
                self.xml_version = declaration.xml_version().map_err(invalid)?;
            }
            Event::Start(element) | Event::Empty(element) => {
                let tag = element.name();
                if self.stack.is_empty() {
                    self.check_root(element, position)?;
                } else if matches!(self.stack.as_slice(), [Context::Root, Context::Tree])
                    && matches!(
                        tag.as_ref(),
                        "TestPlan" | "org.apache.jmeter.testelement.TestPlan"
                    )
                    && !self.saw_test_plan
                {
                    self.saw_test_plan = true;
                    self.suppressed = suppressed;
                }
                if matches!(event, Event::Start(_)) {
                    let context = if self.stack.is_empty() && tag.as_ref() == "jmeterTestPlan" {
                        Context::Root
                    } else if matches!(self.stack.as_slice(), [Context::Root])
                        && tag.as_ref() == "hashTree"
                    {
                        Context::Tree
                    } else {
                        Context::Other
                    };
                    self.stack.push(context);
                }
            }
            Event::End(_) => {
                self.stack.pop();
            }
            _ => {}
        }
        Ok(())
    }

    fn check_root(&mut self, element: &BytesStart<'_>, position: u64) -> io::Result<()> {
        if element.name().as_ref() != "jmeterTestPlan" {
            self.diagnostics.push(format!(
                "expected jmeterTestPlan root at byte {position}; cannot verify JMeter version"
            ));
            return Ok(());
        }
        for attribute in element.attributes() {
            let attribute = attribute.map_err(invalid)?;
            if attribute.key.as_ref() == "jmeter" {
                match attribute.normalized_value(self.xml_version) {
                    Ok(value) if value.is_empty() => self.diagnostics.push(format!(
                        "jmeterTestPlan at byte {position}: missing JMeter version; expected {:?}",
                        self.expected.0
                    )),
                    Ok(value) if value.contains("${") => self.diagnostics.push(format!(
                        "jmeterTestPlan at byte {position}: cannot verify dynamic JMeter version {value:?}"
                    )),
                    Ok(value) if !matches_version(&self.expected.0, &value) => {
                        self.diagnostics.push(format!(
                            "jmeterTestPlan at byte {position}: JMeter version {value:?} does not match expected {:?}",
                            self.expected.0
                        ));
                    }
                    Err(error) => self.diagnostics.push(format!(
                        "jmeterTestPlan at byte {position}: cannot decode JMeter version: {error}"
                    )),
                    _ => {}
                }
                return Ok(());
            }
        }
        self.diagnostics.push(format!(
            "jmeterTestPlan at byte {position}: missing JMeter version; expected {:?}",
            self.expected.0
        ));
        Ok(())
    }

    pub fn diagnostics(self) -> Vec<String> {
        if self.suppressed {
            Vec::new()
        } else {
            self.diagnostics
        }
    }
}

fn matches_version(expected: &str, actual: &str) -> bool {
    actual == expected
        || (!expected.split('.').any(str::is_empty)
            && !actual.split('.').any(str::is_empty)
            && actual
                .strip_prefix(expected)
                .and_then(|suffix| suffix.strip_prefix('.'))
                .is_some_and(|suffix| !suffix.is_empty()))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::super::{Lints, engine::parse_xml, suppressions::Suppressions};

    fn check(xml: &str) -> Vec<String> {
        parse_xml(
            Cursor::new(xml),
            Lints {
                jmeter_version: Some("5.6".parse().expect("version")),
                ..Lints::default()
            },
            &Suppressions::default(),
        )
        .expect("parse document")
    }

    #[test]
    fn reads_root_version_and_reports_uncheckable_values() {
        assert!(check(r#"<jmeterTestPlan jmeter="5.6.&#50;"/>"#).is_empty());
        for (xml, expected) in [
            (
                r#"<jmeterTestPlan version="1.2" properties="5.0"/>"#,
                "missing JMeter version",
            ),
            (r#"<jmeterTestPlan jmeter=""/>"#, "missing JMeter version"),
            (
                r#"<jmeterTestPlan jmeter="${version}"/>"#,
                "dynamic JMeter version",
            ),
            (
                r#"<jmeterTestPlan jmeter="&unknown;"/>"#,
                "cannot decode JMeter version",
            ),
            (r#"<root jmeter="5.6.2"/>"#, "expected jmeterTestPlan root"),
            (r#"<jmeterTestPlan jmeter="5.60.2"/>"#, "does not match"),
            (r#"<jmeterTestPlan jmeter="5.6."/>"#, "does not match"),
        ] {
            let diagnostics = check(xml);
            assert!(
                diagnostics.iter().any(|message| message.contains(expected)),
                "{xml}: {diagnostics:?}"
            );
        }
    }
}
