//! Lines of text that were recognized, in the order that they are read, for highlighters that follow them.

/// Left, top, width and height, all in one unit.
pub type Area = [f64; 4];

/// Pieces of one line are not further apart than this many times its height.
const GAP: f64 = 1.0;
/// Lines of one paragraph are not further apart than this many times their height.
const LEADING: f64 = 1.2;
/// The size of the letters changes less than this in a paragraph.
const ALIKE: f64 = 1.5;
/// How far beside a line, in shares of its height, a press is still on it.
const NEAR: f64 = 0.25;

fn over(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((a[0] + a[1]).min(b[0] + b[1]) - a[0].max(b[0])).max(0.0)
}

fn across(a: Area) -> [f64; 2] {
    [a[0], a[2]]
}

fn down(a: Area) -> [f64; 2] {
    [a[1], a[3]]
}

/// Whether two are beside each other, as in the same line or in two columns.
fn beside(a: Area, b: Area) -> bool {
    over(down(a), down(b)) > a[3].min(b[3]) * 0.5
}

fn both(a: Area, b: Area) -> Area {
    let (x, y) = (a[0].min(b[0]), a[1].min(b[1]));
    [x, y, (a[0] + a[2]).max(b[0] + b[2]) - x, (a[1] + a[3]).max(b[1] + b[3]) - y]
}

/// The paragraphs that these lines make, each from its first line to its last. Two columns are never in one.
pub fn blocks(mut lines: Vec<Area>) -> Vec<Vec<Area>> {
    lines.retain(|l| l.iter().all(|n| n.is_finite()) && l[2] > 0.0 && l[3] > 0.0);
    lines.sort_by(|a, b| a[0].total_cmp(&b[0]));
    // A line can come in pieces.
    let mut whole: Vec<Area> = Vec::new();
    for l in lines {
        let near = |w: &&mut Area| {
            let high = w[3].min(l[3]);
            beside(**w, l) && w[3].max(l[3]) < high * ALIKE && l[0] - (w[0] + w[2]) < high * GAP
        };
        match whole.iter_mut().find(near) {
            Some(w) => *w = both(*w, l),
            None => whole.push(l),
        }
    }
    whole.sort_by(|a, b| a[1].total_cmp(&b[1]));
    let follows = |a: Area, b: Area| {
        let (low, high) = (a[3].min(b[3]), a[3].max(b[3]));
        b[1] > a[1] && !beside(a, b) && high < low * ALIKE && b[1] - (a[1] + a[3]) < low * LEADING && over(across(a), across(b)) > 0.0
    };
    // One line goes on in one other. Where there are two, a heading stands over columns.
    let next = |i: usize| {
        let mut all = (0..whole.len()).filter(|j| follows(whole[i], whole[*j]));
        let first = all.next()?;
        all.all(|j| !beside(whole[first], whole[j])).then_some(first)
    };
    let after: Vec<Option<usize>> = (0..whole.len()).map(next).collect();
    let mut out: Vec<Vec<Area>> = Vec::new();
    let mut place: Vec<Option<usize>> = vec![None; whole.len()];
    for i in 0..whole.len() {
        let block = place[i].unwrap_or_else(|| {
            out.push(Vec::new());
            out.len() - 1
        });
        out[block].push(whole[i]);
        if let Some(n) = after[i]
            && after.iter().filter(|a| **a == Some(n)).count() == 1
        {
            place[n] = Some(block);
        }
    }
    out
}

/// The paragraph that has a line at a point.
pub fn at(blocks: &[Vec<Area>], [x, y]: [f64; 2]) -> Option<usize> {
    let on = |l: &Area| {
        let near = l[3] * NEAR;
        l[0] - near <= x && x <= l[0] + l[2] + near && l[1] - near <= y && y <= l[1] + l[3] + near
    };
    blocks.iter().position(|b| b.iter().any(on))
}

/// What selecting from one point to another takes: the rest of the first line, those between, and the last one up to the point.
pub fn between(block: &[Area], a: [f64; 2], b: [f64; 2]) -> Vec<Area> {
    let line = |p: [f64; 2]| {
        let away = |l: &Area| (l[1] - p[1]).max(p[1] - l[1] - l[3]).max(0.0);
        (0..block.len()).min_by(|i, j| away(&block[*i]).total_cmp(&away(&block[*j])))
    };
    let (Some(i), Some(j)) = (line(a), line(b)) else { return Vec::new() };
    let [(first, from), (last, to)] = if (i, a[0]) <= (j, b[0]) { [(i, a[0]), (j, b[0])] } else { [(j, b[0]), (i, a[0])] };
    let part = |n: usize| {
        let [x, y, w, h] = block[n];
        let left = if n == first { from.clamp(x, x + w) } else { x };
        let right = if n == last { to.clamp(x, x + w) } else { x + w };
        [left, y, right - left, h]
    };
    (first..=last).map(part).filter(|l| l[2] > 0.0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_make_paragraphs() {
        // A heading over two columns of two lines each, one of which came in two pieces.
        let all = vec![
            [0.0, 0.0, 300.0, 24.0],
            [0.0, 40.0, 60.0, 10.0],
            [64.0, 41.0, 60.0, 10.0],
            [0.0, 54.0, 90.0, 10.0],
            [170.0, 40.0, 120.0, 10.0],
            [170.0, 54.0, 120.0, 10.0],
        ];
        let found = blocks(all);
        let sizes: Vec<usize> = found.iter().map(Vec::len).collect();
        assert_eq!((sizes, found[1][0]), (vec![1, 2, 2], [0.0, 40.0, 124.0, 11.0]));
        assert_eq!((at(&found, [5.0, 58.0]), at(&found, [200.0, 45.0]), at(&found, [150.0, 45.0])), (Some(1), Some(2), None));
    }

    #[test]
    fn columns_of_one_size_stay_apart() {
        let all = vec![[0.0, 0.0, 300.0, 10.0], [0.0, 14.0, 130.0, 10.0], [170.0, 14.0, 130.0, 10.0]];
        assert_eq!(blocks(all).iter().map(Vec::len).collect::<Vec<_>>(), [1, 1, 1]);
    }

    #[test]
    fn a_drag_takes_what_selecting_would() {
        let block = [[0.0, 0.0, 100.0, 10.0], [0.0, 14.0, 80.0, 10.0], [0.0, 28.0, 100.0, 10.0]];
        let down = [[30.0, 0.0, 70.0, 10.0], [0.0, 14.0, 80.0, 10.0], [0.0, 28.0, 40.0, 10.0]];
        assert_eq!(between(&block, [30.0, 5.0], [40.0, 33.0]), down);
        assert_eq!(between(&block, [40.0, 33.0], [30.0, 5.0]), down);
        assert_eq!(between(&block, [60.0, 5.0], [20.0, 6.0]), [[20.0, 0.0, 40.0, 10.0]]);
        assert_eq!(between(&block, [90.0, 18.0], [95.0, 18.0]), [[0.0; 4]; 0]);
    }
}
