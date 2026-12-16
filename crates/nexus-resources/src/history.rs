//! The last minutes of samples, per session: the Resources page's sparklines and its CPU numbers. It lives
//! only while the page is open, so it holds the page's own samples and never reads the log.

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use crate::breakdown::{Metric, Usage};

/// How far back the sparklines reach.
pub const WINDOW: Duration = Duration::from_secs(10 * 60);
/// The span the page's CPU numbers average: long enough to read steadily, short enough to follow a build.
pub const CPU_SPAN: Duration = Duration::from_secs(10);

/// One sample's numbers: the computer's CPU, and each session's use with its subsessions rolled up.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Point {
    /// Unix time in milliseconds.
    pub t: u64,
    /// Percent of all CPUs busy.
    pub cpu_busy: f32,
    pub sessions: HashMap<String, Usage>,
}

/// CPU averaged over the last [`CPU_SPAN`]: the computer and its sessions over the same samples, so the two compare.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecentCpu {
    /// Percent of all CPUs busy.
    pub computer: f32,
    /// Each session's use with its subsessions rolled up, in percent of one core.
    pub sessions: HashMap<String, f32>,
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

    /// The CPU over the last [`CPU_SPAN`]. A session counts as 0 in a sample where it had no process. None before any
    /// sample.
    pub fn recent_cpu(&self) -> Option<RecentCpu> {
        let last = self.points.back()?.t;
        let span = CPU_SPAN.as_millis() as u64;
        let mut recent = RecentCpu::default();
        let mut samples = 0.0;
        // A sample covers the time before it, so the one exactly a span ago is out. The last is always in.
        for point in self.points.iter().rev().take_while(|point| last - point.t < span) {
            samples += 1.0;
            recent.computer += point.cpu_busy;
            for (session, usage) in &point.sessions {
                *recent.sessions.entry(session.clone()).or_default() += usage.cpu;
            }
        }
        recent.computer /= samples;
        recent.sessions.values_mut().for_each(|cpu| *cpu /= samples);
        Some(recent)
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
    fn the_computer_and_its_sessions_average_the_same_samples() {
        let busy = |t_s, cpu_busy, cpu: Option<f32>| Point {
            sessions: cpu
                .map(|cpu| {
                    HashMap::from([(
                        "t_a".to_string(),
                        Usage {
                            cpu,
                            ..Usage::default()
                        },
                    )])
                })
                .unwrap_or_default(),
            ..point(t_s, cpu_busy, None)
        };
        let mut history = History::default();
        assert_eq!(history.recent_cpu(), None);
        history.push(busy(90, 99.0, Some(999.0)));
        history.push(busy(92, 50.0, Some(800.0)));
        history.push(busy(100, 10.0, None));
        // The sample at 90 is a whole span old. The session had no process at 100, which counts as 0.
        let recent = history.recent_cpu().expect("samples");
        assert_eq!(recent.computer, 30.0);
        assert_eq!(recent.sessions["t_a"], 400.0);
        // A sample from before the last is dropped.
        history.push(busy(50, 99.0, None));
        assert_eq!(history.len(), 3);
        // Samples further apart than the span: the last stands alone.
        history.push(busy(130, 20.0, Some(100.0)));
        let recent = history.recent_cpu().expect("samples");
        assert_eq!((recent.computer, recent.sessions["t_a"]), (20.0, 100.0));
    }
}
