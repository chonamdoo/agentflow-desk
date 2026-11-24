use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec::Vec;
use core::cmp::Ordering;
use serde_json::{Map as JsonMap, Value};

#[inline(never)]
fn sort_indices(order: &mut [usize], cmp: &mut dyn FnMut(usize, usize) -> Ordering) {
    let n = order.len();
    let mut scratch = alloc::vec![0usize; n];
    let mut width = 1usize;
    while width < n {
        let mut left = 0usize;
        while left < n {
            let mid = (left + width).min(n);
            let right = (left + width * 2).min(n);
            let (mut i, mut j, mut k) = (left, mid, left);
            while i < mid && j < right {
                if cmp(order[i], order[j]) != Ordering::Greater {
                    scratch[k] = order[i];
                    i += 1;
                } else {
                    scratch[k] = order[j];
                    j += 1;
                }
                k += 1;
            }
            while i < mid {
                scratch[k] = order[i];
                i += 1;
                k += 1;
            }
            while j < right {
                scratch[k] = order[j];
                j += 1;
                k += 1;
            }
            left = right;
        }
        order.copy_from_slice(&scratch);
        width *= 2;
    }
}

pub fn by<T>(slice: &mut [T], cmp: &mut dyn FnMut(&T, &T) -> Ordering) {
    if slice.len() <= 1 {
        return;
    }
    let mut order: Vec<usize> = (0..slice.len()).collect();
    sort_indices(&mut order, &mut |a, b| cmp(&slice[a], &slice[b]));
    for i in 0..order.len() {
        if order[i] == i {
            continue;
        }
        let mut cur = i;
        loop {
            let next = order[cur];
            order[cur] = cur;
            if next == i {
                break;
            }
            slice.swap(cur, next);
            cur = next;
        }
    }
}

pub fn ord<T: Ord>(slice: &mut [T]) {
    by(slice, &mut Ord::cmp);
}

pub fn by_key<T, K: Ord>(slice: &mut [T], mut key: impl FnMut(&T) -> K) {
    by(slice, &mut |a, b| key(a).cmp(&key(b)));
}

pub fn by_depth_desc(dirs: &mut [String]) {
    by(dirs, &mut |a, b| {
        b.matches('/').count().cmp(&a.matches('/').count())
    });
}

pub fn btree_map<K: Ord, V>(iter: impl IntoIterator<Item = (K, V)>) -> BTreeMap<K, V> {
    let mut map = BTreeMap::new();
    for (k, v) in iter {
        map.insert(k, v);
    }
    map
}

pub fn btree_set<T: Ord>(iter: impl IntoIterator<Item = T>) -> BTreeSet<T> {
    let mut set = BTreeSet::new();
    for item in iter {
        set.insert(item);
    }
    set
}

pub fn json_map(iter: impl IntoIterator<Item = (String, Value)>) -> JsonMap<String, Value> {
    let mut map = JsonMap::new();
    for (k, v) in iter {
        map.insert(k, v);
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn preserves_stability_and_handles_cycles() {
        let mut items = vec![(2, "a"), (1, "b"), (2, "c"), (0, "d"), (1, "e"), (2, "f")];
        by(&mut items, &mut |a, b| a.0.cmp(&b.0));
        assert_eq!(
            items,
            vec![(0, "d"), (1, "b"), (1, "e"), (2, "a"), (2, "c"), (2, "f")]
        );
    }

    #[test]
    fn handles_empty_singleton_and_depth_desc() {
        let mut empty: Vec<u32> = Vec::new();
        by(&mut empty, &mut Ord::cmp);
        assert!(empty.is_empty());

        let mut one = vec![7u32];
        by(&mut one, &mut Ord::cmp);
        assert_eq!(one, vec![7]);

        let mut dirs = vec![
            String::from("a"),
            String::from("a/b/c"),
            String::from("x/y"),
            String::from("a/b"),
        ];
        by_depth_desc(&mut dirs);
        assert_eq!(dirs, vec!["a/b/c", "x/y", "a/b", "a"]);
    }

    #[test]
    fn builds_ordered_collections_with_last_write_wins() {
        let map = btree_map([("b", 1), ("a", 2), ("b", 3)]);
        assert_eq!(
            map.into_iter().collect::<Vec<_>>(),
            vec![("a", 2), ("b", 3)]
        );

        let set = btree_set([3, 1, 2, 1]);
        assert_eq!(set.into_iter().collect::<Vec<_>>(), vec![1, 2, 3]);

        let obj = json_map([
            (String::from("b"), Value::from(1)),
            (String::from("a"), Value::from(2)),
            (String::from("b"), Value::from(3)),
        ]);
        assert_eq!(obj["a"], Value::from(2));
        assert_eq!(obj["b"], Value::from(3));
    }
}
