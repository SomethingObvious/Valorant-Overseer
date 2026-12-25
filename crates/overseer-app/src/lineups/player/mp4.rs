//! An MP4's shape, read out of its header.

use std::io::{Read, Seek, SeekFrom};

/// The most boxes of an MP4 read to find its shape, which is on the window's
/// thread.
const MOST_BOXES: u32 = 4000;

/// The width and height of the picture in the MP4 at `path`.
pub(super) fn picture_size(path: &str) -> Option<[u32; 2]> {
    let mut file = std::fs::File::open(path).ok()?;
    let end = file.metadata().ok()?.len();
    track_size(&mut file, (0, end), 0, &mut { MOST_BOXES })
}

/// The width and height of the first track with a picture, walking an MP4's
/// boxes from `at` to `end` down through `moov` and each `trak` to its
/// `tkhd`, which ends with them in 16.16 fixed point. `depth` is how many
/// boxes it is in, and only the real nesting is followed, or a made up file
/// could nest until the stack ran out. `left` is how many more it may read.
fn track_size(
    file: &mut (impl Read + Seek),
    (mut at, end): (u64, u64),
    depth: u8,
    left: &mut u32,
) -> Option<[u32; 2]> {
    let word = |b: &[u8]| b.try_into().ok().map(u32::from_be_bytes);
    while at + 8 <= end {
        *left = left.checked_sub(1)?;
        file.seek(SeekFrom::Start(at)).ok()?;
        let mut head = [0; 8];
        file.read_exact(&mut head).ok()?;
        let (mut len, mut body) = (u64::from(word(&head[..4])?), at + 8);
        if len == 1 {
            let mut long = [0; 8];
            file.read_exact(&mut long).ok()?;
            (len, body) = (u64::from_be_bytes(long), at + 16);
        } else if len == 0 {
            len = end - at;
        }
        let next = at.checked_add(len).filter(|n| *n >= body)?.min(end);
        match (&head[4..], depth) {
            (b"moov", 0) | (b"trak", 1) => {
                if let Some(size) = track_size(file, (body, next), depth + 1, left) {
                    return Some(size);
                }
            }
            // A version 0 header is 92 bytes, and a version 1 one longer.
            (b"tkhd", 2) if next - at >= 92 => {
                file.seek(SeekFrom::Start(next - 8)).ok()?;
                let mut tail = [0; 8];
                file.read_exact(&mut tail).ok()?;
                let size = [word(&tail[..4])? >> 16, word(&tail[4..])? >> 16];
                if size.iter().all(|v| *v > 0) {
                    return Some(size);
                }
            }
            _ => {}
        }
        at = next;
    }
    None
}

#[cfg(test)]
mod tests {

    /// An MP4's track header gives its shape, past a track with no picture
    /// and a 64 bit length, and a cut short file gives nothing.
    #[test]
    fn an_mp4_header_gives_its_shape() {
        fn boxed(kind: &[u8], body: &[u8]) -> Vec<u8> {
            let len = u32::try_from(body.len() + 8).unwrap_or(u32::MAX);
            [&len.to_be_bytes()[..], kind, body].concat()
        }
        let track = |w: u32, h: u32| {
            let mut tkhd = vec![0; 76];
            tkhd.extend((w << 16).to_be_bytes());
            tkhd.extend((h << 16).to_be_bytes());
            boxed(b"trak", &boxed(b"tkhd", &tkhd))
        };
        let moov = boxed(b"moov", &[track(0, 0), track(1080, 1920)].concat());
        let mut long = 1_u32.to_be_bytes().to_vec();
        long.extend(b"mdat");
        long.extend(20_u64.to_be_bytes());
        long.extend([0; 4]);
        let file = [boxed(b"ftyp", b"isom"), long, moov].concat();
        let read = |file: &[u8], most: u32| {
            let end = file.len() as u64;
            super::track_size(&mut std::io::Cursor::new(file), (0, end), 0, &mut { most })
        };
        let size = read(&file, 100);
        assert_eq!(size, Some([1080, 1920]));
        let cut = file.get(..file.len() - 30).unwrap_or_default();
        assert_eq!(read(cut, 100), None);
        assert_eq!(read(&file, 6), None, "it read past its share of boxes");

        let mut nested = Vec::new();
        for left in (1..=30_000_u32).rev() {
            nested.extend((left * 8).to_be_bytes());
            nested.extend(b"moov");
        }
        assert_eq!(read(&nested, u32::MAX), None);
    }
}
