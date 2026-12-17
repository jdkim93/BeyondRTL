//! Orthogonal obstacle routing in schematic coordinates. Keep successful paths
//! until a terminal moves or a changed obstacle intersects their clearance.
use crate::{canvas, model::Id};
use eframe::egui::{pos2, Pos2, Rect};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BinaryHeap},
};

const CLEAR: f32 = 9.;
const PORT_LEAD: f32 = 12.;
type Key = (Id, Id, [u32; 4]);
#[derive(Default)]
pub struct Router {
    boxes: BTreeMap<Id, Rect>,
    paths: BTreeMap<Key, Option<Vec<Pos2>>>,
}
fn crosses(a: Pos2, b: Pos2, r: Rect) -> bool {
    if a.y == b.y {
        a.y > r.top() && a.y < r.bottom() && a.x.min(b.x) < r.right() && a.x.max(b.x) > r.left()
    } else {
        a.x > r.left() && a.x < r.right() && a.y.min(b.y) < r.bottom() && a.y.max(b.y) > r.top()
    }
}
fn intersects(path: &[Pos2], r: Rect) -> bool {
    path.windows(2).any(|s| crosses(s[0], s[1], r))
}
impl Router {
    pub fn update(&mut self, boxes: BTreeMap<Id, Rect>) {
        if boxes == self.boxes {
            return;
        }
        let changed: Vec<_> = boxes
            .iter()
            .filter(|(id, r)| self.boxes.get(id) != Some(*r))
            .collect();
        self.paths.retain(|(a, b, _), path| {
            self.boxes.get(a) == boxes.get(a)
                && self.boxes.get(b) == boxes.get(b)
                && path
                    .as_ref()
                    .is_some_and(|p| !changed.iter().any(|(_, r)| intersects(p, r.expand(CLEAR))))
        });
        self.boxes = boxes;
    }
    pub fn path(&mut self, ids: (Id, Id), a: Pos2, b: Pos2, lane: Option<f32>) -> Option<&[Pos2]> {
        let key = (
            ids.0,
            ids.1,
            [a.x.to_bits(), a.y.to_bits(), b.x.to_bits(), b.y.to_bits()],
        );
        let boxes = &self.boxes;
        self.paths
            .entry(key)
            .or_insert_with(|| solve(boxes, ids, a, b, lane))
            .as_deref()
    }
    /// Zero represents a free cursor endpoint; project IDs start at one.
    pub fn preview(&self, ids: (Id, Id), a: Pos2, b: Pos2) -> Option<Vec<Pos2>> {
        solve(&self.boxes, ids, a, b, None)
    }
}

fn solve(
    boxes: &BTreeMap<Id, Rect>,
    ids: (Id, Id),
    a: Pos2,
    b: Pos2,
    lane: Option<f32>,
) -> Option<Vec<Pos2>> {
    // Fall back to the original clearance in tight layouts.
    [(CLEAR, PORT_LEAD), (7., 7.)]
        .into_iter()
        .find_map(|(gap, lead)| {
            let channel = (b.x - a.x) * 0.5;
            let lead = if channel >= gap {
                lead.min(channel)
            } else {
                lead
            };
            solve_with_clearance(boxes, ids, a, b, lane, gap, lead)
        })
}

fn solve_with_clearance(
    boxes: &BTreeMap<Id, Rect>,
    ids: (Id, Id),
    a: Pos2,
    b: Pos2,
    lane: Option<f32>,
    gap: f32,
    lead: f32,
) -> Option<Vec<Pos2>> {
    let bounds = |id: Id, pin| {
        boxes
            .get(&id)
            .copied()
            .unwrap_or(Rect::from_min_max(pin, pin))
    };
    let left_exit = boxes.get(&ids.0).is_some_and(|r| a.x == r.left());
    let direct = canvas::route(a, b, 1., lane, Some((bounds(ids.0, a), bounds(ids.1, b))));
    let obstacle = |id, r: Rect| {
        let mut padded = r.expand(gap);
        if id == ids.0 && !left_exit {
            padded.max.x = padded.max.x.max(a.x + lead);
        }
        if id == ids.1 {
            padded.min.x = padded.min.x.min(b.x - lead);
        }
        padded
    };
    let clear = |i: usize, n: usize, p: Pos2, q: Pos2| {
        boxes.iter().all(|(&id, &r)| {
            let exit = id == ids.0
                && i == 0
                && p.y == q.y
                && (if left_exit { q.x <= p.x } else { q.x >= p.x });
            let entry = id == ids.1 && i + 1 == n && p.y == q.y && q.x >= p.x;
            exit || entry || !crosses(p, q, obstacle(id, r))
        })
    };
    if !left_exit
        && direct
            .windows(2)
            .enumerate()
            .all(|(i, s)| clear(i, direct.len() - 1, s[0], s[1]))
    {
        return Some(direct);
    }
    let start = pos2(if left_exit { a.x - lead } else { a.x + lead }, a.y);
    let goal = pos2(b.x - lead, b.y);
    if !clear(0, 3, a, start) || !clear(2, 3, goal, b) {
        return None;
    }
    let obstacles: Vec<_> = boxes.iter().map(|(&id, &r)| obstacle(id, r)).collect();
    let mut p = search(start, goal, &obstacles)?;
    p.insert(0, a);
    p.push(b);
    Some(p)
}
fn axis(start: f32, end: f32, edges: impl Iterator<Item = f32>) -> Vec<f32> {
    let mut v: Vec<_> = [start, end].into_iter().chain(edges).collect();
    v.sort_by(f32::total_cmp);
    v.dedup();
    v
}
fn search(start: Pos2, goal: Pos2, obs: &[Rect]) -> Option<Vec<Pos2>> {
    let xs = axis(
        start.x,
        goal.x,
        obs.iter().flat_map(|r| [r.left(), r.right()]),
    );
    let ys = axis(
        start.y,
        goal.y,
        obs.iter().flat_map(|r| [r.top(), r.bottom()]),
    );
    let w = xs.len();
    let h = ys.len();
    let index = |p: Pos2| {
        ys.binary_search_by(|v| v.total_cmp(&p.y)).unwrap() * w
            + xs.binary_search_by(|v| v.total_cmp(&p.x)).unwrap()
    };
    let at = |i: usize| pos2(xs[i % w], ys[i / w]);
    // Each bit forbids the edge to the right or below a lattice point.
    let mut blocked = vec![0u8; w * h];
    for r in obs {
        let l = xs.partition_point(|x| *x < r.left());
        let t = ys.partition_point(|y| *y < r.top());
        let right = xs.partition_point(|x| *x < r.right());
        let bottom = ys.partition_point(|y| *y < r.bottom());
        for y in t..=bottom {
            for x in l..=right {
                if y > t && y < bottom && x < right {
                    blocked[y * w + x] |= 1;
                }
                if x > l && x < right && y < bottom {
                    blocked[y * w + x] |= 2;
                }
            }
        }
    }
    let mut queue = BinaryHeap::new();
    let mut cost = vec![f32::INFINITY; w * h * 2];
    let mut parent = vec![usize::MAX; cost.len()];
    let first = index(start) * 2;
    let end = index(goal);
    cost[first] = 0.;
    queue.push(Reverse((0u32, first)));
    while let Some(Reverse((_, state))) = queue.pop() {
        let i = state / 2;
        if i == end {
            let mut path = Vec::new();
            let mut k = state;
            loop {
                path.push(at(k / 2));
                if k == first {
                    break;
                }
                k = parent[k];
            }
            path.reverse();
            let mut out: Vec<Pos2> = Vec::new();
            for p in path {
                if let [.., a, b] = out.as_slice() {
                    if (a.x == b.x && b.x == p.x) || (a.y == b.y && b.y == p.y) {
                        out.pop();
                    }
                }
                out.push(p);
            }
            return Some(out);
        }
        let mut visit = |n: usize, dir: usize| {
            let p = at(n);
            let next = n * 2 + dir;
            let g = cost[state] + at(i).distance(p) + if state % 2 == dir { 0. } else { 12. };
            if g < cost[next] {
                cost[next] = g;
                parent[next] = state;
                queue.push(Reverse((
                    (g + (goal.x - p.x).abs() + (goal.y - p.y).abs()).to_bits(),
                    next,
                )));
            }
        };
        if i % w + 1 < w && blocked[i] & 1 == 0 {
            visit(i + 1, 0);
        }
        if i % w > 0 && blocked[i - 1] & 1 == 0 {
            visit(i - 1, 0);
        }
        if i / w + 1 < h && blocked[i] & 2 == 0 {
            visit(i + w, 1);
        }
        if i >= w && blocked[i - w] & 2 == 0 {
            visit(i - w, 1);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::vec2;
    #[test]
    fn detour_keeps_pin_approaches_and_body_margins() {
        let rect = |x, y| Rect::from_min_size(pos2(x, y), vec2(40., 40.));
        let boxes = BTreeMap::from([(1, rect(0., 0.)), (2, rect(250., 30.)), (3, rect(110., 12.))]);
        let a = pos2(40., 20.);
        let b = pos2(250., 50.);
        let path = solve(&boxes, (1, 2), a, b, None).unwrap();
        assert!(path[1].x >= a.x + PORT_LEAD && path[1].y == a.y);
        let before = path[path.len()-2];
        assert!(before.x <= b.x - PORT_LEAD && before.y == b.y);
        assert!(!intersects(&path, boxes[&3].expand(CLEAR)));
    }
    #[test]
    fn reroutes_only_on_collision_and_reports_enclosed_ports() {
        let r = |x, y| Rect::from_min_size(pos2(x, y), vec2(30., 30.));
        let mut boxes = BTreeMap::from([
            (1, r(0., 0.)),
            (2, r(200., 0.)),
            (3, r(75., 50.)),
            (4, r(130., -7.)),
        ]);
        let mut router = Router::default();
        let a = pos2(30., 15.);
        let b = pos2(200., 15.);
        router.update(boxes.clone());
        let old = router.path((1, 2), a, b, None).unwrap().to_vec();
        boxes.insert(3, r(75., 60.));
        router.update(boxes.clone());
        assert_eq!(router.path((1, 2), a, b, None).unwrap(), old);
        let point = old
            .windows(2)
            .find(|p| p[0].x.min(p[1].x) < 95. && p[0].x.max(p[1].x) > 95.)
            .unwrap()[0];
        boxes.insert(3, r(80., point.y - 15.));
        router.update(boxes.clone());
        let new = router.path((1, 2), a, b, None).unwrap();
        assert_ne!(new, old);
        assert!(!intersects(new, boxes[&3]) && !intersects(new, boxes[&4]));
        boxes.insert(3, r(23., 0.));
        router.update(boxes.clone());
        assert!(router.path((1, 2), a, b, None).is_none());
        boxes.remove(&3);
        router.update(boxes);
        assert!(router.path((1, 2), a, b, None).is_some());
    }
}
