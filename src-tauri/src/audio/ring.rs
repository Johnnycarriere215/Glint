//! In-memory PCM ring buffer on the QPC timeline.
//!
//! Frames are placed at `round((packet_qpc − origin) × 48000 / 10⁷)`, so a
//! slice requested by QPC time lines up with video captured at the same
//! instant. Gaps (WASAPI loopback delivers nothing while the system is silent)
//! become silence; small timestamp jitter is ignored to avoid clicks.
//! Samples are kept as 16-bit to halve memory for long clip lengths.

pub const RATE: i64 = 48_000;
pub const CH: usize = 2;
/// Re-sync to packet timestamps only when they disagree by more than 5 ms.
const RESYNC_FRAMES: i64 = RATE / 200;

pub struct AudioRing {
    data: Vec<i16>,
    cap: usize,
    origin: Option<i64>,
    write_idx: i64,
    oldest_idx: i64,
}

impl AudioRing {
    pub fn new(seconds: f64) -> Self {
        let cap = ((seconds.max(1.0)) * RATE as f64) as usize;
        AudioRing { data: vec![0; cap * CH], cap, origin: None, write_idx: 0, oldest_idx: 0 }
    }

    pub fn clear(&mut self) {
        self.origin = None;
        self.write_idx = 0;
        self.oldest_idx = 0;
    }

    /// Changes capacity, keeping the newest audio.
    pub fn resize(&mut self, seconds: f64) {
        let cap = ((seconds.max(1.0)) * RATE as f64) as usize;
        if cap == self.cap {
            return;
        }
        let mut next = AudioRing { data: vec![0; cap * CH], cap, origin: self.origin, write_idx: self.write_idx, oldest_idx: self.write_idx };
        let keep_from = (self.write_idx - cap as i64).max(self.oldest_idx);
        for abs in keep_from..self.write_idx {
            let s = (abs.rem_euclid(self.cap as i64) as usize) * CH;
            let d = (abs.rem_euclid(cap as i64) as usize) * CH;
            next.data[d..d + CH].copy_from_slice(&self.data[s..s + CH]);
        }
        next.oldest_idx = keep_from;
        *self = next;
    }

    fn idx_of(&self, qpc: i64) -> i64 {
        let origin = self.origin.unwrap_or(qpc);
        ((qpc - origin) as i128 * RATE as i128 + 5_000_000).div_euclid(10_000_000) as i64
    }

    /// QPC time up to which audio has been written.
    pub fn covered_until(&self) -> Option<i64> {
        self.origin.map(|o| o + (self.write_idx as i128 * 10_000_000 / RATE as i128) as i64)
    }

    /// Appends interleaved stereo frames whose first frame was captured at `qpc`.
    pub fn write(&mut self, frames: &[f32], qpc: Option<i64>) {
        let n = frames.len() / CH;
        if n == 0 {
            return;
        }
        let now = qpc.unwrap_or_else(crate::util::qpc_now_100ns);
        if self.origin.is_none() {
            self.origin = Some(now);
            self.write_idx = 0;
            self.oldest_idx = 0;
        }
        if let Some(q) = qpc {
            let expected = self.idx_of(q);
            let delta = expected - self.write_idx;
            if delta > RESYNC_FRAMES {
                self.zero(self.write_idx, expected);
                self.write_idx = expected;
            } else if delta < -RESYNC_FRAMES {
                self.write_idx = expected;
                self.oldest_idx = self.oldest_idx.min(expected);
            }
        }
        // write (wrapping)
        let mut abs = self.write_idx;
        let mut src = 0usize;
        while src < n {
            let pos = abs.rem_euclid(self.cap as i64) as usize;
            let run = (self.cap - pos).min(n - src);
            for (d, s) in self.data[pos * CH..(pos + run) * CH].iter_mut().zip(&frames[src * CH..(src + run) * CH]) {
                *d = to_i16(*s);
            }
            src += run;
            abs += run as i64;
        }
        self.write_idx = abs;
        self.oldest_idx = self.oldest_idx.max(self.write_idx - self.cap as i64);
    }

    #[allow(clippy::needless_range_loop)]
    fn zero(&mut self, from: i64, to: i64) {
        if to - from >= self.cap as i64 {
            self.data.fill(0);
            return;
        }
        for abs in from..to {
            let p = abs.rem_euclid(self.cap as i64) as usize * CH;
            self.data[p..p + CH].fill(0);
        }
    }

    /// Interleaved stereo for `[start, end)` (QPC), silence where nothing was captured.
    pub fn read(&self, start_qpc: i64, end_qpc: i64, gain: f32) -> Vec<f32> {
        let n = (((end_qpc - start_qpc).max(0) as i128 * RATE as i128 + 5_000_000) / 10_000_000) as usize;
        let mut out = vec![0.0f32; n * CH];
        if self.origin.is_none() {
            return out;
        }
        let s_idx = self.idx_of(start_qpc);
        let lo = s_idx.max(self.oldest_idx);
        let hi = (s_idx + n as i64).min(self.write_idx);
        let mut abs = lo;
        while abs < hi {
            let pos = abs.rem_euclid(self.cap as i64) as usize;
            let run = ((self.cap - pos) as i64).min(hi - abs) as usize;
            let o = (abs - s_idx) as usize * CH;
            for (d, s) in out[o..o + run * CH].iter_mut().zip(&self.data[pos * CH..(pos + run) * CH]) {
                *d = *s as f32 * (gain / 32768.0);
            }
            abs += run as i64;
        }
        out
    }
}

fn to_i16(v: f32) -> i16 {
    (v * 32768.0).round().clamp(-32768.0, 32767.0) as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_by_timestamp_and_fills_gaps() {
        let mut r = AudioRing::new(2.0);
        let t0 = 1_000_000_000i64;
        r.write(&vec![0.25; 480 * CH], Some(t0)); // 10 ms
        // next packet 100 ms later (silence gap)
        r.write(&vec![0.5; 480 * CH], Some(t0 + 1_000_000));
        let out = r.read(t0, t0 + 1_100_000, 1.0);
        assert_eq!(out.len(), 5280 * CH);
        assert_eq!(out[0], 0.25);
        assert_eq!(out[479 * CH], 0.25);
        assert_eq!(out[480 * CH], 0.0);
        assert_eq!(out[4800 * CH], 0.5);
    }

    #[test]
    fn ignores_small_jitter_and_wraps() {
        let mut r = AudioRing::new(1.0);
        let t0 = 5_000_000_000i64;
        let mut t = t0;
        for i in 0..200 {
            let jitter = if i % 2 == 0 { 3_000 } else { -3_000 }; // ±0.3 ms
            r.write(&vec![i as f32 / 256.0; 480 * CH], Some(t + jitter));
            t += 100_000; // 10 ms
        }
        // 2 s written into a 1 s ring: only the last second is readable.
        // Origin is the first packet's (jittered) stamp; sample mid-packet.
        let origin = t0 + 3_000;
        let out = r.read(origin, origin + 20_000_000, 1.0);
        assert_eq!(out[0], 0.0);
        assert_eq!(out[(199 * 480 + 240) * CH], 199.0 / 256.0);
        assert_eq!(out[(150 * 480 + 240) * CH], 150.0 / 256.0);
        assert_eq!(out[(90 * 480 + 240) * CH], 0.0);
    }

    #[test]
    fn resize_keeps_newest() {
        let mut r = AudioRing::new(3.0);
        let t0 = 7_000_000_000i64;
        for i in 0..200 {
            r.write(&vec![i as f32 / 256.0; 480 * CH], Some(t0 + i * 100_000));
        }
        r.resize(1.0); // keep the newest second = packets 100..199
        let out = r.read(t0, t0 + 20_000_000, 1.0);
        assert_eq!(out[(199 * 480) * CH], 199.0 / 256.0);
        assert_eq!(out[(90 * 480) * CH], 0.0); // older than the newest second: dropped
        assert_eq!(out[(101 * 480) * CH], 101.0 / 256.0);
        assert_eq!(out[(150 * 480) * CH], 150.0 / 256.0);
        // writing continues seamlessly after a resize
        r.write(&vec![7.0 / 256.0; 480 * CH], Some(t0 + 200 * 100_000));
        let out = r.read(t0 + 199 * 100_000, t0 + 201 * 100_000, 1.0);
        assert_eq!(out[0], 199.0 / 256.0);
        assert_eq!(out[480 * CH], 7.0 / 256.0);
    }
}
