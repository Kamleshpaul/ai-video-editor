//! Cutting a piece out of a file into a file of its own, and putting right the files that come
//! from the internet in two halves, picture and sound.

use crate::{MediaError, Result, engine};
use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// Far more than the part of a file that says what is in it.
const MOST: u64 = 16 << 20;

fn failed(path: &Path) -> impl Fn(std::io::Error) -> MediaError {
    let name = path.display().to_string();
    move |e| MediaError::Message(format!("{name}: {e}"))
}

/// *Blocking.* Files made to be streamed give their length at the start and again with each piece.
/// macOS adds the two up and takes a minute for two. This clears the first, so the pieces alone
/// count. A file of any other kind is left as it is.
pub fn count_length_once(path: &Path) -> Result<()> {
    let mut file = File::options().read(true).write(true).open(path).map_err(failed(path))?;
    let mut head = Vec::new();
    (&mut file).take(MOST).read_to_end(&mut head).map_err(failed(path))?;
    for (at, size) in lengths(&head) {
        file.seek(SeekFrom::Start(at as u64)).and_then(|_| file.write_all(&[0; 8][..size])).map_err(failed(path))?;
    }
    Ok(())
}

/// Where the lengths are, and how many bytes each takes. None unless the file comes in pieces.
fn lengths(head: &[u8]) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut in_pieces = false;
    walk(head, 0, head.len(), 0, &mut found, &mut in_pieces);
    if in_pieces { found } else { Vec::new() }
}

fn walk(head: &[u8], mut at: usize, end: usize, depth: u8, found: &mut Vec<(usize, usize)>, in_pieces: &mut bool) {
    while let Some(start) = head.get(at..at + 8).filter(|_| at + 8 <= end) {
        let size = u32::from_be_bytes([start[0], start[1], start[2], start[3]]) as usize;
        let kind = &start[4..8];
        // A box that says it is smaller than its own heading, or uses the long form, isn't one of these.
        if size < 8 || kind == b"moof" || kind == b"mdat" {
            return;
        }
        let Some(next) = at.checked_add(size) else { return };
        if matches!(kind, b"moov" | b"trak" | b"mdia" | b"mvex") && depth < 4 {
            *in_pieces |= kind == b"mvex";
            walk(head, at + 8, next.min(end), depth + 1, found, in_pieces);
        }
        let long = head.get(at + 8) == Some(&1);
        let place = match kind {
            b"mvhd" | b"mdhd" => Some(if long { 32 } else { 24 }),
            b"tkhd" => Some(if long { 36 } else { 28 }),
            b"mehd" => Some(12),
            _ => None,
        };
        let bytes = if long { 8 } else { 4 };
        if let Some(place) = place.filter(|p| p + bytes <= size && at + p + bytes <= head.len()) {
            found.push((at + place, bytes));
        }
        at = next;
    }
}

/// *Blocking.* Writes the sound of `from..to` seconds of a file as a 16-bit WAV. A failed or
/// cancelled one leaves nothing behind.
pub fn cut_sound(path: &Path, from: f64, to: f64, out: &Path, cancel: &crate::CancelToken) -> Result<()> {
    let beside = out.with_extension("wav.tmp");
    let done = write_sound(path, from, to, &beside, cancel).and_then(|()| std::fs::rename(&beside, out).map_err(failed(out)));
    if done.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    done
}

fn write_sound(path: &Path, from: f64, to: f64, out: &Path, cancel: &crate::CancelToken) -> Result<()> {
    let mut file = BufWriter::new(File::create(out).map_err(failed(out))?);
    // The heading needs the rate and the length, which are known at the end.
    file.write_all(&[0; 44]).map_err(failed(out))?;
    let (mut rate, mut bytes) = (0u32, 0u32);
    let mut problem = None;
    engine::hear(path, from, to, &mut |at, sound| {
        rate = at;
        for side in sound.iter().flatten() {
            if problem.is_some() || cancel.is_cancelled() {
                return;
            }
            let sample = ((side.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes();
            match file.write_all(&sample) {
                Ok(()) => bytes = bytes.saturating_add(2),
                Err(e) => problem = Some(e),
            }
        }
    })?;
    if cancel.is_cancelled() {
        return Err(MediaError::Cancelled);
    }
    if let Some(e) = problem {
        return Err(failed(out)(e));
    }
    if bytes == 0 {
        return Err(MediaError::Message("There is no sound in this part".into()));
    }
    let mut head = Vec::with_capacity(44);
    head.extend_from_slice(b"RIFF");
    head.extend_from_slice(&bytes.saturating_add(36).to_le_bytes());
    head.extend_from_slice(b"WAVEfmt ");
    head.extend_from_slice(&16u32.to_le_bytes());
    head.extend_from_slice(&1u16.to_le_bytes());
    head.extend_from_slice(&2u16.to_le_bytes());
    head.extend_from_slice(&rate.to_le_bytes());
    head.extend_from_slice(&rate.saturating_mul(4).to_le_bytes());
    head.extend_from_slice(&4u16.to_le_bytes());
    head.extend_from_slice(&16u16.to_le_bytes());
    head.extend_from_slice(b"data");
    head.extend_from_slice(&bytes.to_le_bytes());
    file.seek(SeekFrom::Start(0)).and_then(|_| file.write_all(&head)).and_then(|()| file.flush()).map_err(failed(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CancelToken, probe, synth};

    fn boxed(kind: &[u8; 4], inside: &[u8]) -> Vec<u8> {
        let mut out = (inside.len() as u32 + 8).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(inside);
        out
    }

    /// A heading with 7 wherever a length goes, and 1 elsewhere.
    fn film(in_pieces: bool) -> Vec<u8> {
        let with_length = |at: usize| {
            let mut inside = vec![1; 92];
            inside[0] = 0;
            inside[at - 8..at - 4].fill(7);
            inside
        };
        let track = [boxed(b"tkhd", &with_length(28)), boxed(b"mdia", &boxed(b"mdhd", &with_length(24)))].concat();
        let mut inside = [boxed(b"mvhd", &with_length(24)), boxed(b"trak", &track)].concat();
        if in_pieces {
            inside.extend(boxed(b"mvex", &boxed(b"trex", &[1; 24])));
        }
        [boxed(b"ftyp", b"dash"), boxed(b"moov", &inside), boxed(b"moof", &[7; 20])].concat()
    }

    #[test]
    fn only_a_file_in_pieces_loses_the_length_at_its_start() {
        let path = std::env::temp_dir().join(format!("genshorts-length-{}.mp4", std::process::id()));
        for (in_pieces, sevens) in [(true, 20), (false, 32)] {
            let before = film(in_pieces);
            std::fs::write(&path, &before).unwrap();
            count_length_once(&path).unwrap();
            let after = std::fs::read(&path).unwrap();
            assert_eq!(after.len(), before.len());
            assert_eq!(after.iter().filter(|b| **b == 7).count(), sevens, "in pieces: {in_pieces}");
            assert_eq!(after.iter().filter(|b| **b == 1).count(), before.iter().filter(|b| **b == 1).count());
        }
        // Nothing in a damaged file brings it down.
        for cut in 0..film(true).len() {
            lengths(&film(true)[..cut]);
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_piece_of_a_sound_is_as_long_as_it_was_cut() {
        let dir = std::env::temp_dir().join(format!("genshorts-cut-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (whole, piece) = (dir.join("whole.wav"), dir.join("piece.wav"));
        synth::music("calm", 6.0, 1).unwrap().write_wav(&whole).unwrap();
        cut_sound(&whole, 1.5, 4.0, &piece, &CancelToken::default()).unwrap();
        let info = probe(&piece).unwrap();
        assert!(info.has_audio && (info.duration - 2.5).abs() < 0.05, "{info:?}");

        std::fs::remove_file(&piece).unwrap();
        let stopped = CancelToken::default();
        stopped.cancel();
        assert!(cut_sound(&whole, 1.5, 4.0, &piece, &stopped).is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "a cancelled cut left something behind");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
