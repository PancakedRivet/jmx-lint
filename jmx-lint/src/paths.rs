use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use glob::{MatchOptions, Pattern};
use walkdir::WalkDir;

#[derive(Default)]
pub struct Discovery {
    pub files: Vec<PathBuf>,
    pub errors: Vec<String>,
}

impl Discovery {
    pub fn from_inputs(inputs: &[PathBuf]) -> Self {
        let mut result = Self::default();
        let mut seen = HashSet::new();
        for input in inputs {
            let path = input.to_str().map_or_else(
                || input.clone(),
                |value| PathBuf::from(value.replace('\\', "/")),
            );
            let mut candidates = Vec::new();
            if path.is_dir() {
                result.walk(&path, None, &mut candidates);
            } else if let Some(value) = path.to_str()
                && value.contains(['*', '?', '['])
                && !path.exists()
            {
                result.pattern(&path, &mut candidates);
            } else {
                candidates.push(path);
            }
            for candidate in candidates {
                if candidate.extension() != Some(OsStr::new("jmx")) {
                    result.errors.push(format!(
                        "{}: file must have a .jmx extension",
                        candidate.display()
                    ));
                    continue;
                }
                let identity = match fs::canonicalize(&candidate) {
                    Ok(path) => path,
                    Err(error) => {
                        if error.kind() != io::ErrorKind::NotFound {
                            result.errors.push(format!(
                                "{}: cannot resolve path: {error}",
                                candidate.display()
                            ));
                        }
                        candidate.clone()
                    }
                };
                if seen.insert(identity) {
                    result.files.push(candidate);
                }
            }
        }
        result
    }

    fn pattern(&mut self, input: &Path, candidates: &mut Vec<PathBuf>) {
        let mut root = PathBuf::new();
        let mut parts = Vec::new();
        let mut wildcard = false;
        for component in input.components() {
            let value = component.as_os_str();
            wildcard |= value
                .to_str()
                .is_some_and(|value| value.contains(['*', '?', '[']));
            if wildcard {
                let Some(value) = value.to_str() else {
                    self.errors.push(format!(
                        "{}: wildcard path is not valid UTF-8",
                        input.display()
                    ));
                    return;
                };
                parts.push(value.to_owned());
            } else {
                root.push(value);
            }
        }
        if root.as_os_str().is_empty() {
            root.push(".");
        }
        if parts.last().is_some_and(|part| part != "**")
            && parts.iter().rev().nth(1).is_none_or(|part| part != "**")
        {
            parts.insert(parts.len().saturating_sub(1), "**".to_owned());
        }
        let pattern = match Pattern::new(&parts.join("/")) {
            Ok(pattern) => pattern,
            Err(error) => {
                self.errors.push(format!("{}: {error}", input.display()));
                return;
            }
        };
        let before = candidates.len();
        self.walk(&root, Some(&pattern), candidates);
        if candidates.len() == before {
            self.errors
                .push(format!("{}: no matching files", input.display()));
        }
    }

    fn walk(&mut self, root: &Path, pattern: Option<&Pattern>, candidates: &mut Vec<PathBuf>) {
        let options = MatchOptions {
            require_literal_separator: true,
            ..MatchOptions::new()
        };
        for entry in WalkDir::new(root).sort_by_file_name() {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    self.errors.push(error.to_string());
                    continue;
                }
            };
            let is_file = if entry.file_type().is_symlink() {
                match fs::metadata(entry.path()) {
                    Ok(metadata) => metadata.is_file(),
                    Err(error) => {
                        self.errors
                            .push(format!("{}: {error}", entry.path().display()));
                        continue;
                    }
                }
            } else {
                entry.file_type().is_file()
            };
            if !is_file {
                continue;
            }
            let matches = if let Some(pattern) = pattern {
                match entry.path().strip_prefix(root) {
                    Ok(relative) if relative.to_str().is_some() => {
                        pattern.matches_path_with(relative, options)
                    }
                    Ok(_) => {
                        self.errors.push(format!(
                            "{}: cannot match a non-UTF-8 path against a wildcard",
                            entry.path().display()
                        ));
                        false
                    }
                    Err(error) => {
                        self.errors.push(error.to_string());
                        false
                    }
                }
            } else {
                entry.path().extension() == Some(OsStr::new("jmx"))
            };
            if matches {
                candidates.push(entry.into_path());
            }
        }
        if pattern.is_none() && candidates.is_empty() {
            self.errors
                .push(format!("{}: no matching JMX files", root.display()));
        }
    }
}
