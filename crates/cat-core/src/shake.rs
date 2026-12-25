//! Recognize a chain of nearly straight, alternating strokes. Measure each
//! stroke at its furthest point, not where we notice the change of direction.
use crate::{CatAction, motion::Point};
use std::collections::VecDeque;

#[derive(Clone, Debug)]
struct Stroke {
    length: f32,
    duration: f32,
    unit: Point,
    middle: Point,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Shake {
    start: Point,
    peak: Point,
    last: Point,
    start_time: f64,
    peak_time: f64,
    path: f32,
    path_at_peak: f32,
    strokes: VecDeque<Stroke>,
    pub center: Option<Point>,
    pub amplitude: f32,
    pub last_turn: f64,
}

impl Shake {
    pub fn reset(&mut self, pos: Point, now: f64) {
        self.start = pos;
        self.peak = pos;
        self.last = pos;
        self.start_time = now;
        self.peak_time = now;
        self.path = 0.;
        self.strokes.clear();
        self.center = None;
    }

    pub fn push(&mut self, pos: Point, now: f64) -> Option<CatAction> {
        let step = (pos - self.last).len();
        if step < 2.5 {
            return None;
        }
        self.last = pos;
        self.path += step;
        let span = self.peak - self.start;
        let length = span.len();
        let over = (pos - self.peak).dot(span);
        if length < 4. || over >= 0. {
            self.peak = pos;
            self.peak_time = now;
            self.path_at_peak = self.path;
            return None;
        }
        if -over < length * (0.1 * length).max(5.) {
            return None;
        }

        let stroke = Stroke {
            length,
            duration: ((self.peak_time - self.start_time) as f32).max(0.004),
            unit: span * (1. / length),
            middle: (self.start + self.peak) * 0.5,
        };
        self.last_turn = now;
        self.start = self.peak;
        self.start_time = self.peak_time;
        self.peak = pos;
        self.peak_time = now;
        self.path = (pos - self.start).len();
        let straight = self.path_at_peak < length * 1.27 + if length < 32. { 4.5 } else { 1.5 };
        self.path_at_peak = self.path;
        self.center = None;
        if length < 7. || stroke.duration > 0.6 || !straight {
            self.strokes.clear();
            return None;
        }
        if self
            .strokes
            .front()
            .is_some_and(|last| last.unit.dot(stroke.unit) > -0.78)
        {
            self.strokes.clear();
        }
        self.strokes.push_front(stroke);
        self.strokes.truncate(4);
        let chain = self.strokes.make_contiguous();
        if chain.len() >= 2 {
            self.center = Some((chain[0].middle + chain[1].middle) * 0.5);
            self.amplitude = length.max(chain[1].length);
        }
        if chain.len() == 4 {
            let (sum, secs, evenness) = stats(chain);
            if secs <= 1.
                && sum >= 4. * 55.
                && sum / secs >= 1100.
                && evenness >= 0.25
                && chain.iter().all(|s| s.length >= 420. * s.duration)
            {
                return Some(CatAction::SpinFall);
            }
        }
        if chain.len() >= 3 {
            let gentle = &chain[..3];
            let (sum, secs, evenness) = stats(gentle);
            let (recent, time, _) = stats(&gentle[..2]);
            let drift = (gentle[0].middle - gentle[2].middle).len();
            let growing = recent / time > 1.5 * gentle[2].length / gentle[2].duration;
            if gentle
                .iter()
                .all(|s| s.duration >= 0.06 && s.length <= 200.)
                && secs + (now - self.start_time) as f32 >= 0.45
                && secs <= 3. * 0.36
                && (40.0..1100.).contains(&(sum / secs))
                && recent / time < 1100.
                && evenness >= 0.3
                && drift < 1.1 * sum / 3.
                && !growing
            {
                return Some(CatAction::Purr360);
            }
        }
        None
    }
}

fn stats(strokes: &[Stroke]) -> (f32, f32, f32) {
    let (mut length, mut time, mut min, mut max) = (0., 0., f32::MAX, 0f32);
    for s in strokes {
        length += s.length;
        time += s.duration;
        min = min.min(s.length);
        max = max.max(s.length);
    }
    (length, time, min / max)
}
