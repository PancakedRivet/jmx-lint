use std::collections::{BTreeMap, BTreeSet};
use std::io;

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};

struct Frame {
    text: String,
    position: u64,
    element: Option<String>,
    tag: String,
    name: Option<String>,
    element_type: Option<String>,
    csv_names_seen: bool,
    scope: Option<String>,
    scope_variable: Option<String>,
    foreach_input: Option<String>,
    foreach_separator: bool,
    script_language: ScriptLanguage,
    scripts: Vec<(String, String)>,
    text_valid: bool,
}

#[derive(Default)]
enum ScriptLanguage {
    #[default]
    Default,
    Known(String),
    Invalid,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Namespace {
    #[default]
    Property,
    Variable,
}

impl Namespace {
    const fn object(self) -> &'static str {
        match self {
            Self::Property => "props",
            Self::Variable => "vars",
        }
    }

    const fn noun(self) -> &'static str {
        match self {
            Self::Property => "property",
            Self::Variable => "variable",
        }
    }

    fn write(self, method: &str) -> bool {
        match self {
            Self::Property => matches!(method, "set" | "setProperty"),
            Self::Variable => matches!(method, "put" | "putObject"),
        }
    }

    fn read(self, method: &str) -> bool {
        match self {
            Self::Property => matches!(
                method,
                "get" | "getProperty" | "getOrDefault" | "containsKey"
            ),
            Self::Variable => matches!(method, "get" | "getObject"),
        }
    }
}

#[derive(Default)]
pub struct Collector {
    stack: Vec<Frame>,
    version: XmlVersion,
    writes: BTreeMap<String, BTreeSet<String>>,
    reads: BTreeSet<String>,
    unknown: BTreeSet<String>,
    namespace: Namespace,
    extractors: BTreeSet<String>,
    foreach_prefixes: BTreeSet<(String, bool)>,
    suppressed: bool,
}

fn invalid(error: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

impl Collector {
    pub fn variables() -> Self {
        Self {
            namespace: Namespace::Variable,
            ..Self::default()
        }
    }

    pub fn event(&mut self, event: &Event<'_>, position: u64, suppressed: bool) -> io::Result<()> {
        self.suppressed = suppressed;
        let previous = suppressed.then(|| std::mem::take(&mut self.unknown));
        let result = self.process_event(event, position);
        if let Some(previous) = previous {
            self.unknown = previous;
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
                if let Some(frame) = self.stack.last_mut() {
                    frame.text.push_str(&text.xml_content(self.version));
                }
            }
            Event::CData(text) => {
                if let Some(frame) = self.stack.last_mut() {
                    frame.text.push_str(&text.xml_content(self.version));
                }
            }
            Event::GeneralRef(reference) => {
                if let Some(frame) = self.stack.last_mut() {
                    if let Some(character) = reference.resolve_char_ref().map_err(invalid)? {
                        frame.text.push(character);
                    } else {
                        let character = match reference.as_ref() {
                            "amp" => '&',
                            "lt" => '<',
                            "gt" => '>',
                            "apos" => '\'',
                            "quot" => '"',
                            name => {
                                self.unknown.insert(format!(
                                    "unsupported entity reference &{name}; in {} analysis at byte {position}",
                                    self.namespace.noun()
                                ));
                                frame.text_valid = false;
                                return Ok(());
                            }
                        };
                        frame.text.push(character);
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn start(&mut self, element: &BytesStart<'_>, position: u64) -> io::Result<()> {
        let mut testname = None;
        let mut name = None;
        let mut element_type = None;
        for attribute in element.attributes() {
            let attribute = attribute.map_err(invalid)?;
            let value = match attribute.normalized_value(self.version) {
                Ok(value) => value,
                Err(error) => {
                    self.unknown.insert(format!(
                        "cannot decode XML attribute {:?} in {} analysis at byte {position}: {error}",
                        attribute.key.as_ref(),
                        self.namespace.noun()
                    ));
                    if attribute.key.as_ref() == "name"
                        && let Some(parent) = self.stack.last_mut()
                    {
                        if parent.tag == "CSVDataSet" {
                            parent.csv_names_seen = true;
                        }
                        if parent
                            .tag
                            .rsplit('.')
                            .next()
                            .is_some_and(|tag| tag.starts_with("JSR223"))
                        {
                            parent.script_language = ScriptLanguage::Invalid;
                        }
                    }
                    continue;
                }
            };
            match attribute.key.as_ref() {
                "testname" => testname = Some(value.to_string()),
                "name" => name = Some(value.to_string()),
                "elementType" => element_type = Some(value.to_string()),
                _ => {}
            }
            self.functions(&value, &format!("at byte {position}"));
        }
        let testname =
            testname.or_else(|| self.stack.last().and_then(|frame| frame.element.clone()));
        self.stack.push(Frame {
            text: String::new(),
            position,
            element: testname,
            tag: element.name().as_ref().to_owned(),
            name,
            element_type,
            csv_names_seen: false,
            scope: None,
            scope_variable: None,
            foreach_input: None,
            foreach_separator: true,
            script_language: ScriptLanguage::default(),
            scripts: Vec::new(),
            text_valid: true,
        });
        Ok(())
    }

    fn end(&mut self) {
        if let Some(frame) = self.stack.pop() {
            let location = frame.element.as_deref().map_or_else(
                || format!("at byte {}", frame.position),
                |name| format!("in {name:?} at byte {}", frame.position),
            );
            if frame.text_valid {
                if self.namespace == Namespace::Variable {
                    self.variable_definition(&frame, &location);
                }
                self.functions(&frame.text, &location);
                let parent = self.stack.last_mut();
                if let Some(parent) = parent
                    && parent
                        .tag
                        .rsplit('.')
                        .next()
                        .is_some_and(|tag| tag.starts_with("JSR223"))
                    && frame.tag == "stringProp"
                {
                    match frame.name.as_deref() {
                        Some("scriptLanguage") => {
                            parent.script_language = ScriptLanguage::Known(frame.text.clone());
                        }
                        Some("script") => {
                            parent.scripts.push((frame.text.clone(), location.clone()));
                        }
                        _ => {}
                    }
                    if frame.name.as_deref() != Some("script") {
                        self.calls(&frame.text, &location, false);
                    }
                } else {
                    self.calls(&frame.text, &location, false);
                }
            } else if let Some(parent) = self.stack.last_mut() {
                if parent.tag == "CSVDataSet" && frame.name.as_deref() == Some("variableNames") {
                    parent.csv_names_seen = true;
                }
                if frame.name.as_deref() == Some("scriptLanguage") {
                    parent.script_language = ScriptLanguage::Invalid;
                }
            }
            let groovy = match &frame.script_language {
                ScriptLanguage::Default => true,
                ScriptLanguage::Known(language) => {
                    language.is_empty() || language.eq_ignore_ascii_case("groovy")
                }
                ScriptLanguage::Invalid => false,
            };
            for (script, location) in &frame.scripts {
                self.calls(script, location, groovy);
            }
        }
    }

    fn variable_definition(&mut self, frame: &Frame, location: &str) {
        if frame.tag == "CSVDataSet" && !frame.csv_names_seen {
            self.unknown.insert(format!(
                "CSV variable names require an external header {location}"
            ));
        }
        if frame.scope.as_deref() == Some("variable")
            && let Some(name) = &frame.scope_variable
        {
            self.variable_read(name, location);
        }
        if let Some(prefix) = &frame.foreach_input {
            if prefix.is_empty() || prefix.contains("${") {
                self.unknown
                    .insert(format!("dynamic or unsupported variable read {location}"));
            } else {
                self.foreach_prefixes
                    .insert((prefix.clone(), frame.foreach_separator));
            }
        }
        if frame.tag != "stringProp" && frame.tag != "boolProp" {
            return;
        }
        let Some(parent) = self.stack.last() else {
            return;
        };
        let parent_tag = parent.tag.as_str();
        let field = frame.name.as_deref().unwrap_or_default();
        if field == "Argument.name"
            && parent_tag == "elementProp"
            && parent.element_type.as_deref() == Some("Argument")
            && self.stack.iter().any(|item| {
                item.tag == "collectionProp" && item.name.as_deref() == Some("Arguments.arguments")
            })
            && self.stack.iter().any(|item| {
                item.tag == "Arguments"
                    || item.name.as_deref() == Some("TestPlan.user_defined_variables")
            })
        {
            self.variable_write(&frame.text, location, false);
            return;
        }
        match (parent_tag, field) {
            ("CSVDataSet", "variableNames") => {
                if let Some(parent) = self.stack.last_mut() {
                    parent.csv_names_seen = true;
                }
                if frame.text.trim().is_empty() {
                    self.unknown.insert(format!(
                        "CSV variable names require an external header {location}"
                    ));
                } else {
                    for name in frame
                        .text
                        .split(',')
                        .map(str::trim)
                        .filter(|name| !name.is_empty())
                    {
                        self.variable_write(name, location, false);
                    }
                }
            }
            ("JSONPostProcessor", "JSONPostProcessor.referenceNames") => {
                for name in frame.text.split(';').map(str::trim) {
                    self.variable_write(name, location, true);
                }
            }
            ("RegexExtractor", "RegexExtractor.refname")
            | ("BoundaryExtractor", "BoundaryExtractor.refname")
            | ("HtmlExtractor", "HtmlExtractor.refname")
            | ("XPathExtractor", "XPathExtractor.refname")
            | ("XPath2Extractor", "XPathExtractor2.refname")
            | ("JMESPathExtractor", "JMESExtractor.referenceName") => {
                self.variable_write(&frame.text, location, true);
            }
            ("ForeachController", "ForeachController.inputVal") => {
                if let Some(parent) = self.stack.last_mut() {
                    parent.foreach_input = Some(frame.text.clone());
                }
            }
            ("ForeachController", "ForeachController.useSeparator") => {
                if frame.text.contains("${") {
                    self.unknown
                        .insert(format!("dynamic or unsupported variable read {location}"));
                } else if let Some(parent) = self.stack.last_mut() {
                    parent.foreach_separator = frame.text.trim() != "false";
                }
            }
            (_, "Sample.scope") => {
                if let Some(parent) = self.stack.last_mut() {
                    parent.scope = Some(frame.text.clone());
                }
            }
            (_, "Scope.variable") => {
                if let Some(parent) = self.stack.last_mut() {
                    parent.scope_variable = Some(frame.text.clone());
                }
            }
            _ => {}
        }
    }

    fn variable_write(&mut self, name: &str, location: &str, extractor: bool) {
        if name.is_empty() || name.contains("${") {
            self.unknown
                .insert(format!("dynamic or unsupported variable write {location}"));
        } else {
            if !self.suppressed {
                self.writes
                    .entry(name.to_owned())
                    .or_default()
                    .insert(location.to_owned());
            }
            if extractor {
                self.extractors.insert(name.to_owned());
            }
        }
    }

    fn variable_read(&mut self, name: &str, location: &str) {
        if name.is_empty() || name.contains("${") {
            self.unknown
                .insert(format!("dynamic or unsupported variable read {location}"));
        } else {
            self.reads.insert(name.to_owned());
        }
    }

    fn variable_references(&mut self, text: &str, location: &str) {
        for (offset, _) in text.match_indices("${") {
            let Some(rest) = text.get(offset.saturating_add(2)..) else {
                continue;
            };
            let Some(end) = rest.find('}') else {
                self.unknown
                    .insert(format!("dynamic or unsupported variable read {location}"));
                continue;
            };
            let Some(name) = rest.get(..end) else {
                continue;
            };
            if let Some(argument) = name.strip_prefix("__V(") {
                let name = argument.split([',', ')']).next().unwrap_or_default();
                self.variable_read(name, location);
            } else if !(name.starts_with("__") && name.contains('(')) {
                self.variable_read(name, location);
            }
        }
    }

    fn functions(&mut self, text: &str, location: &str) {
        if self.namespace == Namespace::Variable {
            self.variable_references(text, location);
            return;
        }
        for prefix in ["${__P(", "${__property("] {
            for (offset, _) in text.match_indices(prefix) {
                if let Some(rest) = text.get(offset.saturating_add(prefix.len())..) {
                    let mut name = String::new();
                    let mut escaped = false;
                    let mut complete = false;
                    for character in rest.chars() {
                        if escaped {
                            name.push(character);
                            escaped = false;
                        } else if character == '\\' {
                            escaped = true;
                        } else if character == ',' || character == ')' {
                            complete = true;
                            break;
                        } else {
                            name.push(character);
                        }
                    }
                    if complete && !name.is_empty() && !name.contains("${") {
                        self.reads.insert(name);
                    } else {
                        self.unknown.insert(format!(
                            "dynamic or invalid JMeter property read {location}"
                        ));
                    }
                }
            }
        }
    }

    fn calls(&mut self, text: &str, location: &str, resolve_locals: bool) {
        self.scan_calls(text, location, resolve_locals);
        // JMeter expands functions even when they occur inside a script string.
        for prefix in ["${__groovy(", "${__BeanShell("] {
            for (offset, _) in text.match_indices(prefix) {
                if let Some(expression) = text.get(offset.saturating_add(prefix.len())..) {
                    self.scan_calls(expression, location, false);
                }
            }
        }
    }

    fn scan_calls(&mut self, text: &str, location: &str, resolve_locals: bool) {
        let tokens = tokenize(text, resolve_locals);
        let locals = if resolve_locals {
            local_constants(&tokens)
        } else {
            vec![None; tokens.len()]
        };
        let mut compact = Vec::new();
        let mut constants = Vec::new();
        for (token, value) in tokens.into_iter().zip(locals) {
            if token != Token::Symbol('\n') {
                compact.push(token);
                constants.push(value);
            }
        }
        self.scan_methods(&compact, &constants, location);
        self.scan_groovy_calls(&compact, &constants, location);
        self.scan_accesses(&compact, &constants, location);
    }

    fn scan_methods(&mut self, tokens: &[Token], constants: &[Option<String>], location: &str) {
        for (index, window) in tokens.windows(5).enumerate() {
            let [
                Token::Word(object),
                Token::Symbol('.'),
                Token::Word(method),
                Token::Symbol('('),
                argument,
            ] = window
            else {
                continue;
            };
            if object != self.namespace.object()
                || index
                    .checked_sub(1)
                    .and_then(|previous| tokens.get(previous))
                    == Some(&Token::Symbol('.'))
            {
                continue;
            }
            let write = self.namespace.write(method);
            let read = self.namespace.read(method);
            if !write && !read {
                continue;
            }
            let delimiter = tokens.get(index.saturating_add(5));
            let literal = match argument {
                Token::Quoted(value, false)
                    if matches!(delimiter, Some(Token::Symbol(',' | ')'))) =>
                {
                    Some(value)
                }
                Token::Word(_) if matches!(delimiter, Some(Token::Symbol(',' | ')'))) => constants
                    .get(index.saturating_add(4))
                    .and_then(Option::as_ref),
                _ => None,
            };
            if let Some(name) = literal {
                if write && !self.suppressed {
                    self.writes
                        .entry(name.clone())
                        .or_default()
                        .insert(location.to_owned());
                } else if read {
                    self.reads.insert(name.clone());
                }
            } else {
                let action = if write { "write" } else { "read" };
                self.unknown.insert(format!(
                    "dynamic or unsupported {} {action} {location}",
                    self.namespace.noun()
                ));
            }
        }
    }

    fn scan_groovy_calls(
        &mut self,
        tokens: &[Token],
        constants: &[Option<String>],
        location: &str,
    ) {
        for (index, window) in tokens.windows(4).enumerate() {
            let [
                Token::Word(object),
                Token::Symbol('.'),
                Token::Word(method),
                argument,
            ] = window
            else {
                continue;
            };
            if object != self.namespace.object()
                || index
                    .checked_sub(1)
                    .and_then(|previous| tokens.get(previous))
                    == Some(&Token::Symbol('.'))
                || matches!(argument, Token::Symbol(_))
            {
                continue;
            }
            let write = self.namespace.write(method);
            let read = self.namespace.read(method);
            if !write && !read {
                continue;
            }
            let delimiter = tokens.get(index.saturating_add(4));
            let complete = if write {
                delimiter == Some(&Token::Symbol(','))
            } else {
                !matches!(
                    delimiter,
                    Some(Token::Symbol('+' | '.' | '[' | '?' | '*' | '/'))
                )
            };
            let literal = match argument {
                Token::Quoted(name, false) if complete => Some(name),
                Token::Word(_) if complete => constants
                    .get(index.saturating_add(3))
                    .and_then(Option::as_ref),
                _ => None,
            };
            if let Some(name) = literal {
                if write && !self.suppressed {
                    self.writes
                        .entry(name.clone())
                        .or_default()
                        .insert(location.to_owned());
                } else if read {
                    self.reads.insert(name.clone());
                }
            } else {
                let action = if write { "write" } else { "read" };
                self.unknown.insert(format!(
                    "dynamic or unsupported {} {action} {location}",
                    self.namespace.noun()
                ));
            }
        }
    }

    fn scan_accesses(&mut self, tokens: &[Token], constants: &[Option<String>], location: &str) {
        if self.namespace == Namespace::Variable {
            return;
        }
        for (index, window) in tokens.windows(3).enumerate() {
            let [Token::Word(object), separator, key] = window else {
                continue;
            };
            if object != "props"
                || index
                    .checked_sub(1)
                    .and_then(|previous| tokens.get(previous))
                    == Some(&Token::Symbol('.'))
            {
                continue;
            }
            match (separator, key) {
                (Token::Symbol('['), _) => {
                    let Some(rest) = tokens.get(index.saturating_add(2)..) else {
                        continue;
                    };
                    let Some(end) = rest.iter().position(|token| *token == Token::Symbol(']'))
                    else {
                        self.unknown
                            .insert(format!("dynamic or unsupported property read {location}"));
                        continue;
                    };
                    if is_assignment(rest, end.saturating_add(1)) {
                        continue;
                    }
                    let name = match (end, rest.first()) {
                        (1, Some(Token::Quoted(name, false))) => Some(name),
                        (1, Some(Token::Word(_))) => constants
                            .get(index.saturating_add(2))
                            .and_then(Option::as_ref),
                        _ => None,
                    };
                    if let Some(name) = name {
                        self.reads.insert(name.clone());
                    } else {
                        self.unknown
                            .insert(format!("dynamic or unsupported property read {location}"));
                    }
                }
                (Token::Symbol('.'), Token::Word(name))
                    if tokens.get(index.saturating_add(3)) != Some(&Token::Symbol('('))
                        && !is_assignment(tokens, index.saturating_add(3))
                        && !matches!(
                            name.as_str(),
                            "set"
                                | "setProperty"
                                | "get"
                                | "getProperty"
                                | "getOrDefault"
                                | "containsKey"
                        ) =>
                {
                    self.reads.insert(name.clone());
                }
                (Token::Symbol('.'), Token::Quoted(name, false))
                    if !is_assignment(tokens, index.saturating_add(3)) =>
                {
                    self.reads.insert(name.clone());
                }
                (Token::Symbol('.'), Token::Quoted(_, true))
                    if !is_assignment(tokens, index.saturating_add(3)) =>
                {
                    self.unknown
                        .insert(format!("dynamic or unsupported property read {location}"));
                }
                _ => {}
            }
        }
    }

    pub fn diagnostics(&self) -> Vec<String> {
        let mut diagnostics: Vec<_> = self.unknown.iter().cloned().collect();
        for (name, locations) in &self.writes {
            if !(self.reads.contains(name)
                || self.extractors.contains(name)
                    && (self.reads.iter().any(|read| derived_variable(name, read))
                        || self
                            .foreach_prefixes
                            .iter()
                            .any(|(prefix, _)| prefix == name))
                || self.foreach_prefixes.iter().any(|(prefix, separator)| {
                    let prefix = if *separator {
                        format!("{prefix}_")
                    } else {
                        prefix.clone()
                    };
                    name.strip_prefix(&prefix).is_some_and(is_digits)
                }))
            {
                diagnostics.push(format!(
                    "{} {name:?} has no identifiable read; set {}",
                    self.namespace.noun(),
                    locations.iter().cloned().collect::<Vec<_>>().join(", ")
                ));
            }
        }
        diagnostics
    }
}

#[derive(PartialEq, Eq)]
enum Token {
    Word(String),
    Quoted(String, bool),
    Symbol(char),
}

fn derived_variable(base: &str, name: &str) -> bool {
    let Some(suffix) = name
        .strip_prefix(base)
        .and_then(|suffix| suffix.strip_prefix('_'))
    else {
        return false;
    };
    if matches!(suffix, "matchNr" | "ALL") {
        return true;
    }
    if is_digits(suffix) || suffix.strip_prefix('g').is_some_and(is_digits) {
        return true;
    }
    suffix
        .split_once("_g")
        .is_some_and(|(index, group)| is_digits(index) && is_digits(group))
}

fn is_digits(part: &str) -> bool {
    !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_assignment(tokens: &[Token], index: usize) -> bool {
    tokens.get(index) == Some(&Token::Symbol('='))
        && tokens.get(index.saturating_add(1)) != Some(&Token::Symbol('='))
}

fn tokenize(text: &str, preserve_lines: bool) -> Vec<Token> {
    let mut chars = text.chars().peekable();
    let mut tokens = Vec::new();
    while let Some(character) = chars.next() {
        match character {
            c if c.is_whitespace() => {
                if preserve_lines && matches!(c, '\n' | '\r') {
                    tokens.push(Token::Symbol('\n'));
                }
            }
            '/' if chars.peek() == Some(&'/') => {
                for next in chars.by_ref() {
                    if next == '\n' {
                        if preserve_lines {
                            tokens.push(Token::Symbol('\n'));
                        }
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut star = false;
                for next in chars.by_ref() {
                    if star && next == '/' {
                        break;
                    }
                    if preserve_lines && matches!(next, '\n' | '\r') {
                        tokens.push(Token::Symbol('\n'));
                    }
                    star = next == '*';
                }
            }
            '\'' | '"' => {
                let triple = chars.clone().take(2).eq([character, character]);
                if triple {
                    chars.next();
                    chars.next();
                }
                let mut value = String::new();
                let mut dynamic = false;
                let mut closed = false;
                while let Some(next) = chars.next() {
                    if next == character {
                        if !triple {
                            closed = true;
                            break;
                        }
                        if chars.clone().take(2).eq([character, character]) {
                            chars.next();
                            chars.next();
                            closed = true;
                            break;
                        }
                        value.push(next);
                        continue;
                    }
                    if next == '\\' {
                        match chars.next() {
                            Some('\\') => value.push('\\'),
                            Some('\'') => value.push('\''),
                            Some('"') => value.push('"'),
                            Some('n') => value.push('\n'),
                            Some('r') => value.push('\r'),
                            Some('t') => value.push('\t'),
                            Some(_) | None => dynamic = true,
                        }
                    } else {
                        if next == '$' && character == '"' {
                            dynamic = true;
                        }
                        value.push(next);
                    }
                }
                dynamic |= !closed || value.contains("${");
                tokens.push(Token::Quoted(value, dynamic));
            }
            c if c.is_alphabetic() || c == '_' || c == '$' => {
                let mut word = String::from(c);
                while let Some(&next) = chars.peek() {
                    if next.is_alphanumeric() || next == '_' || next == '$' {
                        word.push(next);
                        chars.next();
                    } else {
                        break;
                    }
                }
                tokens.push(Token::Word(word));
            }
            c => tokens.push(Token::Symbol(c)),
        }
    }
    tokens
}

fn local_constants(tokens: &[Token]) -> Vec<Option<String>> {
    let mut resolved = vec![None; tokens.len()];
    let control_flow = tokens.iter().any(|token| match token {
        Token::Symbol('{' | '}' | '?') => true,
        Token::Word(word) => matches!(
            word.as_str(),
            "if" | "else"
                | "for"
                | "while"
                | "do"
                | "switch"
                | "case"
                | "try"
                | "catch"
                | "finally"
                | "return"
                | "break"
                | "continue"
                | "throw"
                | "binding"
                | "evaluate"
        ),
        _ => false,
    });
    let destructuring = tokens.iter().enumerate().any(|(index, token)| {
        if !matches!(token, Token::Symbol(')' | ']')) {
            return false;
        }
        let mut next = tokens
            .iter()
            .skip(index.saturating_add(1))
            .filter(|token| **token != Token::Symbol('\n'));
        matches!(
            (next.next(), next.next()),
            (Some(Token::Symbol('=')), Some(token))
                if *token != Token::Symbol('=') && *token != Token::Symbol('~')
        )
    });
    if control_flow || destructuring {
        return resolved;
    }

    let mut locals: BTreeMap<String, String> = BTreeMap::new();
    let mut declared = BTreeSet::new();
    for (index, token) in tokens.iter().enumerate() {
        let Token::Word(name) = token else {
            continue;
        };
        let previous = index.checked_sub(1).and_then(|i| tokens.get(i));
        if previous == Some(&Token::Symbol('.')) {
            continue;
        }
        let declaration =
            matches!(previous, Some(Token::Word(kind)) if kind == "def" || kind == "String");
        let next = tokens.get(index.saturating_add(1));
        let after = tokens.get(index.saturating_add(2));
        let assignment =
            next == Some(&Token::Symbol('=')) && !matches!(after, Some(Token::Symbol('=' | '~')));
        let mutation = matches!(
            (next, after),
            (
                Some(Token::Symbol('+' | '-' | '*' | '/' | '%' | '&' | '|' | '^')),
                Some(Token::Symbol('='))
            ) | (Some(Token::Symbol('+')), Some(Token::Symbol('+')))
                | (Some(Token::Symbol('-')), Some(Token::Symbol('-')))
        ) || matches!(
            (index.checked_sub(2).and_then(|i| tokens.get(i)), previous),
            (Some(Token::Symbol('+')), Some(Token::Symbol('+')))
                | (Some(Token::Symbol('-')), Some(Token::Symbol('-')))
        ) || compound_mutation(tokens, index);
        let across_lines_assignment = next == Some(&Token::Symbol('\n'))
            && tokens
                .iter()
                .skip(index.saturating_add(2))
                .find(|token| **token != Token::Symbol('\n'))
                == Some(&Token::Symbol('='));
        if declaration {
            let first_declaration = declared.insert(name.clone());
            locals.remove(name);
            if first_declaration && assignment && initializer_ends(tokens, index.saturating_add(2))
            {
                let value = match after {
                    Some(Token::Quoted(value, false)) => Some(value.clone()),
                    Some(Token::Word(other)) => locals.get(other).cloned(),
                    _ => None,
                };
                if let Some(value) = value {
                    locals.insert(name.clone(), value);
                }
            }
        } else if assignment || mutation || across_lines_assignment {
            locals.remove(name);
        }
        if let Some(slot) = resolved.get_mut(index) {
            *slot = locals.get(name).cloned();
        }
    }
    resolved
}

fn compound_mutation(tokens: &[Token], index: usize) -> bool {
    let Some(Token::Symbol(operator @ ('<' | '>' | '*'))) = tokens.get(index.saturating_add(1))
    else {
        return false;
    };
    if tokens.get(index.saturating_add(2)) != Some(&Token::Symbol(*operator)) {
        return false;
    }
    tokens
        .iter()
        .skip(index.saturating_add(3))
        .find(|token| **token != Token::Symbol(*operator))
        == Some(&Token::Symbol('='))
}

fn initializer_ends(tokens: &[Token], value_index: usize) -> bool {
    match tokens.get(value_index.saturating_add(1)) {
        None | Some(Token::Symbol(';')) => true,
        Some(Token::Symbol('\n')) => {
            let next = tokens
                .iter()
                .skip(value_index.saturating_add(2))
                .find(|token| **token != Token::Symbol('\n'));
            match next {
                Some(Token::Symbol(
                    '.' | '+' | '-' | '*' | '/' | '%' | '?' | '[' | '(' | '&' | '|' | '=',
                )) => false,
                Some(Token::Word(word)) if matches!(word.as_str(), "as" | "instanceof" | "in") => {
                    false
                }
                _ => true,
            }
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::Collector;

    #[test]
    fn recognizes_groovy_property_reads_and_ignores_assignments() {
        let mut collector = Collector::default();
        collector.calls(
            r"
                props.set('bracket', 1)
                props.set('field', 1)
                props.set('written', 1)
                props['bracket'] == 1
                props.field == 1
                props['written'] = 2
            ",
            "at byte 0",
            false,
        );
        let diagnostics = collector.diagnostics();
        assert_eq!(diagnostics.len(), 1);
        assert!(diagnostics[0].contains("\"written\""));
    }

    #[test]
    fn ignores_comments_and_strings_and_reports_dynamic_names() {
        let mut collector = Collector::default();
        collector.calls(
            r#"
                props.set('unused', 1)
                // props.get('unused')
                /* props.set('commented', 1) */
                def example = """props.get('unused')"""
                props.set(variable, 1)
                props.get("${variable}")
                props[other]
            "#,
            "at byte 0",
            false,
        );
        let diagnostics = collector.diagnostics();
        assert!(
            diagnostics
                .iter()
                .any(|message| message.contains("\"unused\""))
        );
        assert!(
            diagnostics
                .iter()
                .any(|message| message.contains("property write"))
        );
        assert!(
            diagnostics
                .iter()
                .any(|message| message.contains("property read"))
        );
        assert!(
            !diagnostics
                .iter()
                .any(|message| message.contains("commented"))
        );
    }

    #[test]
    fn recognizes_jmeter_functions_and_reports_dynamic_names() {
        let mut collector = Collector::default();
        collector.calls(
            "props.set('alpha', 1); props.set('beta', 1)",
            "at byte 0",
            false,
        );
        collector.functions(
            "${__P(alpha,default)} ${__property(beta,,)} ${__P(${key},)}",
            "at byte 1",
        );
        let diagnostics = collector.diagnostics();
        assert_eq!(diagnostics.len(), 1);
        assert!(diagnostics[0].contains("dynamic or invalid JMeter property read"));
    }

    #[test]
    fn recognizes_groovy_calls_without_parentheses() {
        let mut collector = Collector::default();
        collector.calls(
            "props.set 'read', 1\nprops.get 'read'\nprops.set name, 1\nprops.get key",
            "at byte 0",
            false,
        );
        let diagnostics = collector.diagnostics();
        assert_eq!(diagnostics.len(), 2);
        assert!(
            diagnostics
                .iter()
                .any(|message| message.contains("property write"))
        );
        assert!(
            diagnostics
                .iter()
                .any(|message| message.contains("property read"))
        );
    }

    #[test]
    fn variable_references_and_dynamic_access_are_separate_from_properties() {
        let mut collector = Collector::variables();
        collector.calls(
            "vars.put('direct', 1); vars.putObject('indirect', 1); vars.put(name, 1); props.get('missing')",
            "at byte 0",
            false,
        );
        collector.functions(
            "${direct} ${__V(indirect)} ${__P(external,)} ${__V(${dynamic})}",
            "at byte 1",
        );
        let diagnostics = collector.diagnostics();
        assert_eq!(diagnostics.len(), 2);
        assert!(
            diagnostics
                .iter()
                .any(|message| message.contains("variable write"))
        );
        assert!(
            diagnostics
                .iter()
                .any(|message| message.contains("variable read"))
        );
    }

    #[test]
    fn resolves_locals_and_invalidates_reassigned_names() {
        let mut variables = Collector::variables();
        variables.calls(
            r"
                vars.put('first', 1)
                def name = 'first'
                def alias = name
                vars.get(alias)
                name = runtimeName
                vars.get(name)
                vars.get(alias)
            ",
            "at byte 0",
            true,
        );
        assert!(variables.reads.contains("first"));
        assert!(
            variables
                .diagnostics()
                .iter()
                .any(|message| message.contains("variable read"))
        );
        assert!(
            !variables
                .diagnostics()
                .iter()
                .any(|message| message.contains("variable \"first\""))
        );

        let mut properties = Collector::default();
        properties.calls(
            "def name = 'first'; props.set(name, 1); props[name]; ++name; props.get(name)",
            "at byte 0",
            true,
        );
        assert!(properties.writes.contains_key("first"));
        assert!(properties.reads.contains("first"));
        assert!(
            properties
                .diagnostics()
                .iter()
                .any(|message| message.contains("property read"))
        );

        let mut properties = Collector::default();
        properties.calls(
            "String key = 'named'\nprops.set key, 'value'\nprops.get key",
            "at byte 0",
            true,
        );
        assert!(properties.diagnostics().is_empty());
        assert!(properties.writes.contains_key("named"));
    }

    #[test]
    fn does_not_guess_complex_or_conditional_local_values() {
        for script in [
            "def name = 'first' + suffix\nvars.get(name)",
            "def name = 'first'\n+ suffix\nvars.get(name)",
            "def name = 'first'; if (flag) name = 'second'; vars.get(name)",
            "def name = 'first'; (name, other) = pair; vars.get(name)",
            "def name = 'first'; (name, other)\n= pair; vars.get(name)",
            "def name = 'first'; name += suffix; vars.get(name)",
            "def name = 'first'; name <<= suffix; vars.get(name)",
            "def name = 'first'; name **= suffix; vars.get(name)",
            "def name = 'first'; name\n= suffix; vars.get(name)",
            "def name = 'first'; ++name; vars.get(name)",
            "vars.get(name); def name = 'first'",
        ] {
            let mut collector = Collector::variables();
            collector.calls(script, "at byte 0", true);
            assert!(collector.reads.is_empty(), "unexpectedly resolved {script}");
            assert!(
                collector
                    .diagnostics()
                    .iter()
                    .any(|message| message.contains("variable read"))
            );
        }
    }
}
