//! Incremental 188-byte MPEG-TS stream parser (`TsDemuxer`).
//! Tracks and caches PAT/PMT program headers, discovers the H.264 video PID,
//! and segments the encoded byte stream into self-contained GOPs (`GopSegment`)
//! aligned on Random Access Indicator (RAI) keyframes.

use std::time::Instant;

pub const TS_PACKET_SIZE: usize = 188;
pub const TS_SYNC_BYTE: u8 = 0x47;

/// A single GOP (Group of Pictures) segment starting on a random-access keyframe.
#[derive(Debug, Clone)]
pub struct GopSegment {
    pub created_at: Instant,
    pub data: Vec<u8>,
}

/// Incremental MPEG-TS parser that caches PAT/PMT packets, discovers the video PID,
/// and segments the incoming stream into GOPs starting at Random Access Indicator (RAI) keyframes.
pub struct TsDemuxer {
    leftover: Vec<u8>,
    pub pat: Option<[u8; TS_PACKET_SIZE]>,
    pub pmt: Option<[u8; TS_PACKET_SIZE]>,
    pub pmt_pid: u16,
    pub video_pid: u16,
    current_gop: Vec<u8>,
    current_gop_start: Option<Instant>,
    seen_keyframe: bool,
}

impl Default for TsDemuxer {
    fn default() -> Self {
        Self::new()
    }
}

impl TsDemuxer {
    pub fn new() -> Self {
        Self {
            leftover: Vec::with_capacity(TS_PACKET_SIZE * 4),
            pat: None,
            pmt: None,
            pmt_pid: 0x1000,
            video_pid: 0x0100,
            current_gop: Vec::with_capacity(256 * 1024),
            current_gop_start: None,
            seen_keyframe: false,
        }
    }

    /// Returns cached `[PAT, PMT]` bytes when both have been seen.
    pub fn headers(&self) -> Option<Vec<u8>> {
        let pat = self.pat?;
        let pmt = self.pmt?;
        let mut out = Vec::with_capacity(TS_PACKET_SIZE * 2);
        out.extend_from_slice(&pat);
        out.extend_from_slice(&pmt);
        Some(out)
    }

    /// Feed arbitrary byte chunks from the MPEG-TS stream and receive any completed GOP segments.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<GopSegment> {
        let now = Instant::now();
        self.leftover.extend_from_slice(chunk);

        let mut completed = Vec::new();
        let mut offset = 0;

        while self.leftover.len().saturating_sub(offset) >= TS_PACKET_SIZE {
            // Resync onto 0x47 sync byte.
            if self.leftover[offset] != TS_SYNC_BYTE {
                offset += 1;
                continue;
            }
            // If we have enough data to peek at the next sync byte, verify alignment.
            if self.leftover.len().saturating_sub(offset) >= TS_PACKET_SIZE * 2
                && self.leftover[offset + TS_PACKET_SIZE] != TS_SYNC_BYTE
            {
                offset += 1;
                continue;
            }

            let pkt: [u8; TS_PACKET_SIZE] = self.leftover[offset..offset + TS_PACKET_SIZE]
                .try_into()
                .expect("slice length checked");
            offset += TS_PACKET_SIZE;

            if let Some(seg) = self.process_packet(&pkt, now) {
                completed.push(seg);
            }
        }

        if offset > 0 {
            self.leftover.drain(0..offset);
        }

        completed
    }

    /// Flushes the in-progress GOP segment, if any.
    pub fn flush(&mut self) -> Option<GopSegment> {
        if self.current_gop.is_empty() {
            return None;
        }
        let created_at = self.current_gop_start.unwrap_or_else(Instant::now);
        let data = std::mem::take(&mut self.current_gop);
        self.current_gop_start = None;
        Some(GopSegment { created_at, data })
    }

    fn process_packet(&mut self, pkt: &[u8; TS_PACKET_SIZE], now: Instant) -> Option<GopSegment> {
        let pid = (((pkt[1] & 0x1F) as u16) << 8) | (pkt[2] as u16);

        if pid == 0x0000 {
            self.pat = Some(*pkt);
            if let Some(parsed_pmt_pid) = parse_pat_pmt_pid(pkt) {
                self.pmt_pid = parsed_pmt_pid;
            }
            return None;
        }

        if pid == self.pmt_pid {
            self.pmt = Some(*pkt);
            if let Some(parsed_video_pid) = parse_pmt_video_pid(pkt) {
                self.video_pid = parsed_video_pid;
            }
            return None;
        }

        // Skip null padding packets (PID 0x1FFF).
        if pid == 0x1FFF {
            return None;
        }

        let is_video_keyframe = pid == self.video_pid && has_random_access_indicator(pkt);

        let mut emitted = None;
        if is_video_keyframe {
            if self.seen_keyframe && !self.current_gop.is_empty() {
                let created_at = self.current_gop_start.unwrap_or(now);
                let data = std::mem::take(&mut self.current_gop);
                emitted = Some(GopSegment { created_at, data });
            }
            self.seen_keyframe = true;
            self.current_gop_start = Some(now);
        }

        if self.seen_keyframe {
            self.current_gop.extend_from_slice(pkt);
        }

        emitted
    }
}

/// Checks if an MPEG-TS packet carries the Random Access Indicator bit in its adaptation field.
pub fn has_random_access_indicator(pkt: &[u8; TS_PACKET_SIZE]) -> bool {
    let afc = (pkt[3] >> 4) & 0x03;
    if afc == 2 || afc == 3 {
        let af_len = pkt[4];
        if af_len > 0 {
            return (pkt[5] & 0x40) != 0;
        }
    }
    false
}

/// Locate the start of PSI section payload inside a TS packet with PUSI=1.
fn psi_section(pkt: &[u8; TS_PACKET_SIZE]) -> Option<&[u8]> {
    let pusi = (pkt[1] & 0x40) != 0;
    if !pusi {
        return None;
    }
    let afc = (pkt[3] >> 4) & 0x03;
    let mut pos = 4usize;
    if afc == 2 {
        return None;
    } else if afc == 3 {
        let af_len = pkt[4] as usize;
        pos += 1 + af_len;
    }
    if pos >= TS_PACKET_SIZE {
        return None;
    }
    let pointer_field = pkt[pos] as usize;
    pos += 1 + pointer_field;
    if pos >= TS_PACKET_SIZE {
        return None;
    }
    Some(&pkt[pos..])
}

/// Extracts the first non-NIT program's PMT PID from a PAT packet.
pub fn parse_pat_pmt_pid(pkt: &[u8; TS_PACKET_SIZE]) -> Option<u16> {
    let sec = psi_section(pkt)?;
    if sec.len() < 12 || sec[0] != 0x00 {
        return None;
    }
    let section_length = (((sec[1] & 0x0F) as usize) << 8) | (sec[2] as usize);
    let end = (3 + section_length).min(sec.len());
    if end < 12 {
        return None;
    }
    // Program loop starts at offset 8, ends 4 bytes before CRC32.
    let loop_end = end - 4;
    let mut i = 8;
    while i + 4 <= loop_end {
        let program_number = ((sec[i] as u16) << 8) | (sec[i + 1] as u16);
        let pid = (((sec[i + 2] & 0x1F) as u16) << 8) | (sec[i + 3] as u16);
        if program_number != 0 {
            return Some(pid);
        }
        i += 4;
    }
    None
}

/// Extracts the video elementary stream PID (H.264 `0x1B` or HEVC `0x24`) from a PMT packet.
pub fn parse_pmt_video_pid(pkt: &[u8; TS_PACKET_SIZE]) -> Option<u16> {
    let sec = psi_section(pkt)?;
    if sec.len() < 16 || sec[0] != 0x02 {
        return None;
    }
    let section_length = (((sec[1] & 0x0F) as usize) << 8) | (sec[2] as usize);
    let end = (3 + section_length).min(sec.len());
    if end < 16 {
        return None;
    }
    let program_info_len = (((sec[10] & 0x0F) as usize) << 8) | (sec[11] as usize);
    let mut i = 12 + program_info_len;
    let loop_end = end - 4;
    while i + 5 <= loop_end {
        let stream_type = sec[i];
        let elementary_pid = (((sec[i + 1] & 0x1F) as u16) << 8) | (sec[i + 2] as u16);
        let es_info_len = (((sec[i + 3] & 0x0F) as usize) << 8) | (sec[i + 4] as usize);
        if stream_type == 0x1B || stream_type == 0x24 {
            return Some(elementary_pid);
        }
        i += 5 + es_info_len;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_pat_packet(pmt_pid: u16) -> [u8; TS_PACKET_SIZE] {
        let mut pkt = [0xFFu8; TS_PACKET_SIZE];
        pkt[0] = TS_SYNC_BYTE;
        pkt[1] = 0x40; // PUSI=1, PID=0x0000
        pkt[2] = 0x00;
        pkt[3] = 0x10; // payload only
        pkt[4] = 0x00; // pointer field
        // PAT header (table_id=0x00, section_length=13)
        pkt[5] = 0x00;
        pkt[6] = 0xB0;
        pkt[7] = 13;
        pkt[8] = 0x00;
        pkt[9] = 0x01;
        pkt[10] = 0xC1;
        pkt[11] = 0x00;
        pkt[12] = 0x00;
        // program 1 -> pmt_pid
        pkt[13] = 0x00;
        pkt[14] = 0x01;
        pkt[15] = 0xE0 | ((pmt_pid >> 8) as u8 & 0x1F);
        pkt[16] = (pmt_pid & 0xFF) as u8;
        // dummy CRC
        pkt[17..21].copy_from_slice(&[0x11, 0x22, 0x33, 0x44]);
        pkt
    }

    fn make_pmt_packet(pmt_pid: u16, video_pid: u16, audio_pid: u16) -> [u8; TS_PACKET_SIZE] {
        let mut pkt = [0xFFu8; TS_PACKET_SIZE];
        pkt[0] = TS_SYNC_BYTE;
        pkt[1] = 0x40 | ((pmt_pid >> 8) as u8 & 0x1F);
        pkt[2] = (pmt_pid & 0xFF) as u8;
        pkt[3] = 0x10;
        pkt[4] = 0x00; // pointer field
        // PMT table_id=0x02, section_length=23 (9 header + 2*5 ES + 4 CRC)
        pkt[5] = 0x02;
        pkt[6] = 0xB0;
        pkt[7] = 23;
        pkt[8] = 0x00;
        pkt[9] = 0x01;
        pkt[10] = 0xC1;
        pkt[11] = 0x00;
        pkt[12] = 0x00;
        pkt[13] = 0xE0 | ((video_pid >> 8) as u8 & 0x1F); // PCR PID
        pkt[14] = (video_pid & 0xFF) as u8;
        pkt[15] = 0xF0;
        pkt[16] = 0x00; // program_info_length = 0
        // ES 1: H.264 video
        pkt[17] = 0x1B;
        pkt[18] = 0xE0 | ((video_pid >> 8) as u8 & 0x1F);
        pkt[19] = (video_pid & 0xFF) as u8;
        pkt[20] = 0xF0;
        pkt[21] = 0x00;
        // ES 2: AAC audio
        pkt[22] = 0x0F;
        pkt[23] = 0xE0 | ((audio_pid >> 8) as u8 & 0x1F);
        pkt[24] = (audio_pid & 0xFF) as u8;
        pkt[25] = 0xF0;
        pkt[26] = 0x00;
        pkt[27..31].copy_from_slice(&[0xAA, 0xBB, 0xCC, 0xDD]);
        pkt
    }

    fn make_media_packet(pid: u16, rai: bool, marker: u8) -> [u8; TS_PACKET_SIZE] {
        let mut pkt = [marker; TS_PACKET_SIZE];
        pkt[0] = TS_SYNC_BYTE;
        pkt[1] = (pid >> 8) as u8 & 0x1F;
        pkt[2] = (pid & 0xFF) as u8;
        if rai {
            pkt[3] = 0x30; // adaptation + payload
            pkt[4] = 0x01; // af len = 1
            pkt[5] = 0x40; // RAI bit
        } else {
            pkt[3] = 0x10; // payload only
        }
        pkt
    }

    #[test]
    fn parses_pat_pmt_and_segments_gops_across_partial_chunks() {
        let pat = make_pat_packet(0x0400);
        let pmt = make_pmt_packet(0x0400, 0x0201, 0x0202);
        let kf1 = make_media_packet(0x0201, true, 0x11);
        let v1 = make_media_packet(0x0201, false, 0x12);
        let a1 = make_media_packet(0x0202, false, 0x13);
        let kf2 = make_media_packet(0x0201, true, 0x21);
        let v2 = make_media_packet(0x0201, false, 0x22);

        let mut stream = Vec::new();
        stream.extend_from_slice(&[0xDE, 0xAD]); // leading garbage to test resync
        stream.extend_from_slice(&pat);
        stream.extend_from_slice(&pmt);
        stream.extend_from_slice(&make_media_packet(0x0201, false, 0x01)); // pre-keyframe dropped
        stream.extend_from_slice(&kf1);
        stream.extend_from_slice(&v1);
        stream.extend_from_slice(&a1);
        stream.extend_from_slice(&kf2);
        stream.extend_from_slice(&v2);

        let mut demux = TsDemuxer::new();
        let mut gops = Vec::new();
        // Feed in odd-sized chunks to test leftover reassembly.
        for chunk in stream.chunks(73) {
            gops.extend(demux.push(chunk));
        }

        assert_eq!(demux.pmt_pid, 0x0400);
        assert_eq!(demux.video_pid, 0x0201);
        assert!(demux.headers().is_some());
        assert_eq!(gops.len(), 1);
        assert_eq!(gops[0].data.len(), TS_PACKET_SIZE * 3);
        assert_eq!(&gops[0].data[..TS_PACKET_SIZE], &kf1);

        let last = demux.flush().expect("second GOP should flush");
        assert_eq!(last.data.len(), TS_PACKET_SIZE * 2);
        assert_eq!(&last.data[..TS_PACKET_SIZE], &kf2);
    }
}
