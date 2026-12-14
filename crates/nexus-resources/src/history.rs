//! The last minutes of samples, per session: the Resources page's sparklines and its "CPU, last minute" figure. It
//! lives only while the page is open, so it holds the page's own samples and never reads the log.

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use crate::breakdown::{Metric, Usage};

/// How far back the sparklines reach.
pub const WINDOW: Duration = Duration::from_secs(10 * 60);
/// The span of the CPU figure.
pub const MINUTE: Duration = Duration::from_secs(60);

/// One sample's numbers: the computer's CPU, and each session's use with its subsessions rolled up.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Point {
    /// Unix time in milliseconds.
    pub t: u64,
    /// Percent of all CPUs busy.
    pub cpu_busy: f32,
    pub sessions: HashMap<String, Usage>,
}

/// Samples over the last [`WINDOW`], oldest first.
#[derive(Clone, Debug, Default)]
pub struct History {
    points: VecDeque<Point>,
}

impl History {
    /// Adds a sample and forgets those older than [`WINDOW`] before it. A sample older than the last is ignored (the
    /// clock moved back).
    pub fn push(&mut self, point: Point) {
        if self.points.back().is_some_and(|last| point.t < last.t) {
            return;
        }
        let since = point.t.saturating_sub(WINDOW.as_millis() as u64);
        self.points.push_back(point);
        while self.points.front().is_some_and(|first| first.t < since) {
            self.points.pop_front();
        }
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// The session's values by `metric`, oldest first, one per sample: 0 where it had no process.
    pub fn series(&self, session: &str, metric: Metric) -> Vec<f64> {
        self.points
            .iter()
            .map(|point| point.sessions.get(session).map_or(0.0, |usage| usage.value(metric)))
            .collect()
    }

    /// The computer's CPU over the last [`MINUTE`], averaged: percent of all CPUs. None before any sample.
    pub fn cpu_last_minute(&self) -> Option<f32> {
        let last = self.points.back()?.t;
        let since = last.saturating_sub(MINUTE.as_millis() as u64);
        let recent: Vec<f32> = self
            .points
            .iter()
            .filter(|point| point.t >= since)
            .map(|point| point.cpu_busy)
            .collect();
        Some(recent.iter().sum::<f32>() / recent.len() as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(t_s: u64, cpu_busy: f32, session_mb: Option<u32>) -> Point {
        Point {
            t: t_s * 1000,
            cpu_busy,
            sessions: session_mb
                .map(|rss_mb| {
                    HashMap::from([(
                        "t_a".to_string(),
                        Usage {
                            rss_mb,
                            ..Usage::default()
                        },
                    )])
                })
                .unwrap_or_default(),
        }
    }

    #[test]
    fn keeps_ten_minutes_and_reads_a_sessions_series() {
        let mut history = History::default();
        for second in (0..=700).step_by(100) {
            history.push(point(second, 10.0, Some(second as u32)));
        }
        // 100..=700: the sample at 0 is more than ten minutes before the last.
        assert_eq!(history.len(), 7);
        history.push(point(800, 10.0, None));
        let series = history.series("t_a", Metric::Memory);
        assert_eq!(series.first(), Some(&200.0));
        assert_eq!(series.last(), Some(&0.0), "no process: zero");
        assert!(history.series("t_other", Metric::Cpu).iter().all(|value| *value == 0.0));
    }

    #[test]
    fn the_cpu_figure_averages_the_last_minute() {
        let mut history = History::default();
        assert_eq!(history.cpu_last_minute(), None);
        history.push(point(0, 90.0, None));
        history.push(point(100, 20.0, None));
        history.push(point(130, 40.0, None));
        assert_eq!(history.cpu_last_minute(), Some(30.0));
        // A sample from before the last is dropped.
        history.push(point(50, 99.0, None));
        assert_eq!(history.len(), 3);
    }
}
