use pira_core::{classify::Category, compare, scan};
use std::{cmp::Ordering, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FileColumn {
    Path,
    Type,
    Category,
    Size,
    Modified,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CompareColumn {
    Path,
    Status,
    Sizes,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Direction {
    Original,
    Ascending,
    Descending,
}

impl Direction {
    fn reverse(self) -> Self {
        match self {
            Self::Original => Self::Original,
            Self::Ascending => Self::Descending,
            Self::Descending => Self::Ascending,
        }
    }

    fn apply(self, ordering: Ordering) -> Ordering {
        match self {
            Self::Original => Ordering::Equal,
            Self::Ascending => ordering,
            Self::Descending => ordering.reverse(),
        }
    }
}

pub struct TableOrder<C> {
    pub column: C,
    pub direction: Direction,
    pub pending: bool,
    indices: Option<Arc<Vec<usize>>>,
}

impl<C: Copy + Eq> TableOrder<C> {
    pub fn new(column: C, direction: Direction) -> Self {
        Self {
            column,
            direction,
            pending: false,
            indices: None,
        }
    }

    pub fn next_direction(&self, column: C, initial: Direction) -> Direction {
        if self.column != column || self.direction == Direction::Original {
            initial
        } else if self.direction == initial {
            initial.reverse()
        } else {
            Direction::Original
        }
    }

    pub fn visible_index(&self, index: usize) -> Option<usize> {
        match &self.indices {
            Some(indices) => indices.get(index).copied(),
            None => Some(index),
        }
    }

    pub fn indices(&self) -> Option<Arc<Vec<usize>>> {
        self.indices.clone()
    }

    pub fn visible_len(&self, total: usize) -> usize {
        self.indices.as_ref().map_or(total, |indices| indices.len())
    }

    pub fn apply(&mut self, column: C, direction: Direction, indices: Vec<usize>) {
        self.column = column;
        self.direction = direction;
        self.pending = false;
        self.indices = Some(Arc::new(indices));
    }
}

pub fn category_label(category: Category) -> &'static str {
    match category {
        Category::Archive => "Archive",
        Category::Audio => "Audio",
        Category::Document => "Document",
        Category::Executable => "Executable",
        Category::Image => "Image",
        Category::Other => "Other",
        Category::Source => "Source",
        Category::Temporary => "Temporary",
        Category::Video => "Video",
        Category::AiModel => "AI model formats",
        Category::Compiled => "Compiled files",
        Category::Font => "Fonts",
        Category::Data => "Databases & records",
        Category::DiskImage => "Disk images",
    }
}

pub fn difference_label(difference: &compare::Difference) -> &'static str {
    match difference {
        compare::Difference::LeftOnly => "First only",
        compare::Difference::RightOnly => "Second only",
        compare::Difference::SizeChanged => "Size differs",
        compare::Difference::SameSizeUnverified => "Same size, unverified",
    }
}

fn compare_sizes(a: Option<u64>, b: Option<u64>, direction: Direction) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => direction.apply(a.cmp(&b)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

// Match real filename suffixes, not inferred categories. Comparing encoded
// bytes with ASCII folding keeps non-UTF-8 names distinct and avoids allocations.
pub fn compare_extension(a: &std::path::Path, b: &std::path::Path) -> Ordering {
    match (
        a.extension().filter(|ext| !ext.is_empty()),
        b.extension().filter(|ext| !ext.is_empty()),
    ) {
        (Some(a), Some(b)) => a
            .as_encoded_bytes()
            .iter()
            .map(u8::to_ascii_lowercase)
            .cmp(b.as_encoded_bytes().iter().map(u8::to_ascii_lowercase)),
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

pub fn extension_label(path: &std::path::Path) -> String {
    path.extension().filter(|ext| !ext.is_empty()).map_or_else(
        || "—".to_owned(),
        |ext| {
            format!(
                ".{}",
                crate::typography::path_label(std::path::Path::new(ext))
            )
        },
    )
}

pub fn sort_files(rows: &[scan::Entry], column: FileColumn, direction: Direction) -> Vec<usize> {
    let mut indices: Vec<_> = (0..rows.len()).collect();
    sort_file_subset(rows, &mut indices, column, direction);
    indices
}

pub fn sort_file_subset(
    rows: &[scan::Entry],
    indices: &mut [usize],
    column: FileColumn,
    direction: Direction,
) {
    if direction == Direction::Original {
        indices.sort_unstable();
        return;
    }
    indices.sort_unstable_by(|&i, &j| {
        let (a, b) = (&rows[i], &rows[j]);
        match column {
            FileColumn::Path => direction.apply(a.path.cmp(&b.path)),
            FileColumn::Type => direction.apply(compare_extension(&a.path, &b.path)),
            FileColumn::Category => {
                direction.apply(category_label(a.category).cmp(category_label(b.category)))
            }
            FileColumn::Size => direction.apply(a.bytes.cmp(&b.bytes)),
            FileColumn::Modified => compare_sizes(a.modified_secs, b.modified_secs, direction),
        }
        .then_with(|| a.path.cmp(&b.path))
        .then_with(|| i.cmp(&j))
    });
}

/// Select and sort indices off the UI thread, never opening either folder again.
pub fn sort_comparison(
    rows: &[compare::Entry],
    column: CompareColumn,
    direction: Direction,
    filter: Option<compare::Difference>,
) -> Vec<usize> {
    let mut indices: Vec<_> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| filter.is_none_or(|status| row.difference == status))
        .map(|(index, _)| index)
        .collect();
    if direction == Direction::Original {
        return indices;
    }
    indices.sort_unstable_by(|&i, &j| {
        let (a, b) = (&rows[i], &rows[j]);
        match column {
            CompareColumn::Path => direction.apply(a.relative_path.cmp(&b.relative_path)),
            CompareColumn::Status => direction
                .apply(difference_label(&a.difference).cmp(difference_label(&b.difference))),
            CompareColumn::Sizes => compare_sizes(a.left_bytes, b.left_bytes, direction)
                .then_with(|| compare_sizes(a.right_bytes, b.right_bytes, direction)),
        }
        .then_with(|| a.relative_path.cmp(&b.relative_path))
        .then_with(|| i.cmp(&j))
    });
    indices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_sizes_are_numeric_and_ties_use_path() {
        let row = |path: &str, bytes, category| scan::Entry {
            #[cfg(target_os = "linux")]
            preview_stamp: None,
            #[cfg(target_os = "linux")]
            indexed_identity: None,
            path: path.into(),
            bytes,
            allocated: None,
            modified_secs: None,
            category,
        };
        let mut rows = [
            row("z", 2, Category::Image),
            row("b", 10, Category::Archive),
            row("a", 2, Category::Image),
        ];
        rows[0].modified_secs = Some(10);
        rows[2].modified_secs = Some(20);
        assert_eq!(
            sort_files(&rows, FileColumn::Size, Direction::Ascending),
            [2, 0, 1]
        );
        assert_eq!(
            sort_files(&rows, FileColumn::Size, Direction::Descending),
            [1, 2, 0]
        );
        assert_eq!(
            sort_files(&rows, FileColumn::Category, Direction::Ascending),
            [1, 2, 0]
        );
        assert_eq!(
            sort_files(&rows, FileColumn::Path, Direction::Descending),
            [0, 1, 2]
        );
        assert_eq!(
            sort_files(&rows, FileColumn::Modified, Direction::Ascending),
            [0, 2, 1]
        );
        assert_eq!(
            sort_files(&rows, FileColumn::Modified, Direction::Descending),
            [2, 0, 1]
        );
        assert_eq!(
            sort_files(&rows, FileColumn::Modified, Direction::Original),
            [0, 1, 2]
        );
        let mut subset = [2, 0];
        sort_file_subset(
            &rows,
            &mut subset,
            FileColumn::Modified,
            Direction::Original,
        );
        assert_eq!(subset, [0, 2]);
        rows[0].modified_secs = Some(20);
        for direction in [Direction::Ascending, Direction::Descending] {
            assert_eq!(
                sort_files(&rows, FileColumn::Modified, direction),
                [2, 0, 1]
            );
        }
    }

    #[test]
    fn extension_sort_is_case_insensitive_and_preserves_folder_dots_and_no_extension() {
        use std::path::Path;
        assert_eq!(
            compare_extension(Path::new("folder.x/a.TXT"), Path::new("b.txt")),
            Ordering::Equal
        );
        assert_eq!(
            compare_extension(Path::new(".gitignore"), Path::new("b.txt")),
            Ordering::Less
        );
        assert_eq!(
            compare_extension(Path::new("a.png"), Path::new("b.TXT")),
            Ordering::Less
        );
        assert_eq!(extension_label(Path::new("folder.x/README")), "—");
        let rows = ["z.TXT", "a.png", "b.txt", "README"].map(|path| scan::Entry {
            #[cfg(target_os = "linux")]
            preview_stamp: None,
            #[cfg(target_os = "linux")]
            indexed_identity: None,
            path: path.into(),
            bytes: 1,
            allocated: None,
            modified_secs: None,
            category: Category::Other,
        });
        assert_eq!(
            sort_files(&rows, FileColumn::Type, Direction::Ascending),
            [3, 1, 2, 0]
        );
        assert_eq!(
            sort_files(&rows, FileColumn::Type, Direction::Descending),
            [2, 0, 1, 3]
        );
        assert_eq!(
            sort_files(&rows, FileColumn::Type, Direction::Original),
            [0, 1, 2, 3]
        );
    }

    #[test]
    fn compared_sizes_use_both_sides_and_keep_missing_last() {
        use compare::Difference::*;
        let row = |path: &str, left_bytes, right_bytes, difference| compare::Entry {
            relative_path: path.into(),
            left_bytes,
            right_bytes,
            difference,
        };
        let rows = [
            row("a", None, Some(20), RightOnly),
            row("b", Some(3), Some(10), SizeChanged),
            row("c", Some(3), None, LeftOnly),
            row("d", Some(3), Some(2), SizeChanged),
        ];
        assert_eq!(
            sort_comparison(&rows, CompareColumn::Sizes, Direction::Ascending, None),
            [3, 1, 2, 0]
        );
        assert_eq!(
            sort_comparison(&rows, CompareColumn::Sizes, Direction::Descending, None),
            [1, 3, 2, 0]
        );
        assert_eq!(
            sort_comparison(&rows, CompareColumn::Status, Direction::Ascending, None),
            [2, 0, 1, 3]
        );
        assert_eq!(
            sort_comparison(
                &rows,
                CompareColumn::Sizes,
                Direction::Ascending,
                Some(SizeChanged)
            ),
            [3, 1]
        );
        assert_eq!(
            sort_comparison(
                &rows,
                CompareColumn::Sizes,
                Direction::Descending,
                Some(SizeChanged)
            ),
            [1, 3]
        );
        assert_eq!(
            sort_comparison(
                &rows,
                CompareColumn::Path,
                Direction::Ascending,
                Some(RightOnly)
            ),
            [0]
        );
        assert!(
            sort_comparison(
                &rows,
                CompareColumn::Path,
                Direction::Ascending,
                Some(SameSizeUnverified)
            )
            .is_empty()
        );
    }

    #[test]
    fn repeated_header_toggles_and_uses_the_new_index_mapping() {
        let mut order = TableOrder::new(FileColumn::Size, Direction::Descending);
        assert_eq!(order.visible_index(0), Some(0));
        let direction = order.next_direction(FileColumn::Size, Direction::Descending);
        assert_eq!(direction, Direction::Ascending);
        order.apply(FileColumn::Size, direction, vec![2, 0, 1]);
        assert_eq!(order.visible_index(0), Some(2));
        assert_eq!(order.visible_index(3), None);
        assert_eq!(
            order.next_direction(FileColumn::Size, Direction::Descending),
            Direction::Original
        );
        order.apply(FileColumn::Size, Direction::Original, vec![0, 1, 2]);
        assert_eq!(order.visible_index(0), Some(0));
        assert_eq!(
            order.next_direction(FileColumn::Size, Direction::Descending),
            Direction::Descending
        );
        assert_eq!(
            order.next_direction(FileColumn::Path, Direction::Ascending),
            Direction::Ascending
        );
    }
}
