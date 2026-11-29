//! Bounded histograms; full successful-present timestamps go to the smoke stream.
use crate::json::Json;
use std::time::Duration;
const BIN_US: u128 = 50;
const BINS: usize = 40002;
pub(super) struct Histogram {
    bins: Vec<u64>,
    count: u64,
    max_us: u128,
}
impl Default for Histogram {
    fn default() -> Self {
        Self {
            bins: vec![0; BINS],
            count: 0,
            max_us: 0,
        }
    }
}
impl Histogram {
    pub(super) fn record(&mut self, d: Duration) {
        let us = d.as_micros();
        let i = usize::try_from(us / BIN_US)
            .unwrap_or(BINS - 1)
            .min(BINS - 1);
        if let Some(bin) = self.bins.get_mut(i) {
            *bin = bin.saturating_add(1);
        }
        self.count = self.count.saturating_add(1);
        self.max_us = self.max_us.max(us);
    }
    fn percentile(&self, p: u64) -> Json {
        if self.count == 0 {
            return Json::Null;
        }
        let target = (self.count.saturating_mul(p).saturating_add(99)) / 100;
        let mut n = 0;
        for (i, &count) in self.bins.iter().enumerate() {
            n += count;
            if n >= target {
                return Json::F64(if i == BINS - 1 {
                    self.max_us as f64 / 1000.0
                } else {
                    ((i as u128 + 1) * BIN_US) as f64 / 1000.0
                });
            }
        }
        Json::Null
    }
    pub(super) fn json(&self) -> Json {
        Json::obj([
            ("samples", self.count.into()),
            ("bin_width_us", (BIN_US as u64).into()),
            ("p50_ms_upper", self.percentile(50)),
            ("p95_ms_upper", self.percentile(95)),
            ("p99_ms_upper", self.percentile(99)),
            ("max_ms", Json::F64(self.max_us as f64 / 1000.0)),
        ])
    }
}
