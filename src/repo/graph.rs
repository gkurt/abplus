//! The lines beside the history that show which commit comes from which.

use rune::{Color, El, LineCap, Shape, canvas};
use rune_kit::Kit;

use super::ink;
use crate::git::Commit;

/// Lines further right than this aren't drawn.
const MOST: usize = 12;
const STEP: f32 = 12.0;
const COLOURS: [(u32, u32); 8] = [
    (0x2f7bf6, 0x52a9ff),
    (0xc2410c, 0xf59e5b),
    (0x18794e, 0x4cc38a),
    (0x8d3a9c, 0xd19dff),
    (0xcd2b31, 0xff8589),
    (0x0c7792, 0x3dc7dc),
    (0x946800, 0xe2b93b),
    (0x5b5bd6, 0xa5a5ff),
];

/// A line that goes to a lane, or comes from one.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Line {
    lane: usize,
    colour: usize,
}

/// What is beside one commit.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Row {
    lane: usize,
    colour: usize,
    merge: bool,
    /// Lines that go by.
    past: Vec<Line>,
    /// From the commits above that this one is a parent of.
    above: Vec<Line>,
    /// To its own parents.
    below: Vec<Line>,
}

/// Lays the commits out, which come with every parent after its children.
pub fn rows(commits: &[Commit]) -> Vec<Row> {
    // What each lane waits for, with its colour.
    let mut lanes: Vec<Option<(&str, usize)>> = Vec::new();
    let mut colours = 0;
    let free = |lanes: &mut Vec<Option<(&str, usize)>>| {
        lanes.iter().position(Option::is_none).unwrap_or_else(|| {
            lanes.push(None);
            lanes.len() - 1
        })
    };
    let mut out = Vec::with_capacity(commits.len());
    for c in commits {
        let mut row = Row { merge: c.parents.len() > 1, ..Row::default() };
        for (lane, l) in lanes.iter_mut().enumerate() {
            match *l {
                Some((hash, colour)) if hash == c.hash => {
                    row.above.push(Line { lane, colour });
                    *l = None;
                }
                Some((_, colour)) => row.past.push(Line { lane, colour }),
                None => {}
            }
        }
        (row.lane, row.colour) = match row.above.first() {
            Some(l) => (l.lane, l.colour),
            None => {
                colours += 1;
                (free(&mut lanes), colours - 1)
            }
        };
        for (i, parent) in c.parents.iter().enumerate() {
            let waits = lanes.iter().position(|l| l.is_some_and(|(hash, _)| hash == parent));
            let line = match waits {
                Some(lane) => Line { lane, colour: lanes[lane].map_or(0, |l| l.1) },
                None => {
                    // The first parent goes on in the same lane and colour.
                    let lane = if i == 0 { row.lane } else { free(&mut lanes) };
                    let colour = if i == 0 { row.colour } else { colours };
                    colours += usize::from(i > 0);
                    lanes[lane] = Some((parent, colour));
                    Line { lane, colour }
                }
            };
            row.below.push(line);
        }
        while lanes.last().is_some_and(Option::is_none) {
            lanes.pop();
        }
        out.push(row);
    }
    out
}

impl Row {
    fn width(&self) -> f32 {
        let most = self.past.iter().chain(&self.above).chain(&self.below).map(|l| l.lane).chain([self.lane]).max().unwrap_or(0);
        (most.min(MOST) + 1) as f32 * STEP
    }

    pub fn draw(&self, height: f32, back: Color, k: &Kit) -> El {
        let x = |lane: usize| (lane.min(MOST) as f32 + 0.5) * STEP;
        let colour = |c: usize| ink(COLOURS[c % COLOURS.len()], k);
        let (at, middle) = (x(self.lane), height / 2.0);
        // Leaves one lane upright and comes into the other upright.
        let bend = |from: [f32; 2], to: [f32; 2]| -> Vec<[f32; 2]> {
            if from[0] == to[0] {
                return vec![from, to];
            }
            (0..=12)
                .map(|i| {
                    let t = i as f32 / 12.0;
                    let s = t * t * (3.0 - 2.0 * t);
                    [from[0] + (to[0] - from[0]) * s, from[1] + (to[1] - from[1]) * t]
                })
                .collect()
        };
        let mut shape = Shape::new();
        for l in &self.past {
            shape = shape.line([x(l.lane), 0.0], [x(l.lane), height], 1.5, LineCap::Butt, colour(l.colour));
        }
        for l in &self.above {
            shape = shape.stroke_with(bend([x(l.lane), 0.0], [at, middle]), false, 1.5, LineCap::Butt, colour(l.colour));
        }
        for l in &self.below {
            // A line that starts here has the colour of where it goes.
            shape = shape.stroke_with(bend([at, middle], [x(l.lane), height]), false, 1.5, LineCap::Butt, colour(l.colour));
        }
        let ring = |r: f32| -> Vec<[f32; 2]> {
            (0..24).map(|i| (i as f32 / 24.0 * std::f32::consts::TAU).sin_cos()).map(|(s, c)| [at + r * c, middle + r * s]).collect()
        };
        shape = shape.fill(ring(4.5), colour(self.colour));
        if self.merge {
            shape = shape.fill(ring(2.6), back);
        }
        canvas(shape).key("graph").size(self.width(), height).shrink_by(0.0).a11y_hidden()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(hash: &str, parents: &str) -> Commit {
        Commit { hash: hash.into(), parents: parents.split_whitespace().map(str::to_owned).collect(), ..Commit::default() }
    }

    #[test]
    fn a_merge_opens_a_lane_and_its_base_closes_it() {
        // d joins b and c, which both come from a.
        let all = rows(&[commit("d", "b c"), commit("c", "a"), commit("b", "a"), commit("a", "")]);
        let lanes = |l: &[Line]| l.iter().map(|l| l.lane).collect::<Vec<_>>();
        assert_eq!((all[0].lane, all[0].merge, lanes(&all[0].below)), (0, true, vec![0, 1]));
        assert_eq!((all[1].lane, lanes(&all[1].past), lanes(&all[1].above)), (1, vec![0], vec![1]));
        assert_eq!((all[2].lane, lanes(&all[2].below)), (0, vec![1]));
        assert_eq!((all[3].lane, lanes(&all[3].above), all[3].below.len()), (1, vec![1], 0));
        assert_ne!(all[0].below[0].colour, all[0].below[1].colour);
    }

    #[test]
    fn a_free_lane_is_used_again() {
        let all = rows(&[commit("x", "a"), commit("y", "a"), commit("a", ""), commit("z", "")]);
        assert_eq!(all.iter().map(|r| r.lane).collect::<Vec<_>>(), [0, 1, 0, 0]);
        assert_eq!(all[2].above.len(), 1, "y joins the lane that waits for a already");
    }

    #[test]
    fn a_long_history_is_quick() {
        let all: Vec<Commit> = (0..20_000).map(|i| commit(&i.to_string(), &format!("{} {}", i + 1, i + 7))).collect();
        let start = std::time::Instant::now();
        assert_eq!(rows(&all).len(), all.len());
        assert!(start.elapsed().as_secs() < 5);
    }
}
