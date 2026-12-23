//! The config examples in `docs/*.md` must stay valid: every `toml` block
//! parses and resolves, and every `toml-invalid` block is refused. The kinds
//! table in `docs/configuration.md` must name every command kind. The MCP
//! guide's tool tables name real kinds and its defaults example is the
//! defaults.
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

/// The path of `docs/<name>`.
fn doc_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs")
        .join(name)
}

/// The path of the guide to running flummux as an MCP server.
fn guide_path() -> PathBuf {
    doc_path("mcp.md")
}

/// The text of the guide to running flummux as an MCP server.
fn guide_text() -> String {
    fs::read_to_string(guide_path()).expect("docs/mcp.md")
}

/// The cells, trimmed, of every table row under `heading` whose first cell
/// is in backticks, up to the next heading of the same or a higher level.
fn table_rows(text: &str, heading: &str) -> Vec<Vec<String>> {
    let level = heading.chars().take_while(|c| *c == '#').count();
    text.lines()
        .skip_while(|line| *line != heading)
        .skip(1)
        .take_while(|line| {
            let depth = line.chars().take_while(|c| *c == '#').count();
            !(depth > 0 && depth <= level && line[depth..].starts_with(' '))
        })
        .filter(|line| line.starts_with('|'))
        .map(|line| {
            let inner = line.trim().trim_start_matches('|').trim_end_matches('|');
            inner
                .split('|')
                .map(|cell| cell.trim().to_string())
                .collect()
        })
        .filter(|cells: &Vec<String>| cells[0].starts_with('`'))
        .collect()
}

/// The first block of kind `info` in `file` that opens after the line of
/// `heading`. Panics naming the file and heading when there is none.
fn first_block_under(file: &Path, heading: &str, info: &str) -> Block {
    let text = fs::read_to_string(file).expect("readable markdown file");
    let heading_line = text
        .lines()
        .position(|line| line == heading)
        .unwrap_or_else(|| panic!("{}: no heading {heading:?}", file.display()));
    fenced_blocks(file, &text)
        .into_iter()
        .find(|block| block.info == info && block.line > heading_line + 1)
        .unwrap_or_else(|| panic!("{}: no `{info}` block under {heading:?}", file.display()))
}

#[test]
fn kinds_table_names_every_kind() {
    let text = fs::read_to_string(doc_path("configuration.md")).expect("docs/configuration.md");
    let names: Vec<String> = table_rows(&text, "### Kinds and their defaults")
        .iter()
        .map(|row| row[0].trim_matches('`').to_string())
        .collect();
    let expected: Vec<String> = CommandKind::ALL.iter().map(ToString::to_string).collect();
    assert_eq!(names, expected);
}

#[test]
fn the_guides_tools_name_real_kinds() {
    let rows = table_rows(&guide_text(), "## Tools");
    assert!(
        !rows.is_empty(),
        "no tool rows under ## Tools in docs/mcp.md"
    );
    for row in &rows {
        let kind = row.get(1).map_or("", |cell| cell.trim_matches('`'));
        if ["`await-prompt`", "`withdraw-prompt`"].contains(&row[0].as_str()) {
            assert_eq!(kind, "none", "it needs no permission");
            continue;
        }
        assert!(
            CommandKind::from_name(kind).is_some(),
            "docs/mcp.md: {} names {kind:?}, which is not a kind",
            row[0]
        );
    }
}

#[test]
fn the_guides_defaults_are_the_defaults() {
    let block = first_block_under(&guide_path(), "### The defaults", "toml");
    let config = flummux_config::parse(&block.text).expect("the defaults parse");
    assert_eq!(
        config.agents,
        flummux_config::Agents::default(),
        "{}",
        block.at()
    );
}

#[test]
fn the_only_create_panes_recipe_denies_every_other_default_allowed_kind() {
    let guide = doc_path("config-guide.md");
    let block = first_block_under(&guide, "### Agents may only create panes", "toml");
    let config = flummux_config::parse(&block.text).expect("the recipe parses");
    let mut denied = config.agents.deny.clone();
    denied.sort();
    let mut expected: Vec<String> = CommandKind::ALL
        .into_iter()
        .filter(|kind| kind.allowed_by_default() && *kind != CommandKind::SplitPane)
        .map(|kind| kind.to_string())
        .collect();
    expected.sort();
    assert_eq!(denied, expected, "{}", block.at());
}
