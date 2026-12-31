//! Optional `cjfmt` integration for `textDocument/formatting` and range formatting.
//!
//! The analyzer itself stays SDK-free: when `cjfmt` cannot be found, formatting
//! capability is not advertised and no process is spawned.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::sync::atomic::{AtomicU64, Ordering};

use tower_lsp::lsp_types::{Position, Range, TextEdit};

use crate::document::Document;
use crate::util::{byte_to_position, line_starts};

const EXE: &str = if cfg!(windows) { "cjfmt.exe" } else { "cjfmt" };
static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Locate `cjfmt` from SDK environment variables, PATH, or an installed SDK.
pub fn find_cjfmt() -> Option<PathBuf> {
    for root in ["CANGJIE_HOME", "DEVECO_CANGJIE_HOME"].into_iter().filter_map(std::env::var_os) {
        let candidate = PathBuf::from(root).join("build-tools/tools/bin").join(EXE);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    for dir in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        let candidate = dir.join(EXE);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))?;
    let sdk = PathBuf::from(home).join(".cangjie-sdk");
    let mut versions: Vec<PathBuf> = fs::read_dir(&sdk)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    versions.sort();
    for version in versions.iter().rev() {
        let candidate = version.join("cangjie/build-tools/tools/bin").join(EXE);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Format `doc` (or the 1-based inclusive `lines` range) with `cjfmt`.
pub fn format_document(doc: &Document, cjfmt: &Path, lines: Option<(usize, usize)>) -> Option<Vec<TextEdit>> {
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir();
    let input = dir.join(format!("cangjie-analyzer-fmt-{}-{id}.cj", std::process::id()));
    let output = dir.join(format!("cangjie-analyzer-fmt-{}-{id}.out.cj", std::process::id()));
    fs::write(&input, &doc.text).ok()?;

    let mut cmd = Command::new(cjfmt);
    cmd.arg("-f").arg(&input).arg("-o").arg(&output);
    if let Some((first, last)) = lines {
        cmd.arg("-l").arg(format!("{first}:{last}"));
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let result = cmd.status();
    let formatted = match result {
        Ok(status) if status.success() => fs::read_to_string(&output).ok(),
        _ => None,
    };
    let _ = fs::remove_file(&input);
    let _ = fs::remove_file(&output);
    let formatted = formatted?;

    let (range, new_text) = match lines {
        Some((first, last)) => {
            let end_byte = doc.starts.get(last).copied().unwrap_or(doc.text.len());
            let range = Range::new(
                Position::new((first - 1) as u32, 0),
                byte_to_position(&doc.text, end_byte, &doc.starts),
            );
            let formatted_lines = line_starts(&formatted);
            let f_start = formatted_lines.get(first - 1).copied().unwrap_or(0);
            let f_end = formatted_lines.get(last).copied().unwrap_or(formatted.len());
            (range, formatted[f_start..f_end].to_string())
        }
        None => {
            let range = Range::new(
                Position::new(0, 0),
                byte_to_position(&doc.text, doc.text.len(), &doc.starts),
            );
            (range, formatted)
        }
    };
    Some(vec![TextEdit { range, new_text }])
}

/// Normalize an LSP selection into inclusive 1-based line numbers for `cjfmt -l`.
pub fn selection_lines(range: Range) -> Option<(usize, usize)> {
    let first = range.start.line as usize + 1;
    let last = if range.end.character == 0 && range.end.line > range.start.line {
        range.end.line as usize
    } else {
        range.end.line as usize + 1
    };
    (first <= last).then_some((first, last))
}
