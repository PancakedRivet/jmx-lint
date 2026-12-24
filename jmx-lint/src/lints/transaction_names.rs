use std::io;

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};

enum Context {
    Root,
    Tree,
    Other,
}

#[derive(Default)]
pub struct Collector {
    version: XmlVersion,
    diagnostics: Vec<String>,
    stack: Vec<Context>,
}

fn invalid(error: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

fn is_transaction_controller(class: &str) -> bool {
    class.rsplit('.').next() == Some("TransactionController")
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
                if matches!(self.stack.last(), Some(Context::Tree)) && !tree && !suppressed {
                    self.check(element, position)?;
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
                    && element.name().as_ref() != "hashTree"
                    && !suppressed =>
            {
                self.check(element, position)?;
            }
            Event::End(_) => {
                self.stack.pop();
            }
            _ => {}
        }
        Ok(())
    }

    #[expect(
        clippy::case_sensitive_file_extension_comparisons,
        reason = "This checks a case-sensitive label suffix, not a file extension"
    )]
    fn check(&mut self, element: &BytesStart<'_>, position: u64) -> io::Result<()> {
        let tag = element.name().as_ref().to_owned();
        let mut is_transaction = is_transaction_controller(&tag);
        let mut name = None;
        let mut name_error = None;
        for attribute in element.attributes() {
            let attribute = attribute.map_err(invalid)?;
            match attribute.key.as_ref() {
                "testclass" => match attribute.normalized_value(self.version) {
                    Ok(value) => is_transaction |= is_transaction_controller(&value),
                    Err(error) => self.diagnostics.push(format!(
                        "cannot determine transaction controller type at byte {position}: {error}"
                    )),
                },
                "testname" => match attribute.normalized_value(self.version) {
                    Ok(value) => name = Some(value.into_owned()),
                    Err(error) => name_error = Some(error.to_string()),
                },
                _ => {}
            }
        }
        if !is_transaction {
            return Ok(());
        }
        if let Some(error) = name_error {
            self.diagnostics.push(format!(
                "transaction controller at byte {position}: cannot decode label: {error}"
            ));
        } else if let Some(name) = name {
            if !name.ends_with(".txn") {
                self.diagnostics.push(format!(
                    "transaction controller {name:?} at byte {position}: label must end in \".txn\""
                ));
            }
        } else {
            self.diagnostics.push(format!(
                "transaction controller at byte {position}: missing label; label must end in \".txn\""
            ));
        }
        Ok(())
    }

    pub fn diagnostics(self) -> Vec<String> {
        self.diagnostics
    }
}
