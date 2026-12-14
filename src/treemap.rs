//! Squarified treemap layout (Bruls, Huizing & van Wijk): every file gets a rectangle whose
//! area is its share of the folder being shown, kept as close to square as the space allows.
//!
//! Only what can be seen is laid out. Folders too small to show their contents become one block,
//! and a folder's long tail of tiny items is merged into a single "smaller items" block.

use crate::tree::Tree;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn area(&self) -> f32 {
        self.w.max(0.0) * self.h.max(0.0)
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    fn inset(&self, by: f32) -> Rect {
        Rect { x: self.x + by, y: self.y + by, w: self.w - 2.0 * by, h: self.h - 2.0 * by }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileKind {
    /// A folder whose contents are drawn inside it.
    Group,
    /// A file, or a folder too small to open up.
    Block,
    /// The merged tail of a folder's smallest items; `node` is that folder.
    Rest,
}

#[derive(Clone, Copy, Debug)]
pub struct Tile {
    pub rect: Rect,
    pub node: u32,
    /// For a group: the last folder of a run of folders that each hold nothing but the next
    /// (`a\b\c`), drawn as one frame titled with the whole run. Otherwise the same as `node`.
    pub last: u32,
    pub kind: TileKind,
    /// Height of the title strip at the top of a group; 0 when there is no room for one.
    pub header: f32,
    pub depth: u16,
}

/// Height of a folder's title strip.
pub const HEADER: f32 = 17.0;
/// Space between a folder's edge and its contents.
const PAD: f32 = 2.0;
/// A folder narrower or shorter than this is drawn as one block.
const MIN_GROUP_SIDE: f32 = 18.0;
/// Items that would cover less than this many square pixels are merged into the "rest" block.
const MIN_ITEM_AREA: f32 = 20.0;

/// Lay out `root`'s contents inside `area`. Tiles come out parents-first, so drawing them in
/// order paints children over their folder, and the last tile containing a point is the deepest.
pub fn layout(tree: &Tree, root: u32, area: Rect) -> Vec<Tile> {
    let mut tiles = Vec::new();
    if area.w >= 1.0 && area.h >= 1.0 && tree.size(root) > 0 {
        place(tree, root, area, 0, &mut tiles);
    }
    tiles
}

fn place(tree: &Tree, node: u32, rect: Rect, depth: u16, tiles: &mut Vec<Tile>) {
    let children = tree.children(node);
    let openable = tree.is_dir(node) && !children.is_empty() && tree.size(node) > 0 && (depth == 0 || rect.w.min(rect.h) >= MIN_GROUP_SIDE);
    if !openable {
        tiles.push(Tile { rect, node, last: node, kind: TileKind::Block, header: 0.0, depth });
        return;
    }
    // A folder holding only one folder would spend a frame and a title on nothing; fold the run.
    let top = node;
    let mut node = node;
    let mut children = children;
    while depth > 0 && children.len() == 1 && tree.is_dir(children.start) && !tree.children(children.start).is_empty() {
        node = children.start;
        children = tree.children(node);
    }
    // The folder being shown fills the whole map and needs no frame; the ones inside it get a
    // small margin and, when there is room, a title strip.
    let mut inner = rect;
    let mut header = 0.0;
    if depth > 0 {
        inner = rect.inset(PAD);
        if rect.w >= 64.0 && rect.h >= 46.0 {
            header = HEADER;
            inner.y += header;
            inner.h -= header;
        }
    }
    tiles.push(Tile { rect, node: top, last: node, kind: TileKind::Group, header, depth });
    if inner.w < 2.0 || inner.h < 2.0 {
        return;
    }

    // Children are already sorted largest first. Take them until they get too small to see.
    let scale = inner.area() / tree.size(node) as f32;
    let mut items: Vec<(u32, f32)> = Vec::new();
    let mut shown = 0u64;
    for child in children {
        let area = tree.size(child) as f32 * scale;
        if area < MIN_ITEM_AREA {
            break;
        }
        items.push((child, area));
        shown += tree.size(child);
    }
    let rest = (tree.size(node).saturating_sub(shown)) as f32 * scale;
    let has_rest = rest >= 4.0;
    if has_rest {
        items.push((node, rest));
    }
    let rest_index = if has_rest { items.len() - 1 } else { usize::MAX };

    squarify(&items, inner, |index, r| {
        if index == rest_index {
            tiles.push(Tile { rect: r, node, last: node, kind: TileKind::Rest, header: 0.0, depth: depth + 1 });
        } else {
            place(tree, items[index].0, r, depth + 1, tiles);
        }
    });
}

/// Fill `rect` with one rectangle per item, in order, each with the given area.
fn squarify(items: &[(u32, f32)], mut rect: Rect, mut emit: impl FnMut(usize, Rect)) {
    let mut i = 0;
    while i < items.len() {
        let short = rect.w.min(rect.h).max(0.01);
        // Worst aspect ratio in a row of the given total, largest and smallest areas.
        let worst = |sum: f32, max: f32, min: f32| {
            let (s2, sum2) = (short * short, sum * sum);
            (s2 * max / sum2).max(sum2 / (s2 * min))
        };
        let (mut sum, mut max, mut min) = (items[i].1, items[i].1, items[i].1);
        let mut j = i + 1;
        while j < items.len() {
            let a = items[j].1;
            let (nsum, nmax, nmin) = (sum + a, max.max(a), min.min(a));
            if worst(nsum, nmax, nmin) > worst(sum, max, min) {
                break;
            }
            (sum, max, min) = (nsum, nmax, nmin);
            j += 1;
        }
        // The last row takes whatever is left, so rounding never leaves a sliver.
        let last = j == items.len();
        let long = rect.w.max(rect.h);
        let thickness = if last { long } else { (sum / short).min(long) };
        if rect.w >= rect.h {
            // A column on the left, items stacked top to bottom.
            let mut y = rect.y;
            for (k, item) in items.iter().enumerate().take(j).skip(i) {
                let h = if k + 1 == j { rect.y + rect.h - y } else { item.1 / sum * rect.h };
                emit(k, Rect { x: rect.x, y, w: thickness, h });
                y += h;
            }
            rect.x += thickness;
            rect.w -= thickness;
        } else {
            // A strip across the top, items side by side.
            let mut x = rect.x;
            for (k, item) in items.iter().enumerate().take(j).skip(i) {
                let w = if k + 1 == j { rect.x + rect.w - x } else { item.1 / sum * rect.w };
                emit(k, Rect { x, y: rect.y, w, h: thickness });
                x += w;
            }
            rect.y += thickness;
            rect.h -= thickness;
        }
        i = j;
    }
}

/// The deepest tile under a point, if any.
pub fn hit(tiles: &[Tile], x: f32, y: f32) -> Option<&Tile> {
    tiles.iter().rev().find(|t| t.rect.contains(x, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn squarify_fills_the_rectangle_exactly() {
        let items: Vec<(u32, f32)> = [6.0, 6.0, 4.0, 3.0, 2.0, 2.0, 1.0].iter().enumerate().map(|(i, a)| (i as u32, a * 100.0)).collect();
        let rect = Rect { x: 10.0, y: 20.0, w: 60.0, h: 40.0 };
        let mut out = Vec::new();
        squarify(&items, rect, |i, r| out.push((i, r)));
        assert_eq!(out.len(), items.len());
        let total: f32 = out.iter().map(|(_, r)| r.area()).sum();
        assert!((total - rect.area()).abs() < 1.0, "areas sum to {total}");
        for (i, r) in &out {
            assert!(r.x >= rect.x - 0.01 && r.y >= rect.y - 0.01 && r.x + r.w <= rect.x + rect.w + 0.01 && r.y + r.h <= rect.y + rect.h + 0.01, "{r:?} outside");
            assert!((r.area() - items[*i].1).abs() < 2.0, "item {i} has area {} not {}", r.area(), items[*i].1);
        }
        // The textbook example: the two largest end up side by side in the first column.
        assert!(out[0].1.w / out[0].1.h < 2.0 && out[0].1.h / out[0].1.w < 2.0);
    }
}
