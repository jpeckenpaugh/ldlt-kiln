//! Deterministic Checkers state machine and fixture replay.

use std::fs;
use std::path::Path;

/// A board cell in Checkers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Cell {
    Empty = 0,
    Black = 1,
    Red = 2,
    BlackKing = 3,
    RedKing = 4,
}

/// Active player turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Turn {
    Black = 1,
    Red = 2,
}

/// A single Checkers move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Move {
    pub from: [usize; 2],
    pub to: [usize; 2],
}

/// Parsed Checkers opening fixture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckersFixture {
    pub fixture_id: String,
    pub moves: Vec<Move>,
    pub expected_digests: Vec<String>,
}

/// Result of replaying a fixture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayReport {
    pub fixture_id: String,
    pub steps_executed: usize,
    pub step_digests: Vec<String>,
    pub final_digest: String,
}

impl ReplayReport {
    /// Render the replay report as a JSON string.
    pub fn to_json(&self) -> String {
        let digests: Vec<String> = self
            .step_digests
            .iter()
            .map(|d| format!("\"{d}\""))
            .collect();
        format!(
            "{{\"command\":\"replay\",\"fixture_id\":\"{}\",\"steps_executed\":{},\"step_digests\":[{}],\"final_digest\":\"{}\"}}",
            self.fixture_id,
            self.steps_executed,
            digests.join(","),
            self.final_digest
        )
    }
}

/// Deterministic 8x8 Checkers state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckersState {
    pub board: [[Cell; 8]; 8],
    pub turn: Turn,
}

impl Default for CheckersState {
    fn default() -> Self {
        Self::new()
    }
}

impl CheckersState {
    /// Create a standard Checkers starting position with Red to move.
    pub fn new() -> Self {
        let mut board = [[Cell::Empty; 8]; 8];
        for (r, row) in board.iter_mut().enumerate() {
            for (c, cell) in row.iter_mut().enumerate() {
                if (r + c) % 2 == 1 {
                    if r < 3 {
                        *cell = Cell::Black;
                    } else if r > 4 {
                        *cell = Cell::Red;
                    }
                }
            }
        }
        Self {
            board,
            turn: Turn::Red,
        }
    }

    /// Apply a legal move and advance the turn.
    pub fn apply_move(&mut self, mv: Move) -> Result<(), String> {
        let [fr, fc] = mv.from;
        let [tr, tc] = mv.to;
        if fr >= 8 || fc >= 8 || tr >= 8 || tc >= 8 {
            return Err(format!("move out of bounds: {fr},{fc} -> {tr},{tc}"));
        }
        let piece = self.board[fr][fc];
        let is_own = match self.turn {
            Turn::Black => matches!(piece, Cell::Black | Cell::BlackKing),
            Turn::Red => matches!(piece, Cell::Red | Cell::RedKing),
        };
        if !is_own {
            return Err(format!(
                "no active-player piece at ({fr},{fc}) for {:?}",
                self.turn
            ));
        }
        if self.board[tr][tc] != Cell::Empty {
            return Err(format!("destination ({tr},{tc}) is not empty"));
        }

        let dr = tr as isize - fr as isize;
        let dc = tc as isize - fc as isize;
        if dr.abs() != dc.abs() || !(dr.abs() == 1 || dr.abs() == 2) {
            return Err(format!("illegal geometry: {fr},{fc} -> {tr},{tc}"));
        }

        match piece {
            Cell::Black if dr <= 0 => {
                return Err(format!(
                    "black piece must move forward: {fr},{fc} -> {tr},{tc}"
                ));
            }
            Cell::Red if dr >= 0 => {
                return Err(format!(
                    "red piece must move forward: {fr},{fc} -> {tr},{tc}"
                ));
            }
            _ => {}
        }

        if dr.abs() == 2 {
            let mr = ((fr as isize + tr as isize) / 2) as usize;
            let mc = ((fc as isize + tc as isize) / 2) as usize;
            let mid = self.board[mr][mc];
            let is_opponent = match self.turn {
                Turn::Black => matches!(mid, Cell::Red | Cell::RedKing),
                Turn::Red => matches!(mid, Cell::Black | Cell::BlackKing),
            };
            if !is_opponent {
                return Err(format!("jump at ({mr},{mc}) has no opponent piece"));
            }
            self.board[mr][mc] = Cell::Empty;
        }

        self.board[fr][fc] = Cell::Empty;
        self.board[tr][tc] = match piece {
            Cell::Black if tr == 7 => Cell::BlackKing,
            Cell::Red if tr == 0 => Cell::RedKing,
            other => other,
        };
        self.turn = match self.turn {
            Turn::Black => Turn::Red,
            Turn::Red => Turn::Black,
        };
        Ok(())
    }

    /// Compute a canonical FNV-1a 64-bit digest matching `ldlt-brix-desktop`'s `logical_digest`.
    pub fn canonical_digest(&self) -> String {
        let mut hash: u64 = 0xcbf29ce484222325;
        let prime: u64 = 0x100000001b3;
        for (r, row) in self.board.iter().enumerate() {
            for (c, &cell) in row.iter().enumerate() {
                if (r + c) % 2 == 1 {
                    let encoded: i8 = match cell {
                        Cell::Empty => 0,
                        Cell::Red => 1,
                        Cell::RedKing => 2,
                        Cell::Black => -1,
                        Cell::BlackKing => -2,
                    };
                    hash ^= (encoded as u8) as u64;
                    hash = hash.wrapping_mul(prime);
                }
            }
        }
        let turn_encoded: i8 = match self.turn {
            Turn::Red => 1,
            Turn::Black => -1,
        };
        hash ^= (turn_encoded as u8) as u64;
        hash = hash.wrapping_mul(prime);
        // winner (0 = none) and must_continue_from (0 = none)
        hash ^= 0u64;
        hash = hash.wrapping_mul(prime);
        hash ^= 0u64;
        hash = hash.wrapping_mul(prime);
        format!("{hash:016x}")
    }
}

/// Load and replay a Checkers fixture from disk.
pub fn replay_fixture(path: &Path) -> Result<ReplayReport, String> {
    let content = fs::read_to_string(path)
        .map_err(|e| format!("failed to read fixture {}: {e}", path.display()))?;
    let fixture = parse_fixture_json(&content)?;
    replay_fixture_data(&fixture)
}

/// Replay a parsed Checkers fixture and collect per-step canonical digests.
pub fn replay_fixture_data(fixture: &CheckersFixture) -> Result<ReplayReport, String> {
    let mut state = CheckersState::new();
    let mut step_digests = Vec::with_capacity(fixture.moves.len());
    for (idx, mv) in fixture.moves.iter().enumerate() {
        state
            .apply_move(*mv)
            .map_err(|e| format!("fixture {} step {}: {e}", fixture.fixture_id, idx + 1))?;
        step_digests.push(state.canonical_digest());
    }
    let final_digest = step_digests
        .last()
        .cloned()
        .unwrap_or_else(|| state.canonical_digest());
    Ok(ReplayReport {
        fixture_id: fixture.fixture_id.clone(),
        steps_executed: fixture.moves.len(),
        step_digests,
        final_digest,
    })
}

/// Parse a minimal Checkers fixture JSON document.
pub fn parse_fixture_json(input: &str) -> Result<CheckersFixture, String> {
    let fixture_id = extract_json_string(input, "fixture_id")?;
    let moves = extract_moves_array(input)?;
    let expected_digests = extract_string_array(input, "expected_digests")?;
    Ok(CheckersFixture {
        fixture_id,
        moves,
        expected_digests,
    })
}

fn extract_json_string(input: &str, key: &str) -> Result<String, String> {
    let needle = format!("\"{key}\"");
    let pos = input
        .find(&needle)
        .ok_or_else(|| format!("missing JSON key `{key}`"))?;
    let after_key = &input[pos + needle.len()..];
    let colon = after_key
        .find(':')
        .ok_or_else(|| format!("missing `:` after `{key}`"))?;
    let after_colon = after_key[colon + 1..].trim_start();
    if !after_colon.starts_with('"') {
        return Err(format!("expected string value for `{key}`"));
    }
    let rest = &after_colon[1..];
    let end = rest
        .find('"')
        .ok_or_else(|| format!("unterminated string for `{key}`"))?;
    Ok(rest[..end].to_string())
}

fn extract_string_array(input: &str, key: &str) -> Result<Vec<String>, String> {
    let needle = format!("\"{key}\"");
    let pos = input
        .find(&needle)
        .ok_or_else(|| format!("missing JSON key `{key}`"))?;
    let after_key = &input[pos + needle.len()..];
    let start = after_key
        .find('[')
        .ok_or_else(|| format!("missing `[` for `{key}`"))?;
    let end = after_key[start..]
        .find(']')
        .ok_or_else(|| format!("missing `]` for `{key}`"))?;
    let inner = after_key[start + 1..start + end].trim();
    if inner.is_empty() {
        return Ok(Vec::new());
    }
    inner
        .split(',')
        .map(|item| {
            let trimmed = item.trim();
            if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
                Ok(trimmed[1..trimmed.len() - 1].to_string())
            } else {
                Err(format!(
                    "expected string element in `{key}`, got `{trimmed}`"
                ))
            }
        })
        .collect()
}

fn extract_moves_array(input: &str) -> Result<Vec<Move>, String> {
    let needle = "\"moves\"";
    let pos = input
        .find(needle)
        .ok_or_else(|| "missing JSON key `moves`".to_string())?;
    let after_key = &input[pos + needle.len()..];
    let start = after_key
        .find('[')
        .ok_or_else(|| "missing `[` for `moves`".to_string())?;
    let mut depth = 0usize;
    let mut end_rel = None;
    for (i, ch) in after_key[start..].char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    end_rel = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    let end = end_rel.ok_or_else(|| "unterminated `moves` array".to_string())?;
    let block = &after_key[start + 1..start + end];
    let nums: Vec<usize> = block
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .map(|s| s.parse::<usize>().map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    if nums.len() % 4 != 0 {
        return Err("each move must contain 4 coordinates [fr, fc, tr, tc]".to_string());
    }
    Ok(nums
        .chunks_exact(4)
        .map(|c| Move {
            from: [c[0], c[1]],
            to: [c[2], c[3]],
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replays_checkers_opening_fixture() {
        let json = include_str!("../../../fixtures/checkers-opening.json");
        let fixture = parse_fixture_json(json).expect("valid fixture");
        let report = replay_fixture_data(&fixture).expect("replay succeeds");
        assert_eq!(report.steps_executed, fixture.expected_digests.len());
        assert_eq!(report.step_digests, fixture.expected_digests);
    }
}
