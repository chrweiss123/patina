// SPDX-License-Identifier: GPL-3.0-or-later
//! The recent values of one meter item for the detail card: a ring of time-stamped samples
//! that keeps the last [`SPAN_MS`] and never more than its capacity.

use std::collections::VecDeque;

/// How far back the detail card looks: five minutes.
pub const SPAN_MS: u32 = 300_000;
/// The most samples one item keeps (five minutes at the shortest interval, 0.5 s).
pub const MAX_SAMPLES: usize = 600;

/// One sample: milliseconds since the sampler started, the value and (for network and disk)
/// the second value (`NaN` where there is none).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub t_ms: u32,
    pub value: f32,
    pub second: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ring {
    points: VecDeque<Point>,
}

impl Ring {
    /// Adds a sample at `t_ms` and drops what is older than the span or beyond the capacity.
    pub fn push(&mut self, t_ms: u32, value: f32, second: Option<f32>) {
        if !value.is_finite() {
            return;
        }
        self.points.push_back(Point {
            t_ms,
            value,
            second: second.filter(|v| v.is_finite()).unwrap_or(f32::NAN),
        });
        while self.points.len() > MAX_SAMPLES
            || self
                .points
                .front()
                .is_some_and(|p| t_ms.saturating_sub(p.t_ms) > SPAN_MS)
        {
            self.points.pop_front();
        }
    }

    pub fn points(&self) -> impl Iterator<Item = &Point> {
        self.points.iter()
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// Smallest and largest value (both series), if there is any.
    pub fn range(&self) -> Option<(f32, f32)> {
        self.points
            .iter()
            .flat_map(|p| [p.value, p.second])
            .filter(|v| v.is_finite())
            .fold(None, |range, v| match range {
                None => Some((v, v)),
                Some((low, high)) => Some((v.min(low), v.max(high))),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_keeps_the_span_and_the_capacity() {
        let mut ring = Ring::default();
        for i in 0..1000u32 {
            ring.push(i * 100, i as f32, None);
        }
        // 100 ms apart: the capacity is the limit.
        assert_eq!(ring.len(), MAX_SAMPLES);
        let mut ring = Ring::default();
        for i in 0..200u32 {
            ring.push(i * 5000, 1.0, Some(2.0));
        }
        // 5 s apart: five minutes are 61 samples (both ends included).
        assert_eq!(ring.len(), 61);
        assert_eq!(ring.range(), Some((1.0, 2.0)));
        ring.push(1_000_000_000, f32::NAN, None);
        assert_eq!(ring.len(), 61, "no value, no sample");
        assert_eq!(Ring::default().range(), None);
    }
}
