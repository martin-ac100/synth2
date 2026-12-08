//! DX7 algorithm routing: the 32 authentic algorithms over 6 operators.
//!
//! Routing data transcribed from dexed-py's `algorithms.py` (which reproduces
//! the DX7 ROM listing): `mod_matrix[i][j]` means operator `j` modulates
//! operator `i`; carriers output to the audio mix; one feedback edge per
//! algorithm (self-feedback, except DX7 algos 4 and 6 — cross-feedback).
//!
//! Operators are indexed 0..5 internally (OP1..OP6 on the panel); algorithm
//! indices are 0..31 (displayed as 1..=32, i.e. UI number = index + 1).

/// A single DX7 algorithm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Algorithm {
    /// `mod_matrix[i][j] == true`: operator `j` modulates operator `i`.
    pub mod_matrix: [[bool; 6]; 6],
    /// `carriers[i] == true`: operator `i` outputs to the audio mix.
    pub carriers: [bool; 6],
    /// Feedback edge source operator (nothing modulates it).
    pub fb_src: u8,
    /// Feedback edge target operator (receives the feedback).
    pub fb_dst: u8,
    /// Evaluation order: each operator appears after every operator that
    /// modulates it.
    pub order: [u8; 6],
}

impl Algorithm {
    /// Number of carriers (used for COM output normalization).
    pub fn carrier_count(&self) -> usize {
        self.carriers.iter().filter(|&&c| c).count()
    }

    /// Check internal consistency of an algorithm definition.
    pub fn is_valid(&self) -> bool {
        // No self-modulation.
        for i in 0..6 {
            if self.mod_matrix[i][i] {
                return false;
            }
        }
        // At least one carrier.
        if self.carrier_count() == 0 {
            return false;
        }
        // Feedback edge valid.
        if self.fb_src > 5 || self.fb_dst > 5 {
            return false;
        }
        // The feedback target is a root: nothing modulates it — its only
        // input is the feedback edge itself. (True for all 32 DX7
        // algorithms, including the cross-feedback algos 4 and 6.)
        for j in 0..6 {
            if self.mod_matrix[self.fb_dst as usize][j] {
                return false;
            }
        }
        // Order is a permutation of 0..5 and respects dependencies.
        let mut seen = [false; 6];
        for &o in &self.order {
            if o > 5 || seen[o as usize] {
                return false;
            }
            seen[o as usize] = true;
        }
        for i in 0..6 {
            for j in 0..6 {
                if self.mod_matrix[i][j] {
                    let pi = self.order.iter().position(|&o| o == i as u8).unwrap();
                    let pj = self.order.iter().position(|&o| o == j as u8).unwrap();
                    if pj >= pi {
                        return false;
                    }
                }
            }
        }
        true
    }
}

/// True when every operator that modulates `i` has already been placed.
const fn ready(matrix: &[[bool; 6]; 6], placed: &[bool; 6], i: usize) -> bool {
    let mut j = 0;
    let mut ok = true;
    while j < 6 {
        if matrix[i][j] && !placed[j] {
            ok = false;
        }
        j += 1;
    }
    ok
}

/// Const-friendly build of an algorithm from raw routing data, deriving the
/// evaluation order (modulators before modulated).
const fn alg(rows: [[u8; 6]; 6], carriers: [u8; 6], fb: (u8, u8)) -> Algorithm {
    let mut mod_matrix = [[false; 6]; 6];
    let mut carriers_b = [false; 6];
    let mut i = 0;
    while i < 6 {
        // Inline membership test (const-friendly): is `i` listed as a carrier?
        let mut found = false;
        let mut k = 0;
        while k < 6 {
            if carriers[k] == i as u8 {
                found = true;
            }
            if carriers[k] == 255 {
                break;
            }
            k += 1;
        }
        carriers_b[i] = found;
        let mut j = 0;
        while j < 6 {
            mod_matrix[i][j] = rows[i][j] != 0;
            j += 1;
        }
        i += 1;
    }
    // Topological order (modulators before modulated).
    let mut order = [255u8; 6];
    let mut placed = [false; 6];
    let mut n = 0;
    loop {
        let mut progress = false;
        let mut k = 0;
        while k < 6 {
            if !placed[k] && ready(&mod_matrix, &placed, k) {
                order[n] = k as u8;
                placed[k] = true;
                n += 1;
                progress = true;
            }
            k += 1;
        }
        if !progress || n >= 6 {
            break;
        }
    }
    Algorithm { mod_matrix, carriers: carriers_b, fb_src: fb.0, fb_dst: fb.1, order }
}

/// The 32 DX7 algorithms, indexed 0..=31 (UI number = index + 1).
///
/// Source: dexed-py `algorithms.py` `_ALGORITHM_DATA` (machine-extracted from
/// the DX7 ROM; matches the righto.com ROM listing).
pub const ALGORITHMS: [Algorithm; 32] = [
    // UI 1: carriers OP1,OP3; OP2->OP1, OP4->OP3, OP5->OP4, OP6->OP5; fb OP6
    alg([[0, 1, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 1, 0, 0],
         [0, 0, 0, 0, 1, 0],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 0]],
        [0, 2, 255, 255, 255, 255], (5, 5)),
    // UI 2: same routing as UI 1, feedback on OP2
    alg([[0, 1, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 1, 0, 0],
         [0, 0, 0, 0, 1, 0],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 0]],
        [0, 2, 255, 255, 255, 255], (1, 1)),
    // UI 3: carriers OP1,OP4; OP2->OP1, OP3->OP2, OP5->OP4, OP6->OP5; fb OP6
    alg([[0, 1, 0, 0, 0, 0],
         [0, 0, 1, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 1, 0],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 0]],
        [0, 3, 255, 255, 255, 255], (5, 5)),
    // UI 4: same routing as UI 3, cross-feedback OP4->OP6
    alg([[0, 1, 0, 0, 0, 0],
         [0, 0, 1, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 1, 0],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 0]],
        [0, 3, 255, 255, 255, 255], (3, 5)),
    // UI 5: carriers OP1,OP3,OP5; OP2->OP1, OP4->OP3, OP6->OP5; fb OP6
    alg([[0, 1, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 1, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 0]],
        [0, 2, 4, 255, 255, 255], (5, 5)),
    // UI 6: same routing as UI 5, cross-feedback OP5->OP6
    alg([[0, 1, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 1, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 0]],
        [0, 2, 4, 255, 255, 255], (4, 5)),
    // UI 7: carriers OP1,OP3; OP2->OP1, OP4->OP3, OP5->OP3, OP6->OP5; fb OP6
    alg([[0, 1, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 1, 1, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 0]],
        [0, 2, 255, 255, 255, 255], (5, 5)),
    // UI 8: carriers OP1,OP3; OP2->OP1, OP4->OP3, OP5->OP3, OP6->OP5; fb OP4
    alg([[0, 1, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 1, 1, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 0]],
        [0, 2, 255, 255, 255, 255], (3, 3)),
    // UI 9: same routing as UI 8, feedback on OP2
    alg([[0, 1, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 1, 1, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 0]],
        [0, 2, 255, 255, 255, 255], (1, 1)),
    // UI 10: carriers OP1,OP4; OP2->OP1, OP3->OP2, OP5->OP4, OP6->OP4; fb OP3
    alg([[0, 1, 0, 0, 0, 0],
         [0, 0, 1, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 1, 1],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0]],
        [0, 3, 255, 255, 255, 255], (2, 2)),
    // UI 11: same routing as UI 10, feedback on OP6
    alg([[0, 1, 0, 0, 0, 0],
         [0, 0, 1, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 1, 1],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0]],
        [0, 3, 255, 255, 255, 255], (5, 5)),
    // UI 12: carriers OP1,OP3; OP2->OP1, OP4->OP3, OP5->OP3, OP6->OP3; fb OP2
    alg([[0, 1, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 1, 1, 1],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0]],
        [0, 2, 255, 255, 255, 255], (1, 1)),
    // UI 13: same routing as UI 12, feedback on OP6
    alg([[0, 1, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 1, 1, 1],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0]],
        [0, 2, 255, 255, 255, 255], (5, 5)),
    // UI 14: carriers OP1,OP3; OP2->OP1, OP4->OP3, OP5->OP4, OP6->OP4; fb OP6
    alg([[0, 1, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 1, 0, 0],
         [0, 0, 0, 0, 1, 1],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0]],
        [0, 2, 255, 255, 255, 255], (5, 5)),
    // UI 15: same routing as UI 14, feedback on OP2
    alg([[0, 1, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 1, 0, 0],
         [0, 0, 0, 0, 1, 1],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0]],
        [0, 2, 255, 255, 255, 255], (1, 1)),
    // UI 16 (pure FM tower): carrier OP1; OP2->OP1, OP3->OP2, OP5->OP4,
    // OP4->OP3, OP6->OP5; feedback OP6
    alg([[0, 1, 1, 0, 1, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 1, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 0]],
        [0, 255, 255, 255, 255, 255], (5, 5)),
    // UI 17: same routing as UI 16, feedback on OP2
    alg([[0, 1, 1, 0, 1, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 1, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 0]],
        [0, 255, 255, 255, 255, 255], (1, 1)),
    // UI 18 (pure FM tower): carrier OP1; OP2->OP1, OP3->OP1, OP4->OP1,
    // OP5->OP4, OP6->OP5; feedback OP3
    alg([[0, 1, 1, 1, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 1, 0],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 0]],
        [0, 255, 255, 255, 255, 255], (2, 2)),
    // UI 19: carriers OP1,OP4,OP5; OP2->OP1, OP3->OP2, OP6->OP4, OP6->OP5; fb OP6
    alg([[0, 1, 0, 0, 0, 0],
         [0, 0, 1, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 0]],
        [0, 3, 4, 255, 255, 255], (5, 5)),
    // UI 20: carriers OP1,OP2,OP4; OP3->OP1, OP3->OP2, OP5->OP4, OP6->OP4; fb OP3
    alg([[0, 0, 1, 0, 0, 0],
         [0, 0, 1, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 1, 1],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0]],
        [0, 1, 3, 255, 255, 255], (2, 2)),
    // UI 21: carriers OP1,OP2,OP4,OP5; OP3->OP1, OP3->OP2, OP6->OP4, OP6->OP5; fb OP3
    alg([[0, 0, 1, 0, 0, 0],
         [0, 0, 1, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 0]],
        [0, 1, 3, 4, 255, 255], (2, 2)),
    // UI 22: carriers OP1,OP3,OP4,OP5; OP2->OP1, OP6->OP3, OP6->OP4, OP6->OP5; fb OP6
    alg([[0, 1, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 0]],
        [0, 2, 3, 4, 255, 255], (5, 5)),
    // UI 23: carriers OP1,OP2,OP4,OP5; OP3->OP2, OP6->OP4, OP6->OP5; fb OP6
    alg([[0, 0, 0, 0, 0, 0],
         [0, 0, 1, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 0]],
        [0, 1, 3, 4, 255, 255], (5, 5)),
    // UI 24: carriers OP1..OP5; OP6->OP3, OP6->OP4, OP6->OP5; fb OP6
    alg([[0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 0]],
        [0, 1, 2, 3, 4, 255], (5, 5)),
    // UI 25: carriers OP1..OP5; OP6->OP4, OP6->OP5; fb OP6
    alg([[0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 0]],
        [0, 1, 2, 3, 4, 255], (5, 5)),
    // UI 26: carriers OP1,OP2,OP4; OP3->OP2, OP5->OP4, OP6->OP4; fb OP6
    alg([[0, 0, 0, 0, 0, 0],
         [0, 0, 1, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 1, 1],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0]],
        [0, 1, 3, 255, 255, 255], (5, 5)),
    // UI 27: same routing as UI 26, feedback on OP3
    alg([[0, 0, 0, 0, 0, 0],
         [0, 0, 1, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 1, 1],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0]],
        [0, 1, 3, 255, 255, 255], (2, 2)),
    // UI 28: carriers OP1,OP3,OP6; OP2->OP1, OP4->OP3, OP5->OP4; fb OP5
    alg([[0, 1, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 1, 0, 0],
         [0, 0, 0, 0, 1, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0]],
        [0, 2, 5, 255, 255, 255], (4, 4)),
    // UI 29: carriers OP1,OP2,OP3,OP5; OP4->OP3, OP6->OP5; fb OP6
    alg([[0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 1, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 0]],
        [0, 1, 2, 4, 255, 255], (5, 5)),
    // UI 30: carriers OP1,OP2,OP3,OP6; OP4->OP3, OP5->OP4; fb OP5
    alg([[0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 1, 0, 0],
         [0, 0, 0, 0, 1, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0]],
        [0, 1, 2, 5, 255, 255], (4, 4)),
    // UI 31: carriers OP1..OP5; OP6->OP5; fb OP6
    alg([[0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 1],
         [0, 0, 0, 0, 0, 0]],
        [0, 1, 2, 3, 4, 255], (5, 5)),
    // UI 32: pure additive — all six operators are carriers, no modulation
    alg([[0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0],
         [0, 0, 0, 0, 0, 0]],
        [0, 1, 2, 3, 4, 5], (5, 5)),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_algorithms_valid() {
        for (i, a) in ALGORITHMS.iter().enumerate() {
            assert!(a.is_valid(), "algorithm {} is invalid: {:?}", i + 1, a);
        }
    }

    #[test]
    fn order_respects_dependencies() {
        for (i, a) in ALGORITHMS.iter().enumerate() {
            let mut pos = [0usize; 6];
            for (p, &o) in a.order.iter().enumerate() {
                pos[o as usize] = p;
            }
            for j in 0..6 {
                for i2 in 0..6 {
                    if a.mod_matrix[i2][j] {
                        assert!(
                            pos[j] < pos[i2],
                            "algorithm {}: op {} must be evaluated before op {}",
                            i + 1,
                            j + 1,
                            i2 + 1
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn carrier_counts_match_dexed() {
        assert_eq!(ALGORITHMS[0].carrier_count(), 2); // UI 1: OP1, OP3
        assert_eq!(ALGORITHMS[15].carrier_count(), 1); // UI 16: pure FM tower
        assert_eq!(ALGORITHMS[21].carrier_count(), 4); // UI 22
        assert_eq!(ALGORITHMS[31].carrier_count(), 6); // UI 32: additive
    }

    #[test]
    fn cross_feedback_algorithms() {
        // UI 4 (idx 3): OP4 -> OP6; UI 6 (idx 5): OP5 -> OP6.
        assert_eq!((ALGORITHMS[3].fb_src, ALGORITHMS[3].fb_dst), (3, 5));
        assert_eq!((ALGORITHMS[5].fb_src, ALGORITHMS[5].fb_dst), (4, 5));
        // All others: self-feedback.
        for (i, a) in ALGORITHMS.iter().enumerate() {
            if i != 3 && i != 5 {
                assert_eq!(a.fb_src, a.fb_dst, "algorithm {} should be self-feedback", i + 1);
            }
        }
    }

    #[test]
    fn multi_target_modulation_present() {
        // UI 22 (idx 21): OP6 modulates OP3, OP4 and OP5.
        let a = ALGORITHMS[21];
        assert!(a.mod_matrix[2][5] && a.mod_matrix[3][5] && a.mod_matrix[4][5]);
    }
}