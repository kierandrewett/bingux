//! What the readouts show of the records so far (`Metrics.qml`: `ingest`, `armFreshnessTimeout`).

use crate::feed::Message;
use crate::record::{append, point_of};
use crate::sample::{Hardware, Point, Sample};

/// The live readings of the metrics pill and its popup.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Metrics {
    /// A fresh sample arrived in the last 5 seconds (`Metrics.available`).
    pub available: bool,
    pub sample: Option<Sample>,
    /// The hardware and process record of the feed, as it came.
    pub hardware: Option<Hardware>,
    pub history: Vec<Point>,
    /// The time the graphs end at, in milliseconds since the epoch (`chartTime`).
    pub chart_time: i64,
}

impl Metrics {
    /// Writes what the worker said at `now_ms`. `last_sampled` is the `sampledAtMs` of the last sample that counted, which the
    /// caller keeps between calls: two records of one sample count once, so the history has a point for each sample.
    pub fn apply(&mut self, message: Message, last_sampled: &mut Option<i64>, now_ms: i64) {
        match message {
            Message::Down => self.available = false,
            Message::Record(record) => {
                let record = *record;
                if record.sampled_at.is_none() || record.sampled_at != *last_sampled {
                    *last_sampled = record.sampled_at;
                    self.history = append(&self.history, point_of(&record.sample, now_ms));
                    self.sample = Some(record.sample);
                    // Only a new sample is a sign of life: a record that repeats one must not keep a feed that stopped sampling
                    // available (`Metrics.qml`: `ingest` changes nothing for a sample it has).
                    self.available = true;
                    self.chart_time = now_ms;
                }
                if record.hardware.is_some() {
                    self.hardware = record.hardware;
                }
            }
        }
    }

    /// Moves the end of the graphs to `now_ms`, the tick that keeps a quiet feed's lines sliding (`SystemMetrics.qml`: a
    /// two-second timer). `false` when there is no sample yet, so nothing is drawn that would change.
    pub fn advance(&mut self, now_ms: i64) -> bool {
        if self.sample.is_none() {
            return false;
        }
        self.chart_time = now_ms;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::parse;

    fn record(cpu: f64, sampled: Option<i64>) -> Message {
        let extra = sampled.map_or(String::new(), |at| {
            format!(r#","extra":{{"sampledAtMs":{at}}}"#)
        });
        let line = format!(
            r#"{{"protocolVersion":1,"type":"metrics","cpuPercent":{cpu},"memoryTotalBytes":1000,"memoryUsedBytes":500,"networkReceiveBytesPerSecond":null,"networkTransmitBytesPerSecond":null{extra}}}"#
        );
        Message::Record(Box::new(parse(&line).expect("a record")))
    }

    #[test]
    fn a_record_makes_the_feed_available_with_its_sample_and_a_point() {
        let mut metrics = Metrics::default();
        let mut last = None;
        metrics.apply(record(12.0, Some(1)), &mut last, 5_000);
        assert!(metrics.available);
        assert_eq!(metrics.sample.as_ref().and_then(|s| s.cpu), Some(12.0));
        assert_eq!(metrics.history.len(), 1);
        assert_eq!(metrics.history[0].at, 5_000);
        assert_eq!(metrics.chart_time, 5_000);
    }

    #[test]
    fn two_records_of_one_sample_make_one_point() {
        let mut metrics = Metrics::default();
        let mut last = None;
        metrics.apply(record(12.0, Some(1)), &mut last, 5_000);
        metrics.apply(record(99.0, Some(1)), &mut last, 6_000);
        assert_eq!(metrics.history.len(), 1);
        assert_eq!(metrics.sample.as_ref().and_then(|s| s.cpu), Some(12.0));
        assert_eq!(
            metrics.chart_time, 5_000,
            "a repeated sample is no sign of life"
        );
        metrics.apply(record(30.0, Some(2)), &mut last, 7_000);
        assert_eq!(metrics.history.len(), 2);
    }

    #[test]
    fn a_repeated_sample_does_not_make_an_unavailable_feed_available() {
        let mut metrics = Metrics::default();
        let mut last = None;
        metrics.apply(record(12.0, Some(1)), &mut last, 5_000);
        metrics.apply(Message::Down, &mut last, 9_000);
        // The daemon gives a new client its latest record: the same sample as before the gap.
        metrics.apply(record(12.0, Some(1)), &mut last, 9_500);
        assert!(!metrics.available);
        metrics.apply(record(13.0, Some(2)), &mut last, 11_000);
        assert!(metrics.available);
        assert_eq!(metrics.chart_time, 11_000);
    }

    #[test]
    fn a_record_without_a_sample_number_always_counts() {
        let mut metrics = Metrics::default();
        let mut last = None;
        metrics.apply(record(1.0, None), &mut last, 1_000);
        metrics.apply(record(2.0, None), &mut last, 2_000);
        assert_eq!(metrics.history.len(), 2);
    }

    #[test]
    fn down_keeps_the_last_sample_but_says_it_is_unavailable() {
        let mut metrics = Metrics::default();
        let mut last = None;
        metrics.apply(record(12.0, Some(1)), &mut last, 5_000);
        metrics.apply(Message::Down, &mut last, 9_000);
        assert!(!metrics.available);
        assert!(metrics.sample.is_some());
    }

    #[test]
    fn the_tick_moves_the_chart_only_once_there_is_a_sample() {
        let mut metrics = Metrics::default();
        assert!(!metrics.advance(1_000));
        assert_eq!(metrics.chart_time, 0);
        let mut last = None;
        metrics.apply(record(12.0, Some(1)), &mut last, 5_000);
        assert!(metrics.advance(7_000));
        assert_eq!(metrics.chart_time, 7_000);
    }
}
