//! Optimal assignment by the Hungarian method (Kuhn and Munkres, in the shortest augmenting path form with
//! potentials). Rows are assigned to distinct columns so that the total cost is the smallest possible.
//! Complexity is O(n^2 m) for n rows and m columns, which is instant for a reel's 10 to 60 slots.

/// Assigns every row of `cost` to a distinct column and returns the column of each row.
///
/// `cost` must be rectangular with at least as many columns as rows. Costs must be finite. Ties break toward
/// the lower column index, so the result is deterministic.
pub fn solve(cost: &[Vec<f64>]) -> Vec<usize> {
    let n = cost.len();
    if n == 0 {
        return Vec::new();
    }
    let m = cost[0].len();
    assert!(m >= n, "need at least as many columns as rows");
    debug_assert!(cost.iter().all(|r| r.len() == m));

    // 1-indexed, with a virtual row and column 0.
    let inf = f64::INFINITY;
    let mut u = vec![0.0f64; n + 1];
    let mut v = vec![0.0f64; m + 1];
    let mut p = vec![0usize; m + 1]; // p[j] = the row assigned to column j
    let mut way = vec![0usize; m + 1];
    for i in 1..=n {
        p[0] = i;
        let mut j0 = 0usize;
        let mut minv = vec![inf; m + 1];
        let mut used = vec![false; m + 1];
        loop {
            used[j0] = true;
            let i0 = p[j0];
            let mut delta = inf;
            let mut j1 = 0usize;
            for j in 1..=m {
                if used[j] {
                    continue;
                }
                let cur = cost[i0 - 1][j - 1] - u[i0] - v[j];
                if cur < minv[j] {
                    minv[j] = cur;
                    way[j] = j0;
                }
                if minv[j] < delta {
                    delta = minv[j];
                    j1 = j;
                }
            }
            for j in 0..=m {
                if used[j] {
                    u[p[j]] += delta;
                    v[j] -= delta;
                } else {
                    minv[j] -= delta;
                }
            }
            j0 = j1;
            if p[j0] == 0 {
                break;
            }
        }
        loop {
            let j1 = way[j0];
            p[j0] = p[j1];
            j0 = j1;
            if j0 == 0 {
                break;
            }
        }
    }
    let mut row_to_col = vec![0usize; n];
    for j in 1..=m {
        if p[j] != 0 {
            row_to_col[p[j] - 1] = j - 1;
        }
    }
    row_to_col
}

/// Total cost of an assignment.
pub fn total(cost: &[Vec<f64>], assignment: &[usize]) -> f64 {
    assignment.iter().enumerate().map(|(i, &j)| cost[i][j]).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cheapest assignment by trying every permutation of columns.
    fn brute_force(cost: &[Vec<f64>]) -> f64 {
        fn go(cost: &[Vec<f64>], row: usize, used: &mut Vec<bool>, acc: f64, best: &mut f64) {
            if row == cost.len() {
                if acc < *best {
                    *best = acc;
                }
                return;
            }
            for j in 0..cost[0].len() {
                if !used[j] {
                    used[j] = true;
                    go(cost, row + 1, used, acc + cost[row][j], best);
                    used[j] = false;
                }
            }
        }
        let mut best = f64::INFINITY;
        go(cost, 0, &mut vec![false; cost[0].len()], 0.0, &mut best);
        best
    }

    /// Small deterministic generator so the tests need no extra crate and never flake.
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((self.0 >> 33) as f64) / (1u64 << 31) as f64
        }
    }

    #[test]
    fn a_known_three_by_three() {
        let c = vec![vec![4.0, 1.0, 3.0], vec![2.0, 0.0, 5.0], vec![3.0, 2.0, 2.0]];
        let a = solve(&c);
        assert!((total(&c, &a) - 5.0).abs() < 1e-9, "{a:?}");
        assert_eq!(a, vec![1, 0, 2]);
    }

    #[test]
    fn no_rows_and_one_row() {
        assert!(solve(&[]).is_empty());
        assert_eq!(solve(&[vec![3.0, 1.0, 2.0]]), vec![1]);
    }

    #[test]
    fn matches_brute_force_on_random_square_and_rectangular_matrices() {
        let mut g = Lcg(7);
        for (n, m) in [(4, 4), (6, 6), (5, 7), (3, 8), (7, 7), (6, 9)] {
            for _ in 0..12 {
                let c: Vec<Vec<f64>> = (0..n).map(|_| (0..m).map(|_| g.next()).collect()).collect();
                let a = solve(&c);
                let mut cols = a.clone();
                cols.sort();
                cols.dedup();
                assert_eq!(cols.len(), n, "columns must be distinct");
                assert!((total(&c, &a) - brute_force(&c)).abs() < 1e-9, "{n}x{m}");
            }
        }
    }

    #[test]
    fn beats_the_greedy_choice() {
        // Greedy gives row 0 its cheapest column (0) and leaves row 1 with a cost of 10. The optimum swaps them.
        let c = vec![vec![1.0, 2.0], vec![1.5, 10.0]];
        let a = solve(&c);
        assert_eq!(a, vec![1, 0]);
        assert!((total(&c, &a) - 3.5).abs() < 1e-9);
    }

    #[test]
    fn equal_costs_are_deterministic() {
        let c = vec![vec![1.0; 4]; 4];
        assert_eq!(solve(&c), solve(&c));
    }

    #[test]
    fn handles_negative_costs() {
        let c = vec![vec![-1.0, -5.0], vec![-4.0, -2.0]];
        let a = solve(&c);
        assert!((total(&c, &a) - (-9.0)).abs() < 1e-9);
    }
}
