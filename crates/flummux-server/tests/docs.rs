//! The config examples in `docs/*.md` must stay valid: every `toml` block
//! parses and resolves, and every `toml-invalid` block is refused. The kinds
//! table in `docs/configuration.md` must name every command kind.
#![cfg(test)]

use std::fs;
use std::path::{Path, PathBuf};

use flummux_server::{CommandKind, ServerConfig};

/// A fenced code block taken from a markdown file.
struct Block {
    file: PathBuf,
    line: usize,
    info: String,
    text: String,
}

impl Block {
    fn at(&self) -> String {
        format!("{}:{}", self.file.display(), self.line)
    }
}

/// Every fenced block in `text`, with the line its opening fence is on.
fn fenced_blocks(file: &Path, text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut open: Option<Block> = None;
    for (index, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        match (&mut open, trimmed.strip_prefix("```")) {
            (None, Some(info)) => {
                open = Some(Block {
                    file: file.to_path_buf(),
                    line: index + 1,
                    info: info.trim().to_string(),
                    text: String::new(),
                });
            }
            (Some(_), Some(rest)) if rest.trim().is_empty() => {
                blocks.extend(open.take());
            }
            (Some(block), _) => {
                block.text.push_str(line);
                block.text.push('\n');
            }
            (None, None) => {}
        }
    }
    if let Some(block) = open {
        panic!("{}: the fence is never closed", block.at());
    }
    blocks
}

fn doc_blocks() -> Vec<Block> {
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs");
    let mut files: Vec<PathBuf> = fs::read_dir(&docs)
        .expect("docs directory")
        .map(|entry| entry.expect("docs entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .collect();
    files.sort();
    files
        .iter()
        .flat_map(|file| {
            let text = fs::read_to_string(file).expect("readable markdown file");
            fenced_blocks(file, &text)
        })
        .collect()
}

/// Parses and resolves `text` as the server does, with `$SHELL` set.
fn load(text: &str) -> Result<ServerConfig, String> {
    let config = flummux_config::parse(text).map_err(|e| e.to_string())?;
    ServerConfig::resolve(&config, Some("/bin/sh")).map_err(|e| e.to_string())
}

#[test]
fn toml_examples_in_the_docs_are_valid() {
    let blocks: Vec<Block> = doc_blocks()
        .into_iter()
        .filter(|block| block.info == "toml")
        .collect();
    assert!(!blocks.is_empty(), "no `toml` blocks found in docs/*.md");
    for block in &blocks {
        if let Err(error) = load(&block.text) {
            panic!("{}: the example is invalid: {error}", block.at());
        }
    }
}

#[test]
fn toml_invalid_examples_in_the_docs_are_refused() {
    let blocks: Vec<Block> = doc_blocks()
        .into_iter()
        .filter(|block| block.info == "toml-invalid")
        .collect();
    assert!(
        !blocks.is_empty(),
        "no `toml-invalid` blocks found in docs/*.md"
    );
    for block in &blocks {
        assert!(
            load(&block.text).is_err(),
            "{}: the example should be refused but loads",
            block.at()
        );
    }
}

#[test]
fn the_extractor_reads_fences() {
    let text = "```toml\na = 1\n```\n  ```\nskip\n  ```\n```toml-invalid\nb\n```\n";
    let blocks = fenced_blocks(Path::new("x.md"), text);
    let seen: Vec<(&str, usize, &str)> = blocks
        .iter()
        .map(|b| (b.info.as_str(), b.line, b.text.as_str()))
        .collect();
    assert_eq!(
        seen,
        [
            ("toml", 1, "a = 1\n"),
            ("", 4, "skip\n"),
            ("toml-invalid", 7, "b\n"),
        ]
    );
}

/// The first cell of every body row of the table under `### Kinds and their
/// defaults`, without its backticks.
fn kinds_table_first_cells(text: &str) -> Vec<String> {
    text.lines()
        .skip_while(|line| *line != "### Kinds and their defaults")
        .skip(1)
        .skip_while(|line| !line.starts_with('|'))
        .take_while(|line| line.starts_with('|'))
        .skip(2)
        .map(|row| {
            let cell = row.trim_start_matches('|').split('|').next().unwrap_or("");
            cell.trim().trim_matches('`').to_string()
        })
        .collect()
}

#[test]
fn kinds_table_names_every_kind() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/configuration.md");
    let text = fs::read_to_string(path).expect("docs/configuration.md");
    let expected: Vec<String> = CommandKind::ALL.iter().map(ToString::to_string).collect();
    assert_eq!(kinds_table_first_cells(&text), expected);
}
