//! Running totals that follow a change of one value in logarithmic time.

/// Counts in a row with the sums of their leading parts, kept as a Fenwick
/// tree: finding a sum, changing a count and finding where a sum is
/// reached all take time in the order of the logarithm of the length.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Fenwick {
    /// Entry `i`, counting from 1, is the sum of the `i & -i` counts that
    /// end at the `i`-th; entry 0 stays unused.
    tree: Vec<usize>,
    total: usize,
}

impl Fenwick {
    /// The tree of `counts`, built in one pass over them.
    pub(crate) fn new(counts: impl IntoIterator<Item = usize>) -> Self {
        let mut tree = vec![0];
        tree.extend(counts);
        let total = tree.iter().sum();
        for at in 1..tree.len() {
            let parent = at + at.isolate_lowest_one();
            if parent < tree.len() {
                tree[parent] += tree[at];
            }
        }
        Self { tree, total }
    }

    /// How many counts there are.
    pub(crate) fn len(&self) -> usize {
        self.tree.len() - 1
    }

    /// The sum of all counts.
    pub(crate) fn total(&self) -> usize {
        self.total
    }

    /// The sum of the first `count` counts, or of all when there are fewer.
    pub(crate) fn sum(&self, count: usize) -> usize {
        let mut at = count.min(self.len());
        let mut sum = 0;
        while at > 0 {
            sum += self.tree[at];
            at -= at.isolate_lowest_one();
        }
        sum
    }

    /// The count at `index`.
    pub(crate) fn get(&self, index: usize) -> usize {
        self.sum(index + 1) - self.sum(index)
    }

    /// Makes the count at `index` `count`, which is `old` now. Ignored past
    /// the end.
    pub(crate) fn set(&mut self, index: usize, old: usize, count: usize) {
        if index >= self.len() {
            return;
        }
        // Wrapping sums come out right when the count shrinks.
        let change = count.wrapping_sub(old);
        self.total = self.total.wrapping_add(change);
        let mut at = index + 1;
        while at < self.tree.len() {
            self.tree[at] = self.tree[at].wrapping_add(change);
            at += at.isolate_lowest_one();
        }
    }

    /// The most leading counts that sum to `target` or less: where a sum
    /// is reached. Counts of zero belong to the part before the next one.
    pub(crate) fn reach(&self, target: usize) -> usize {
        let mut at = 0;
        let mut left = target;
        let mut step = self.len().checked_ilog2().map_or(0, |log| 1 << log);
        while step > 0 {
            let next = at + step;
            if let Some(&sum) = self.tree.get(next).filter(|&&sum| sum <= left) {
                at = next;
                left -= sum;
            }
            step >>= 1;
        }
        at
    }
}

#[cfg(test)]
mod tests {
    use crate::edit_map::testing::Rng;

    use super::*;

    fn counts(rng: &mut Rng, len: usize) -> Vec<usize> {
        // Mostly ones and zeros, as rows of lines that show and are hidden.
        (0..len).map(|_| rng.below(4) % 3).collect()
    }

    /// What `reach` finds the slow way.
    fn slow_reach(counts: &[usize], target: usize) -> usize {
        (0..=counts.len())
            .rev()
            .find(|&count| counts[..count].iter().sum::<usize>() <= target)
            .expect("no counts sum to nothing")
    }

    fn assert_agrees(tree: &Fenwick, counts: &[usize]) {
        assert_eq!(tree.len(), counts.len());
        assert_eq!(tree.total(), counts.iter().sum::<usize>());
        for count in 0..=counts.len() {
            assert_eq!(tree.sum(count), counts[..count].iter().sum::<usize>());
        }
        for target in 0..=tree.total() + 1 {
            assert_eq!(tree.reach(target), slow_reach(counts, target), "{target}");
        }
    }

    #[test]
    fn an_empty_tree_has_nothing_to_sum_or_reach() {
        let tree = Fenwick::new([]);
        assert_eq!(
            (tree.len(), tree.total(), tree.sum(3), tree.reach(5)),
            (0, 0, 0, 0)
        );
    }

    #[test]
    fn sums_and_reaches_agree_with_the_slow_way() {
        let mut rng = Rng::new(0xfe41);
        for len in 0..40 {
            let counts = counts(&mut rng, len);
            assert_agrees(&Fenwick::new(counts.iter().copied()), &counts);
        }
    }

    #[test]
    fn changed_counts_keep_the_sums_right() {
        let mut rng = Rng::new(0xc0de);
        for _ in 0..50 {
            let len = 1 + rng.below(60);
            let mut counts = counts(&mut rng, len);
            let mut tree = Fenwick::new(counts.iter().copied());
            for _ in 0..30 {
                let index = rng.below(len);
                let count = rng.below(5);
                assert_eq!(tree.get(index), counts[index]);
                tree.set(index, counts[index], count);
                counts[index] = count;
            }
            assert_agrees(&tree, &counts);
            assert_eq!(tree, Fenwick::new(counts.iter().copied()));
        }
    }

    #[test]
    fn a_count_past_the_end_is_ignored() {
        let mut tree = Fenwick::new([1, 2]);
        tree.set(2, 0, 9);
        assert_eq!(tree.total(), 3);
    }
}
