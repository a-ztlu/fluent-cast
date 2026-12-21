//! GOP-aligned rolling RAM ring buffer (`ReplayRingBuffer`) for Instant Replay.
//! Retains the most recent configured time window of video/audio GOPs,
//! automatically evicts expired segments when the buffer advances or shrinks,
//! and snapshots valid PAT/PMT-prefixed MPEG-TS byte buffers without
//! interrupting live capture.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::engine::mpegts::{GopSegment, TS_PACKET_SIZE};

/// GOP-aligned rolling RAM ring buffer for Instant Replay.
///
/// Every snapshot starts with cached PAT + PMT packets followed immediately by an IDR keyframe GOP,
/// so snapshots can be fast-remuxed (`-c copy`) into playable `.mp4` files with zero re-encoding.
pub struct ReplayRingBuffer {
    max_duration: Duration,
    segments: VecDeque<GopSegment>,
    total_bytes: usize,
    pat: Option<[u8; TS_PACKET_SIZE]>,
    pmt: Option<[u8; TS_PACKET_SIZE]>,
}

impl ReplayRingBuffer {
    pub fn new(max_duration: Duration) -> Self {
        Self {
            max_duration,
            segments: VecDeque::new(),
            total_bytes: 0,
            pat: None,
            pmt: None,
        }
    }

    pub fn set_headers(&mut self, pat: Option<[u8; TS_PACKET_SIZE]>, pmt: Option<[u8; TS_PACKET_SIZE]>) {
        if pat.is_some() {
            self.pat = pat;
        }
        if pmt.is_some() {
            self.pmt = pmt;
        }
    }

    pub fn push_segment(&mut self, seg: GopSegment) {
        let now = seg.created_at;
        self.total_bytes += seg.data.len();
        self.segments.push_back(seg);
        self.evict_old(now);
    }

    pub fn set_max_duration(&mut self, dur: Duration) {
        self.max_duration = dur;
        self.evict_old(Instant::now());
    }

    pub fn buffered_duration(&self) -> Duration {
        let Some(first) = self.segments.front() else {
            return Duration::ZERO;
        };
        let elapsed = Instant::now().saturating_duration_since(first.created_at);
        elapsed.min(self.max_duration)
    }

    #[cfg(test)]
    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    #[cfg(test)]
    pub fn segment_count(&self) -> usize {
        self.segments.len()
    }

    pub fn clear(&mut self) {
        self.segments.clear();
        self.total_bytes = 0;
    }

    /// Returns a contiguous MPEG-TS byte buffer containing `PAT + PMT + buffered GOPs`.
    pub fn snapshot(&self) -> Option<Vec<u8>> {
        if self.segments.is_empty() {
            return None;
        }
        let header_len = usize::from(self.pat.is_some()) * TS_PACKET_SIZE
            + usize::from(self.pmt.is_some()) * TS_PACKET_SIZE;
        let mut out = Vec::with_capacity(header_len + self.total_bytes);
        if let Some(pat) = self.pat {
            out.extend_from_slice(&pat);
        }
        if let Some(pmt) = self.pmt {
            out.extend_from_slice(&pmt);
        }
        for seg in &self.segments {
            out.extend_from_slice(&seg.data);
        }
        Some(out)
    }

    fn evict_old(&mut self, now: Instant) {
        // Keep segments strictly inside `max_duration` relative to `now`, always retaining >= 1 segment.
        while self.segments.len() > 1 {
            let Some(front) = self.segments.front() else {
                break;
            };
            if now.saturating_duration_since(front.created_at) > self.max_duration {
                if let Some(removed) = self.segments.pop_front() {
                    self.total_bytes = self.total_bytes.saturating_sub(removed.data.len());
                }
            } else {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_expired_gops_and_prepends_pat_pmt() {
        let mut buf = ReplayRingBuffer::new(Duration::from_secs(5));
        let mut pat = [0u8; TS_PACKET_SIZE];
        pat[0] = 0x47;
        pat[1] = 0x00;
        let mut pmt = [0u8; TS_PACKET_SIZE];
        pmt[0] = 0x47;
        pmt[1] = 0x10;
        buf.set_headers(Some(pat), Some(pmt));

        let base = Instant::now();
        buf.push_segment(GopSegment {
            created_at: base,
            data: vec![1u8; 100],
        });
        buf.push_segment(GopSegment {
            created_at: base + Duration::from_secs(3),
            data: vec![2u8; 200],
        });
        buf.push_segment(GopSegment {
            created_at: base + Duration::from_secs(6),
            data: vec![3u8; 300],
        });

        // Segment at base (age 6s > 5s) must be evicted; segments at +3s and +6s remain.
        assert_eq!(buf.segment_count(), 2);
        assert_eq!(buf.total_bytes(), 500);

        let snap = buf.snapshot().expect("snapshot should exist");
        assert_eq!(snap.len(), TS_PACKET_SIZE * 2 + 500);
        assert_eq!(&snap[..TS_PACKET_SIZE], &pat);
        assert_eq!(&snap[TS_PACKET_SIZE..TS_PACKET_SIZE * 2], &pmt);
        assert_eq!(&snap[TS_PACKET_SIZE * 2..TS_PACKET_SIZE * 2 + 200], &vec![2u8; 200]);
        assert_eq!(&snap[TS_PACKET_SIZE * 2 + 200..], &vec![3u8; 300]);
    }

    #[test]
    fn shrinking_max_duration_evicts_immediately() {
        let mut buf = ReplayRingBuffer::new(Duration::from_secs(30));
        let now = Instant::now();
        buf.push_segment(GopSegment {
            created_at: now - Duration::from_secs(20),
            data: vec![1u8; 100],
        });
        buf.push_segment(GopSegment {
            created_at: now - Duration::from_secs(2),
            data: vec![2u8; 150],
        });
        assert_eq!(buf.segment_count(), 2);

        buf.set_max_duration(Duration::from_secs(5));
        assert_eq!(buf.segment_count(), 1);
        assert_eq!(buf.total_bytes(), 150);
    }

    #[test]
    fn buffered_duration_never_exceeds_max_duration() {
        let mut buf = ReplayRingBuffer::new(Duration::from_secs(30));
        let now = Instant::now();
        buf.push_segment(GopSegment {
            created_at: now - Duration::from_secs(45),
            data: vec![1u8; 100],
        });
        assert_eq!(buf.buffered_duration(), Duration::from_secs(30));
    }
}
