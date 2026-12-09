//! Bridge pieces: the original deck.
//!
//! NetStorm deals bridge pieces from `briCan` (identical in both): 26 "canons", each a weight and a grid of
//! two-character cells. A cell names the bridge frame drawn there, its side
//! letter and variation (`J1` is frame `J01`); `..` is empty.
//! `getRandomBridgeCanon` draws a canon by weight, and the
//! production bar (`StuffGump::idle`) turns every fifth draw
//! into the single cell, canon 0, unless one is already held.

#[derive(Debug, Clone, Copy)]
pub struct BridgePiece {
    /// Relative odds of being dealt (`briCan[i][0]`).
    pub weight: u32,
    /// Rows of two-character cells, top row first.
    pub rows: &'static [&'static str],
}

/// The 26 canons of `briCan`, in order.
pub const PIECES: [BridgePiece; 26] = [
    BridgePiece { weight: 0, rows: &["J1"] },
    BridgePiece { weight: 30, rows: &["J1", "J2"] },
    BridgePiece { weight: 10, rows: &["J1", "J1", "J1"] },
    BridgePiece { weight: 4, rows: &["J1", "J1", "J1", "J1"] },
    BridgePiece { weight: 50, rows: &["J1..", "B1K1", "J1.."] },
    BridgePiece { weight: 10, rows: &["J1..", "B1K1", "J1..", "J1.."] },
    BridgePiece { weight: 10, rows: &["J1..", "J1..", "B1K1", "J1.."] },
    BridgePiece { weight: 20, rows: &["J1....", "B1K1K1", "J1...."] },
    BridgePiece { weight: 40, rows: &["J1..", "B2K1", "J1.."] },
    BridgePiece { weight: 4, rows: &["J1..", "J1..", "I1K2"] },
    BridgePiece { weight: 4, rows: &["..J1", "..J1", "K2H1"] },
    BridgePiece { weight: 0, rows: &["K1G1..", "..I1K2"] },
    BridgePiece { weight: 0, rows: &["K1G1....", "..I1K2K1"] },
    BridgePiece { weight: 2, rows: &["J1..", "J1..", "J2..", "I1K1"] },
    BridgePiece { weight: 2, rows: &["..J1", "..J2", "..J1", "K1H1"] },
    BridgePiece { weight: 8, rows: &["K2G1", "..J1"] },
    BridgePiece { weight: 2, rows: &["..F1K1", "..J1..", "K1H1.."] },
    BridgePiece { weight: 2, rows: &["K1G1..", "..J1..", "..I1K1"] },
    BridgePiece { weight: 2, rows: &["..F1K1", "..J1..", "..J1..", "K1H1.."] },
    BridgePiece { weight: 20, rows: &["J1....", "I1C1K1", "..J1.."] },
    BridgePiece { weight: 20, rows: &["J1....", "I1C2K1", "..J1.."] },
    BridgePiece { weight: 40, rows: &["....J1", "K1C1H1", "..J1.."] },
    BridgePiece { weight: 10, rows: &["....J1", "K1C2H1", "..J2..", "..J1.."] },
    BridgePiece { weight: 10, rows: &["J1....", "J1....", "I1C1K1", "..J1.."] },
    BridgePiece { weight: 1, rows: &["F1K1", "J1..", "I1K1"] },
    BridgePiece { weight: 5, rows: &["..F1K1", "K1D1..", "..I1K1"] },
];

/// The single-cell canon the bar deals every fifth time.
pub const SINGLE: u8 = 0;

impl BridgePiece {
    /// The filled cells of the canon as drawn: (x, y, side letter,
    /// variation digit), row by row.
    pub fn tiles(&self) -> Vec<(i32, i32, u8, u8)> {
        let mut v = Vec::new();
        for (y, row) in self.rows.iter().enumerate() {
            for (x, c) in row.as_bytes().chunks(2).enumerate() {
                if c[0] != b'.' {
                    v.push((x as i32, y as i32, c[0], c[1]));
                }
            }
        }
        v
    }

    /// Cells after `rotation` quarter turns clockwise, normalised to
    /// (0,0), each with its frame letter turned with it.
    pub fn lettered_cells(&self, rotation: u8) -> Vec<((i32, i32), u8)> {
        self.framed_cells(rotation).into_iter().map(|(c, l, _)| (c, l)).collect()
    }

    /// As [`Self::lettered_cells`], with each tile's variation digit, which
    /// a turn keeps (`CanonDecoder::getNext`: the letter
    /// is turned, the number looked up unchanged).
    pub fn framed_cells(&self, rotation: u8) -> Vec<((i32, i32), u8, u8)> {
        let turned: Vec<((i32, i32), u8, u8)> = self
            .tiles()
            .into_iter()
            .map(|(x, y, l, n)| {
                let mut p = (x, y);
                for _ in 0..rotation % 4 {
                    p = (-p.1, p.0);
                }
                (p, rotate_letter(l, rotation), n.wrapping_sub(b'0'))
            })
            .collect();
        let mx = turned.iter().map(|t| t.0 .0).min().unwrap_or(0);
        let my = turned.iter().map(|t| t.0 .1).min().unwrap_or(0);
        let mut v: Vec<((i32, i32), u8, u8)> = turned.into_iter().map(|((x, y), l, n)| ((x - mx, y - my), l, n)).collect();
        v.sort_unstable();
        v
    }

    /// Cells after `rotation` quarter turns clockwise, normalised to (0,0).
    pub fn cells(&self, rotation: u8) -> Vec<(i32, i32)> {
        let mut v: Vec<(i32, i32)> = self
            .tiles()
            .into_iter()
            .map(|(x, y, _, _)| {
                let mut p = (x, y);
                for _ in 0..rotation % 4 {
                    p = (-p.1, p.0);
                }
                p
            })
            .collect();
        let mx = v.iter().map(|p| p.0).min().unwrap_or(0);
        let my = v.iter().map(|p| p.1).min().unwrap_or(0);
        for p in &mut v {
            p.0 -= mx;
            p.1 -= my;
        }
        v.sort_unstable();
        v
    }
}

/// `getRandomBridgeCanon`: the canon for a random number `r` (the bar
/// passes `fastRandomInt(10000)`). The remainder of `r` by the total weight
/// picks the first canon whose running total reaches it, so canon 0, of
/// weight 0, comes up only on a remainder of 0.
pub fn random_canon(r: u64) -> u8 {
    let total: u64 = PIECES.iter().map(|p| u64::from(p.weight)).sum();
    let rem = r % total;
    let mut sum = 0;
    for (i, p) in PIECES.iter().enumerate() {
        sum += u64::from(p.weight);
        if rem <= sum {
            return i as u8;
        }
    }
    (PIECES.len() - 1) as u8
}

/// The sides (N, E, S, W) a bridge frame letter joins.
pub fn letter_sides(letter: u8) -> Option<[bool; 4]> {
    Some(match letter {
        b'A' => [true, true, true, true],
        b'B' => [true, true, true, false],
        b'C' => [false, true, true, true],
        b'D' => [true, false, true, true],
        b'E' => [true, true, false, true],
        b'F' => [false, true, true, false],
        b'G' => [false, false, true, true],
        b'H' => [true, false, false, true],
        b'I' => [true, true, false, false],
        b'J' => [true, false, true, false],
        b'K' => [false, true, false, true],
        _ => return None,
    })
}

/// The sides a frame letter is open on, as the original's table has them: 1 north, 2 east, 4 south, 8 west. The jagged ends
/// `L`-`O` keep one side; `P` (and anything else) none.
pub fn letter_mask(letter: u8) -> u8 {
    match letter {
        b'A' => 0xF,
        b'B' => 0x7,
        b'C' => 0xE,
        b'D' => 0xD,
        b'E' => 0xB,
        b'F' => 0x6,
        b'G' => 0xC,
        b'H' => 0x9,
        b'I' => 0x3,
        b'J' => 0x5,
        b'K' => 0xA,
        b'L' => 0x4,
        b'M' => 0x8,
        b'N' => 0x1,
        b'O' => 0x2,
        _ => 0,
    }
}

/// A canon's frame letter after `rotation` quarter turns clockwise.
pub fn rotate_letter(letter: u8, rotation: u8) -> u8 {
    let Some(mut s) = letter_sides(letter) else { return letter };
    for _ in 0..rotation % 4 {
        s = [s[3], s[0], s[1], s[2]];
    }
    bridge_side(s[0], s[1], s[2], s[3])
}

/// Bridge sprite side letter for a cell, given which orthogonal neighbours
/// (N, E, S, W) are also walkable ground. The frames in `bridge.type` draw
/// an edge on each side without a neighbour, and the canons name them by
/// the same rule: `J` runs north-south (and stands alone), `K` east-west,
/// `F` `G` `H` `I` are the corners, `B` `C` `D` `E` the T-junctions closed
/// to the west, north, east and south, and `A` the crossing.
pub fn bridge_side(n: bool, e: bool, s: bool, w: bool) -> u8 {
    match (n, e, s, w) {
        (true, true, true, true) => b'A',
        (true, true, true, false) => b'B',
        (false, true, true, true) => b'C',
        (true, false, true, true) => b'D',
        (true, true, false, true) => b'E',
        (false, true, true, false) => b'F',
        (false, false, true, true) => b'G',
        (true, false, false, true) => b'H',
        (true, true, false, false) => b'I',
        (_, false, _, false) => b'J',
        _ => b'K',
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Turned with its piece, every tile's letter still joins the tiles
    /// of the piece beside it.
    #[test]
    fn turned_letters_join_their_piece() {
        for p in PIECES {
            for r in 0..4 {
                let cells = p.lettered_cells(r);
                let at = |x: i32, y: i32| cells.iter().any(|&(c, _)| c == (x, y));
                for &((x, y), l) in &cells {
                    let s = letter_sides(l).unwrap();
                    let n = [at(x, y - 1), at(x + 1, y), at(x, y + 1), at(x - 1, y)];
                    for k in 0..4 {
                        assert!(!n[k] || s[k], "{:?} turned {r}: {} at ({x},{y})", p.rows, l as char);
                    }
                }
            }
        }
    }

    #[test]
    fn rotations_preserve_size_and_cycle() {
        for p in PIECES {
            let r0 = p.cells(0);
            assert_eq!(p.cells(4), r0);
            for r in 0..4 {
                assert_eq!(p.cells(r).len(), r0.len());
            }
        }
        assert_eq!(PIECES[2].cells(1), vec![(0, 0), (1, 0), (2, 0)]);
    }

    #[test]
    fn canon_cells_name_their_own_sides() {
        // Every frame letter in the deck agrees with its neighbours, so the
        // board shows a placed piece as the bar drew it.
        for p in PIECES {
            let tiles = p.tiles();
            let at = |x: i32, y: i32| tiles.iter().any(|t| (t.0, t.1) == (x, y));
            for &(x, y, side, _) in &tiles {
                assert_eq!(bridge_side(at(x, y - 1), at(x + 1, y), at(x, y + 1), at(x - 1, y)), side, "{:?}", p.rows);
            }
        }
    }

    #[test]
    fn weights_pick_canons() {
        assert_eq!(random_canon(0), 0);
        assert_eq!(random_canon(1), 1);
        assert_eq!(random_canon(30), 1);
        assert_eq!(random_canon(31), 2);
        let total: u64 = PIECES.iter().map(|p| u64::from(p.weight)).sum();
        assert_eq!(total, 306);
        assert_eq!(random_canon(total - 1), 25);
    }
}
