//! Position / offset conversions between tree-sitter (byte based) and LSP (UTF-16 based).

use tower_lsp::lsp_types::Position;
use tree_sitter::Point;

/// Byte offsets where each line starts, including a final entry when the text ends in `\n`.
pub fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (i, b) in text.bytes().enumerate() {
        if b == b'\n' {
            starts.push(i + 1);
        }
    }
    starts
}

pub fn utf16_len(s: &str) -> u32 {
    s.encode_utf16().count() as u32
}

fn line_end(text: &str, line_start: usize) -> usize {
    text[line_start..].find('\n').map(|i| line_start + i).unwrap_or(text.len())
}

/// Convert a byte offset into an LSP position (UTF-16 character column).
pub fn byte_to_position(text: &str, offset: usize, starts: &[usize]) -> Position {
    let offset = offset.min(text.len());
    let line = match starts.binary_search(&offset) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
    };
    let line_start = starts[line];
    Position::new(line as u32, utf16_len(&text[line_start..offset.min(line_end(text, line_start))]))
}

/// Convert an LSP position (UTF-16 character column) into a byte offset.
pub fn position_to_byte(text: &str, pos: Position, starts: &[usize]) -> usize {
    let Some(&line_start) = starts.get(pos.line as usize) else {
        return text.len();
    };
    let end = line_end(text, line_start);
    let mut byte = line_start;
    let mut units = 0u32;
    for ch in text[line_start..end].chars() {
        if units >= pos.character {
            break;
        }
        let ch_units = ch.len_utf16() as u32;
        if units + ch_units > pos.character {
            break;
        }
        units += ch_units;
        byte += ch.len_utf8();
    }
    byte
}

/// Convert a tree-sitter point (byte column) into an LSP position.
pub fn point_to_position(text: &str, point: Point, starts: &[usize]) -> Position {
    let line_start = starts.get(point.row).copied().unwrap_or(text.len());
    let end = (line_start + point.column).min(line_end(text, line_start));
    Position::new(point.row as u32, utf16_len(&text[line_start..end]))
}

/// Convert a byte offset into a tree-sitter point (byte column).
pub fn byte_to_point(text: &str, offset: usize, starts: &[usize]) -> Point {
    let offset = offset.min(text.len());
    let line = match starts.binary_search(&offset) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
    };
    Point::new(line, offset - starts[line])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_ascii() {
        let text = "abc\ndef\nhij";
        let starts = line_starts(text);
        for (line, ch) in [(0, 0), (0, 3), (1, 1), (2, 3)] {
            let pos = Position::new(line, ch);
            let byte = position_to_byte(text, pos, &starts);
            assert_eq!(byte_to_position(text, byte, &starts), pos);
        }
    }

    #[test]
    fn utf16_columns_with_chinese() {
        // 变量 are 1 UTF-16 unit each but 3 bytes in UTF-8.
        let text = "变量 = 1\nmain() {}";
        let starts = line_starts(text);
        let pos = byte_to_position(text, "变量 ".len(), &starts);
        assert_eq!(pos, Position::new(0, 3));
        let back = position_to_byte(text, Position::new(0, 3), &starts);
        assert_eq!(back, "变量 ".len());
    }

    #[test]
    fn point_to_position_converts_byte_column() {
        let text = "变量 = 1";
        let starts = line_starts(text);
        let pos = point_to_position(text, Point::new(0, "变量 ".len()), &starts);
        assert_eq!(pos, Position::new(0, 3));
    }
}
