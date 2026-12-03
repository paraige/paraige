//! Prefix tree: longest known prefix of a text (Kotlin `PrefixTrie`).

use std::collections::HashMap;

#[derive(Debug, Default)]
pub struct PrefixTrie<V: Copy> {
    root: Node<V>,
}

#[derive(Debug)]
struct Node<V> {
    children: HashMap<char, Node<V>>,
    value: Option<V>,
}

impl<V> Default for Node<V> {
    fn default() -> Self {
        Node {
            children: HashMap::new(),
            value: None,
        }
    }
}

impl<V: Copy> PrefixTrie<V> {
    /// Adds `key`; an existing value for the same key is replaced.
    pub fn insert(&mut self, key: impl Iterator<Item = char>, value: V) {
        let mut node = &mut self.root;
        for c in key {
            node = node.children.entry(c).or_default();
        }
        node.value = Some(value);
    }

    /// Value of the longest key that starts `input`.
    pub fn longest_prefix(&self, input: impl Iterator<Item = char>) -> Option<V> {
        let mut node = &self.root;
        let mut found = node.value;
        for c in input {
            match node.children.get(&c) {
                Some(child) => {
                    node = child;
                    if node.value.is_some() {
                        found = node.value;
                    }
                }
                None => break,
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn longest_prefix_wins_and_insert_replaces() {
        let mut trie = PrefixTrie::default();
        trie.insert("CB".chars(), 1);
        trie.insert("CB CARREFOUR".chars(), 2);
        assert_eq!(trie.longest_prefix("CB CARREFOUR MARKET".chars()), Some(2));
        assert_eq!(trie.longest_prefix("CB AUCHAN".chars()), Some(1));
        assert_eq!(trie.longest_prefix("VIR".chars()), None);
        trie.insert("CB".chars(), 3);
        assert_eq!(trie.longest_prefix("CB AUCHAN".chars()), Some(3));
    }
}
