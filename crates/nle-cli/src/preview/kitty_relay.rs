//! Relay mpv's kitty graphics through the temp-file medium.
//!
//! Rex's sandbox rejects shared-memory images, and Ghostty's inline (direct)
//! image replacement is slow: a full-pane image redrawn every frame crawls.
//! mpv only offers the direct and SHM media, so the pane runs mpv behind this
//! relay. Each direct image is decoded, written to a `tty-graphics-protocol`
//! temp file (which Ghostty reads and unlinks), and the terminal is told to
//! read that file. Everything else in mpv's output passes through unchanged.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

const APC_START: &[u8] = b"\x1b_G";
const APC_END: &[u8] = b"\x1b\\";

/// Run `command`, relaying its kitty output, and exit with its status.
pub(crate) fn run(command: &[String], columns: u32, rows: u32) -> io::Result<()> {
    let Some((program, args)) = command.split_first() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "kitty-relay needs a command to run",
        ));
    };
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()?;
    let mut input = child.stdout.take().expect("stdout was piped");
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let mut relay = Relay::new(std::env::temp_dir(), columns, rows);
    let mut buf = Vec::new();
    let mut chunk = [0u8; 64 * 1024];
    let result = loop {
        match input.read(&mut chunk) {
            Ok(0) => break relay.finish(&mut buf, &mut out),
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if let Err(e) = relay.pump(&mut buf, &mut out) {
                    break Err(e);
                }
            }
            Err(e) => break Err(e),
        }
    };
    if let Err(e) = result {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e);
    }
    let status = child.wait()?;
    std::process::exit(status.code().unwrap_or(1));
}

/// A process-wide relay id: two relays in one process (the tests) must not
/// share a temp file name.
static NEXT_RELAY: AtomicU64 = AtomicU64::new(0);

struct Relay {
    dir: PathBuf,
    token: u64,
    seq: u64,
    pending: Option<Pending>,
    columns: u32,
    rows: u32,
}

/// A reduced image still spans the pane: long edges above this are box-filtered
/// down before the temp file is written. Terminal rendering, not mpv, is the
/// ceiling on a full-pane frame.
const MAX_WIDTH: u32 = 1280;

/// Rex reports the pane's cell grid in logical cells, but kitty image
/// placements are scaled in the physical backing grid. A Retina pane is 2x,
/// so ask for twice the cells and let the pane clip the extra edge.
const CELL_SCALE: u32 = 2;

struct Pending {
    control: Vec<u8>,
    payload: Vec<u8>,
}

impl Relay {
    fn new(dir: PathBuf, columns: u32, rows: u32) -> Self {
        Self {
            dir,
            token: NEXT_RELAY.fetch_add(1, Ordering::Relaxed),
            seq: 0,
            pending: None,
            columns,
            rows,
        }
    }

    /// Forward complete non-image bytes and rewrite each complete image.
    fn pump(&mut self, buf: &mut Vec<u8>, out: &mut impl Write) -> io::Result<()> {
        loop {
            let Some(start) = find(buf, APC_START) else {
                // Keep a possible split introducer for the next read.
                let keep = buf.len().saturating_sub(APC_START.len() - 1);
                if keep > 0 {
                    out.write_all(&buf[..keep])?;
                    buf.drain(..keep);
                }
                break;
            };
            if start > 0 {
                out.write_all(&buf[..start])?;
                buf.drain(..start);
            }
            let Some(rel_end) = find(&buf[APC_START.len()..], APC_END) else {
                break;
            };
            let end = APC_START.len() + rel_end;
            let sequence = buf[APC_START.len()..end].to_vec();
            buf.drain(..end + APC_END.len());
            self.apc(&sequence, out)?;
        }
        out.flush()
    }

    fn finish(&mut self, buf: &mut Vec<u8>, out: &mut impl Write) -> io::Result<()> {
        if !buf.is_empty() {
            out.write_all(buf)?;
            buf.clear();
        }
        if let Some(pending) = self.pending.take() {
            let mut sequence = pending.control;
            sequence.push(b';');
            sequence.extend_from_slice(&pending.payload);
            forward(&sequence, out)?;
        }
        out.flush()
    }

    fn apc(&mut self, sequence: &[u8], out: &mut impl Write) -> io::Result<()> {
        let (control, payload) = split_once(sequence, b';');
        let action = value(control, b"a");
        let medium = value(control, b"t");
        let more = value(control, b"m") == Some(b"1".as_slice());

        if let Some(mut pending) = self.pending.take() {
            pending.payload.extend_from_slice(payload);
            if more {
                self.pending = Some(pending);
            } else {
                self.image(pending.control, &pending.payload, out)?;
            }
            return Ok(());
        }

        let direct = matches!(action, Some(action) if action == b"T".as_slice() || action == b"t".as_slice())
            && (medium.is_none() || medium == Some(b"d".as_slice()));
        if !direct {
            return forward(sequence, out);
        }
        if more {
            self.pending = Some(Pending {
                control: control.to_vec(),
                payload: payload.to_vec(),
            });
            Ok(())
        } else {
            self.image(control.to_vec(), payload, out)
        }
    }

    /// Write the pixels beside a `tty-graphics-protocol` name and ask the
    /// terminal to load that file instead of the inline payload. Large frames
    /// are box-filtered down and stretched back over the pane's cell grid.
    fn image(&mut self, control: Vec<u8>, payload: &[u8], out: &mut impl Write) -> io::Result<()> {
        // mpv can interleave a terminal escape (e.g. its mouse-tracking
        // shutdown) inside a chunk at exit. Drop that frame rather than
        // killing the monitor or forwarding a huge inline image.
        let Some(pixels) = decode_b64(payload) else {
            return Ok(());
        };
        let width = number(value(&control, b"s")).unwrap_or(0);
        let height = number(value(&control, b"v")).unwrap_or(0);
        let (pixels, width, height) = reduce(pixels, width, height, MAX_WIDTH);
        let path = self.dir.join(format!(
            "tty-graphics-protocol-nile-{}-{}-{}.rgb",
            std::process::id(),
            self.token,
            self.seq
        ));
        self.seq += 1;
        let mut file = File::create(&path)?;
        file.write_all(&pixels)?;
        drop(file);

        out.write_all(APC_START)?;
        out.write_all(&rewrite_control(
            &control,
            width,
            height,
            self.columns * CELL_SCALE,
            self.rows * CELL_SCALE,
        ))?;
        out.write_all(b";")?;
        out.write_all(&encode_b64(path.to_string_lossy().as_bytes()))?;
        out.write_all(APC_END)?;
        Ok(())
    }
}

fn forward(sequence: &[u8], out: &mut impl Write) -> io::Result<()> {
    out.write_all(APC_START)?;
    out.write_all(sequence)?;
    out.write_all(APC_END)
}

/// Drop the inline/chunk markers, state the new image size, and add the
/// temp-file medium plus the pane's cell grid so the terminal scales it back
/// up. `c`/`r` are omitted when the pane size is unknown.
fn rewrite_control(control: &[u8], width: u32, height: u32, columns: u32, rows: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(control.len() + 32);
    for part in control.split(|&b| b == b',') {
        if part.is_empty() {
            continue;
        }
        let key = part
            .iter()
            .position(|&b| b == b'=')
            .map_or(part, |i| &part[..i]);
        if key == b"m".as_slice()
            || key == b"t".as_slice()
            || key == b"s".as_slice()
            || key == b"v".as_slice()
            || key == b"c".as_slice()
            || key == b"r".as_slice()
        {
            continue;
        }
        if !out.is_empty() {
            out.push(b',');
        }
        out.extend_from_slice(part);
    }
    if !out.is_empty() {
        out.push(b',');
    }
    out.extend_from_slice(format!("s={width},v={height}").as_bytes());
    if columns > 0 && rows > 0 {
        out.extend_from_slice(format!(",c={columns},r={rows}").as_bytes());
    }
    out.extend_from_slice(b",t=t");
    out
}

/// Box-filter an RGB image down so a full-pane frame stays cheap to hand to
/// the terminal. Nearest-neighbour would shimmer at 2x; the average is cheap
/// and close to what the terminal's own scaler would show.
fn reduce(pixels: Vec<u8>, width: u32, height: u32, max_width: u32) -> (Vec<u8>, u32, u32) {
    if width == 0 || height == 0 || width <= max_width {
        return (pixels, width, height);
    }
    let factor = width.div_ceil(max_width);
    let out_w = width / factor;
    let out_h = height / factor;
    if out_w == 0 || out_h == 0 {
        return (pixels, width, height);
    }
    let mut out = vec![0u8; out_w as usize * out_h as usize * 3];
    for oy in 0..out_h {
        for ox in 0..out_w {
            let mut sums = [0u32; 3];
            let mut count = 0u32;
            for dy in 0..factor {
                let sy = oy * factor + dy;
                if sy >= height {
                    break;
                }
                for dx in 0..factor {
                    let sx = ox * factor + dx;
                    if sx >= width {
                        continue;
                    }
                    let i = (sy as usize * width as usize + sx as usize) * 3;
                    if i + 2 < pixels.len() {
                        sums[0] += u32::from(pixels[i]);
                        sums[1] += u32::from(pixels[i + 1]);
                        sums[2] += u32::from(pixels[i + 2]);
                        count += 1;
                    }
                }
            }
            if count > 0 {
                let o = (oy as usize * out_w as usize + ox as usize) * 3;
                out[o] = sums[0].checked_div(count).unwrap_or(0) as u8;
                out[o + 1] = sums[1].checked_div(count).unwrap_or(0) as u8;
                out[o + 2] = sums[2].checked_div(count).unwrap_or(0) as u8;
            }
        }
    }
    (out, out_w, out_h)
}

fn number(value: Option<&[u8]>) -> Option<u32> {
    std::str::from_utf8(value?).ok()?.parse().ok()
}

fn value<'a>(control: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
    for part in control.split(|&b| b == b',') {
        if let Some(i) = part.iter().position(|&b| b == b'=')
            && &part[..i] == name
        {
            return Some(&part[i + 1..]);
        }
    }
    None
}

fn split_once(haystack: &[u8], separator: u8) -> (&[u8], &[u8]) {
    match haystack.iter().position(|&b| b == separator) {
        Some(i) => (&haystack[..i], &haystack[i + 1..]),
        None => (haystack, &[]),
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn decode_b64(input: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() / 4 * 3);
    let mut acc = 0u32;
    let mut n = 0u32;
    for &byte in input {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b'\r' | b'\n' => continue,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(value);
        n += 1;
        if n == 4 {
            out.push((acc >> 16) as u8);
            out.push((acc >> 8) as u8);
            out.push(acc as u8);
            acc = 0;
            n = 0;
        }
    }
    match n {
        0 => {}
        2 => {
            acc <<= 12;
            out.push((acc >> 16) as u8);
        }
        3 => {
            acc <<= 6;
            out.push((acc >> 16) as u8);
            out.push((acc >> 8) as u8);
        }
        _ => return None,
    }
    Some(out)
}

fn encode_b64(input: &[u8]) -> Vec<u8> {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        out.push(TABLE[usize::from(b0 >> 2)]);
        out.push(TABLE[usize::from((b0 & 0x03) << 4 | b1 >> 4)]);
        if chunk.len() > 1 {
            out.push(TABLE[usize::from((b1 & 0x0f) << 2 | b2 >> 6)]);
        } else {
            out.push(b'=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[usize::from(b2 & 0x3f)]);
        } else {
            out.push(b'=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trips() {
        for bytes in [&b""[..], b"A", b"AB", b"ABC", b"\x00\xff\x00"] {
            assert_eq!(decode_b64(&encode_b64(bytes)).as_deref(), Some(bytes));
        }
    }

    #[test]
    fn control_drops_chunks_and_adds_the_temp_medium() {
        assert_eq!(
            rewrite_control(b"a=T,f=24,s=1,v=1,C=1,q=2,m=1", 1, 1, 4, 2),
            b"a=T,f=24,C=1,q=2,s=1,v=1,c=4,r=2,t=t"
        );
        assert_eq!(
            rewrite_control(b"a=T,f=24,s=1,v=1", 1, 1, 0, 0),
            b"a=T,f=24,s=1,v=1,t=t"
        );
    }

    #[test]
    fn a_large_image_is_box_filtered_down() {
        // A 2x2 black/white checker averages to mid-grey at 1x1.
        let pixels = vec![0, 0, 0, 255, 255, 255, 255, 255, 255, 0, 0, 0];
        let (out, width, height) = reduce(pixels, 2, 2, 1);
        assert_eq!((width, height), (1, 1));
        assert_eq!(out, vec![127, 127, 127]);
    }

    #[test]
    fn a_small_image_is_not_upscaled() {
        let pixels = vec![1, 2, 3];
        let (out, width, height) = reduce(pixels.clone(), 1, 1, 1280);
        assert_eq!((out, width, height), (pixels, 1, 1));
    }

    #[test]
    fn an_inline_image_becomes_a_temp_file() {
        let mut relay = Relay::new(std::env::temp_dir(), 4, 2);
        let mut buf = b"\x1b_Ga=T,f=24,s=1,v=1;AP8A\x1b\\".to_vec();
        let mut out = Vec::new();
        relay.pump(&mut buf, &mut out).unwrap();
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("t=t"), "{text:?}");
        assert!(text.contains("c=8,r=4"), "{text:?}");
        assert!(!text.contains("AP8A"), "{text:?}");
        let path = temp_path(&out);
        assert_eq!(std::fs::read(path).unwrap(), b"\x00\xff\x00");
    }

    #[test]
    fn chunked_images_are_joined() {
        let mut relay = Relay::new(std::env::temp_dir(), 0, 0);
        let mut buf = b"\x1b_Ga=T,f=24,s=1,v=1,m=1;AP\x1b\\\x1b_Gm=0;8A\x1b\\".to_vec();
        let mut out = Vec::new();
        relay.pump(&mut buf, &mut out).unwrap();
        let text = String::from_utf8_lossy(&out);
        assert_eq!(text.matches("t=t").count(), 1, "{text:?}");
        let path = temp_path(&out);
        assert_eq!(std::fs::read(path).unwrap(), b"\x00\xff\x00");
    }

    #[test]
    fn other_sequences_pass_through() {
        let mut relay = Relay::new(std::env::temp_dir(), 0, 0);
        let mut buf = b"\x1b[2J\x1b_Ga=d;\x1b\\".to_vec();
        let mut out = Vec::new();
        relay.pump(&mut buf, &mut out).unwrap();
        assert_eq!(out, b"\x1b[2J\x1b_Ga=d;\x1b\\");
    }

    fn temp_path(out: &[u8]) -> PathBuf {
        let start = find(out, b";").unwrap() + 1;
        let end = find(&out[start..], APC_END).unwrap() + start;
        let name = decode_b64(&out[start..end]).unwrap();
        PathBuf::from(String::from_utf8(name).unwrap())
    }
}
