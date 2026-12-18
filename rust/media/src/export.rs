//! Export as FLAC or WAV: decode any engine-readable file (plain, locked,
//! LMS3) block by block and write it out without holding the song in
//! memory — an hour-long mix exports in a few MB of RAM. FLAC is encoded in
//! pure Rust (flacenc) frame by frame; the STREAMINFO header is written
//! first and rewritten at the end with the real length and MD5.

use crate::decode::PcmStream;
use flacenc::bitsink::ByteSink;
use flacenc::component::{BitRepr, Stream, StreamInfo};
use flacenc::error::Verify;
use flacenc::source::{Fill, FrameBuf};
use md5::Digest;
use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::Path;

const BLOCK: usize = 4096;

fn to_int(x: f32, bits: u32) -> i32 {
    let max = ((1i64 << (bits - 1)) - 1) as f32;
    (x.clamp(-1.0, 1.0) * max).round() as i32
}

/// Pulls interleaved stereo f32 from the decoder in exact `n`-frame chunks.
struct Pull {
    s: PcmStream,
    pending: Vec<f32>,
    at: usize,
}

impl Pull {
    fn take(&mut self, frames: usize, out: &mut Vec<f32>) -> usize {
        out.clear();
        while out.len() < frames * 2 {
            if self.at >= self.pending.len() {
                match self.s.next_block() {
                    Some(b) => {
                        self.pending = b;
                        self.at = 0;
                    }
                    None => break,
                }
            }
            let need = frames * 2 - out.len();
            let end = (self.at + need).min(self.pending.len());
            out.extend_from_slice(&self.pending[self.at..end]);
            self.at = end;
        }
        out.len() / 2
    }
}

fn open(src: &Path) -> std::io::Result<Pull> {
    open_at(src, 0.0)
}

fn open_at(src: &Path, start: f64) -> std::io::Result<Pull> {
    let s = PcmStream::open(src, start.max(0.0)).ok_or_else(|| std::io::Error::other("can't decode this file"))?;
    Ok(Pull { s, pending: Vec::new(), at: 0 })
}

/// Decode `src` into a stereo FLAC at `out` (`bits`: 16 or 24). `progress`
/// gets the seconds written so far and returns false to cancel.
pub fn to_flac(src: &Path, out: &Path, bits: u32, progress: impl FnMut(f64) -> bool) -> std::io::Result<()> {
    to_flac_range(src, out, bits, 0.0, None, progress)
}

/// `to_flac` for the part from `start` to `end` seconds (None = the end):
/// splitting a mix into songs.
pub fn to_flac_range(src: &Path, out: &Path, bits: u32, start: f64, end: Option<f64>, mut progress: impl FnMut(f64) -> bool) -> std::io::Result<()> {
    let bits = if bits >= 24 { 24 } else { 16 };
    let mut pull = if start > 0.0 { open_at(src, start)? } else { open(src)? };
    let rate = pull.s.rate as usize;
    let limit = end.map(|e| ((e - start).max(0.0) * rate as f64) as usize).unwrap_or(usize::MAX);
    let cfg = flacenc::config::Encoder::default().into_verified().map_err(|(_, e)| std::io::Error::other(format!("{e:?}")))?;
    let mut info = StreamInfo::new(rate, 2, bits as usize).map_err(|e| std::io::Error::other(format!("{e:?}")))?;
    let header = |info: &StreamInfo| -> std::io::Result<Vec<u8>> {
        let mut sink = ByteSink::new();
        Stream::with_stream_info(info.clone()).write(&mut sink).map_err(|e| std::io::Error::other(format!("{e:?}")))?;
        Ok(sink.as_slice().to_vec())
    };
    let mut w = BufWriter::new(File::create(out)?);
    let head0 = header(&info)?;
    w.write_all(&head0)?;
    let mut fb = FrameBuf::with_size(2, BLOCK).map_err(|e| std::io::Error::other(format!("{e:?}")))?;
    // FLAC's MD5 is of the samples as little-endian bytes, exactly the
    // stream's length (flacenc's own Context pads the last block).
    let mut md5 = md5::Md5::new();
    let bytes_per = (bits / 8) as usize;
    let mut frame_no = 0usize;
    let mut f32buf = Vec::with_capacity(BLOCK * 2);
    let mut ints = Vec::with_capacity(BLOCK * 2);
    let mut written = 0usize;
    loop {
        let want = BLOCK.min(limit.saturating_sub(written));
        let n = if want == 0 { 0 } else { pull.take(want, &mut f32buf) };
        if n == 0 {
            break;
        }
        ints.clear();
        ints.extend(f32buf.iter().map(|x| to_int(*x, bits)));
        if n < BLOCK {
            // The last, shorter frame carries its own block size.
            fb.resize(n);
        }
        fb.fill_interleaved(&ints).map_err(|e| std::io::Error::other(format!("{e:?}")))?;
        for v in &ints {
            md5.update(&v.to_le_bytes()[..bytes_per]);
        }
        let frame = flacenc::encode_fixed_size_frame(&cfg, &fb, frame_no, &info).map_err(|e| std::io::Error::other(format!("{e:?}")))?;
        frame_no += 1;
        info.update_frame_info(&frame);
        let mut sink = ByteSink::new();
        frame.write(&mut sink).map_err(|e| std::io::Error::other(format!("{e:?}")))?;
        w.write_all(sink.as_slice())?;
        written += n;
        if !progress(written as f64 / rate as f64) {
            drop(w);
            let _ = std::fs::remove_file(out);
            return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "cancelled"));
        }
        if n < BLOCK || written >= limit {
            break;
        }
    }
    let digest: [u8; 16] = md5.finalize().into();
    info.set_md5_digest(&digest);
    info.set_total_samples(written);
    // The minimum block size leaves out the last (shorter) block; with it
    // counted, decoders read the stream as variable-blocksize.
    if frame_no > 1 {
        info.set_block_sizes(BLOCK, BLOCK).map_err(|e| std::io::Error::other(format!("{e:?}")))?;
    }
    let head1 = header(&info)?;
    if head1.len() != head0.len() {
        return Err(std::io::Error::other("FLAC header size changed"));
    }
    w.flush()?;
    let mut f = w.into_inner().map_err(|e| e.into_error())?;
    f.seek(SeekFrom::Start(0))?;
    f.write_all(&head1)?;
    f.sync_all()?;
    Ok(())
}

/// Decode `src` into a 16-bit stereo WAV at `out`.
pub fn to_wav(src: &Path, out: &Path, mut progress: impl FnMut(f64) -> bool) -> std::io::Result<()> {
    let mut pull = open(src)?;
    let rate = pull.s.rate;
    let mut w = BufWriter::new(File::create(out)?);
    let header = |data_len: u32| -> Vec<u8> {
        let mut h = Vec::with_capacity(44);
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&(36u32.saturating_add(data_len)).to_le_bytes());
        h.extend_from_slice(b"WAVEfmt ");
        h.extend_from_slice(&16u32.to_le_bytes());
        h.extend_from_slice(&1u16.to_le_bytes());
        h.extend_from_slice(&2u16.to_le_bytes());
        h.extend_from_slice(&rate.to_le_bytes());
        h.extend_from_slice(&(rate * 4).to_le_bytes());
        h.extend_from_slice(&4u16.to_le_bytes());
        h.extend_from_slice(&16u16.to_le_bytes());
        h.extend_from_slice(b"data");
        h.extend_from_slice(&data_len.to_le_bytes());
        h
    };
    w.write_all(&header(0))?;
    let mut buf = Vec::with_capacity(BLOCK * 2);
    let mut bytes: u64 = 0;
    loop {
        let n = pull.take(BLOCK, &mut buf);
        if n == 0 {
            break;
        }
        for x in &buf {
            w.write_all(&(to_int(*x, 16) as i16).to_le_bytes())?;
        }
        bytes += buf.len() as u64 * 2;
        if bytes > u32::MAX as u64 - 64 {
            return Err(std::io::Error::other("too long for WAV (4 GB)"));
        }
        if !progress(bytes as f64 / 4.0 / rate as f64) {
            drop(w);
            let _ = std::fs::remove_file(out);
            return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "cancelled"));
        }
    }
    w.flush()?;
    let mut f = w.into_inner().map_err(|e| e.into_error())?;
    f.seek(SeekFrom::Start(0))?;
    f.write_all(&header(bytes as u32))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_wav(path: &Path, secs: f64) {
        let rate = 44_100u32;
        let n = (secs * rate as f64) as usize;
        let mut data = Vec::with_capacity(n * 4);
        for i in 0..n {
            let v = ((i as f64 * 440.0 * 2.0 * std::f64::consts::PI / rate as f64).sin() * 12000.0) as i16;
            data.extend_from_slice(&v.to_le_bytes());
            data.extend_from_slice(&v.to_le_bytes());
        }
        let mut h = Vec::new();
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        h.extend_from_slice(b"WAVEfmt ");
        h.extend_from_slice(&16u32.to_le_bytes());
        h.extend_from_slice(&1u16.to_le_bytes());
        h.extend_from_slice(&2u16.to_le_bytes());
        h.extend_from_slice(&rate.to_le_bytes());
        h.extend_from_slice(&(rate * 4).to_le_bytes());
        h.extend_from_slice(&4u16.to_le_bytes());
        h.extend_from_slice(&16u16.to_le_bytes());
        h.extend_from_slice(b"data");
        h.extend_from_slice(&(data.len() as u32).to_le_bytes());
        h.extend_from_slice(&data);
        std::fs::write(path, h).unwrap();
    }

    #[test]
    fn flac_and_wav_round_trip() {
        let dir = std::env::temp_dir().join(format!("lumi-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("a.wav");
        sine_wav(&src, 3.3);
        let flac = dir.join("a.flac");
        let mut calls = 0;
        to_flac(&src, &flac, 16, |_| {
            calls += 1;
            true
        })
        .unwrap();
        assert!(calls > 10);
        let p = crate::decode::probe(&flac).expect("flac decodes");
        assert!((p.duration - 3.3).abs() < 0.01, "{}", p.duration);
        assert_eq!(p.sample_rate, 44_100);
        let a = crate::decode::mono_pcm(&src, 11_025, None, None).unwrap();
        let b = crate::decode::mono_pcm(&flac, 11_025, None, None).unwrap();
        assert_eq!(a.len(), b.len());
        assert!(a.iter().zip(&b).all(|(x, y)| (*x as i32 - *y as i32).abs() <= 2));
        let wav = dir.join("b.wav");
        to_wav(&flac, &wav, |_| true).unwrap();
        assert!((crate::decode::probe(&wav).unwrap().duration - 3.3).abs() < 0.01);
        // Cancel removes the file.
        let c = dir.join("c.flac");
        assert!(to_flac(&src, &c, 24, |_| false).is_err());
        assert!(!c.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
