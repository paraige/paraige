//! Multiple selection in lists: click, cmd-click (ctrl-click on Windows and Linux), shift-click.

use std::collections::BTreeSet;

/// Selection after a click on `row`: plain click selects that row only; cmd-click adds or
/// removes it; shift-click adds the range from the anchor (last plain or cmd click).
/// Returns the new selection and anchor.
pub fn next_selection<T: Ord + Copy>(
    selection: &BTreeSet<T>,
    anchor: Option<usize>,
    ids: &[T],
    row: usize,
    command: bool,
    shift: bool,
) -> (BTreeSet<T>, Option<usize>) {
    let id = ids[row];
    match (command, shift, anchor) {
        (_, true, Some(anchor)) => {
            let (start, end) = (anchor.min(row), anchor.max(row));
            let mut selection = selection.clone();
            selection.extend(ids[start..=end].iter().copied());
            (selection, Some(anchor))
        }
        (true, _, _) => {
            let mut selection = selection.clone();
            if !selection.remove(&id) {
                selection.insert(id);
            }
            (selection, Some(row))
        }
        _ => (BTreeSet::from([id]), Some(row)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TxId = i64;

    const IDS: [TxId; 5] = [10, 11, 12, 13, 14];

    fn set(ids: &[TxId]) -> BTreeSet<TxId> {
        ids.iter().copied().collect()
    }

    #[test]
    fn plain_click_selects_one_row() {
        let (selection, anchor) = next_selection(&set(&[10, 11]), None, &IDS, 2, false, false);
        assert_eq!(selection, set(&[12]));
        assert_eq!(anchor, Some(2));
    }

    #[test]
    fn command_click_toggles_a_row() {
        let (selection, _) = next_selection(&set(&[10]), Some(0), &IDS, 3, true, false);
        assert_eq!(selection, set(&[10, 13]));
        let (selection, _) = next_selection(&selection, Some(3), &IDS, 0, true, false);
        assert_eq!(selection, set(&[13]));
    }

    #[test]
    fn shift_click_adds_the_range_from_the_anchor() {
        let (selection, anchor) = next_selection(&set(&[11]), Some(1), &IDS, 3, false, true);
        assert_eq!(selection, set(&[11, 12, 13]));
        assert_eq!(anchor, Some(1), "the anchor stays for the next shift-click");
        let (selection, _) = next_selection(&set(&[13]), Some(3), &IDS, 0, false, true);
        assert_eq!(selection, set(&[10, 11, 12, 13]), "upwards too");
    }
}
