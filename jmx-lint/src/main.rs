use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use quick_xml::events::Event;
use quick_xml::reader::Reader;

#[derive(Parser)]
#[command(version, about = "Parse an XML file in preparation for linting")]
struct Args {
    #[arg(value_name = "XML_FILE")]
    file: PathBuf,
}

fn parse_xml(input: impl BufRead) -> io::Result<()> {
    let mut reader = Reader::from_reader(input);
    reader.config_mut().check_comments = true;
    let mut buffer = Vec::new();
    let mut open_elements = Vec::new();
    let mut has_root = false;

    loop {
        let event = reader.read_event_into(&mut buffer).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("XML error at byte {}: {error}", reader.error_position()),
            )
        })?;

        match event {
            Event::Start(ref element) | Event::Empty(ref element) => {
                if open_elements.is_empty() {
                    if has_root {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "XML has more than one root element",
                        ));
                    }
                    has_root = true;
                }
                for attribute in element.attributes() {
                    attribute.map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
                }
                if matches!(event, Event::Start(_)) {
                    open_elements.push(());
                }
            }
            Event::End(_) => {
                open_elements.pop();
            }
            Event::Text(ref text)
                if open_elements.is_empty()
                    && !text.bytes().all(|byte| byte.is_ascii_whitespace()) =>
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "XML contains text outside the root element",
                ));
            }
            Event::CData(_) | Event::GeneralRef(_) if open_elements.is_empty() => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "XML contains content outside the root element",
                ));
            }
            Event::Eof => {
                if !open_elements.is_empty() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "XML has unclosed elements",
                    ));
                }
                if !has_root {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "XML has no root element",
                    ));
                }
                return Ok(());
            }
            _ => {}
        }
        buffer.clear();
    }
}

fn main() -> ExitCode {
    let args = Args::parse();
    let result = File::open(&args.file).and_then(|file| parse_xml(BufReader::new(file)));
    if let Err(error) = result {
        eprintln!("jmx-lint: {}: {error}", args.file.display());
        return ExitCode::FAILURE;
    }
    println!("Parsed {}", args.file.display());
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::parse_xml;
    use std::io::Cursor;

    #[test]
    fn parses_nested_and_empty_elements() {
        assert!(
            parse_xml(Cursor::new(
                r#"<?xml version="1.0"?><root><item id="1"/><item>text</item></root>"#
            ))
            .is_ok()
        );
    }

    #[test]
    fn rejects_invalid_document_structure() {
        for xml in [
            "",
            "<root>",
            "<root></wrong>",
            "<root/><other/>",
            "text<root/>",
            "<root/>text",
            "<root attr/>",
        ] {
            assert!(parse_xml(Cursor::new(xml)).is_err(), "accepted {xml:?}");
        }
    }
}
