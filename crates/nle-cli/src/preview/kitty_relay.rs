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

const APC_START: &[u8] = b"\x1b_G";
const APC_END: &[u8] = b"\x1b\\";

/// Run `command`, relaying its kitty output, and exit with its status.
pub(crate) fn run(command: &[String]) -> io::Result<()> {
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
    let mut relay = Relay::new(std::env::temp_dir());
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

struct Relay {
    dir: PathBuf,
    seq: u64,
    pending: Option<Pending>,
}

struct Pending {
    control: Vec<u8>,
    payload: Vec<u8>,
}

impl Relay {
    fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            seq: 0,
            pending: None,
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
    /// terminal to load that file instead of the inline payload.
    fn image(&mut self, control: Vec<u8>, payload: &[u8], out: &mut impl Write) -> io::Result<()> {
        // mpv can interleave a terminal escape (e.g. its mouse-tracking
        // shutdown) inside a chunk at exit. Drop that frame rather than
        // killing the monitor or forwarding a huge inline image.
        let Some(pixels) = decode_b64(payload) else {
            return Ok(());
        };
        let path = self.dir.join(format!(
            "tty-graphics-protocol-nile-{}-{}.rgb",
            std::process::id(),
            self.seq
        ));
        self.seq += 1;
        let mut file = File::create(&path)?;
        file.write_all(&pixels)?;
        drop(file);

        out.write_all(APC_START)?;
        out.write_all(&rewrite_control(&control))?;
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

/// Drop the inline/chunk markers and add the temp-file medium.
fn rewrite_control(control: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(control.len() + 4);
    for part in control.split(|&b| b == b',') {
        if part.is_empty() {
            continue;
        }
        let key = part
            .iter()
            .position(|&b| b == b'=')
            .map_or(part, |i| &part[..i]);
        if key == b"m".as_slice() || key == b"t".as_slice() {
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
    out.extend_from_slice(b"t=t");
    out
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
            rewrite_control(b"a=T,f=24,s=1,v=1,C=1,q=2,m=1"),
            b"a=T,f=24,s=1,v=1,C=1,q=2,t=t"
        );
    }

    #[test]
    fn an_inline_image_becomes_a_temp_file() {
        let mut relay = Relay::new(std::env::temp_dir());
        let mut buf = b"\x1b_Ga=T,f=24,s=1,v=1;AP8A\x1b\\".to_vec();
        let mut out = Vec::new();
        relay.pump(&mut buf, &mut out).unwrap();
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("t=t"), "{text:?}");
        assert!(!text.contains("AP8A"), "{text:?}");
        let path = temp_path(&out);
        assert_eq!(std::fs::read(path).unwrap(), b"\x00\xff\x00");
    }

    #[test]
    fn chunked_images_are_joined() {
        let mut relay = Relay::new(std::env::temp_dir());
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
        let mut relay = Relay::new(std::env::temp_dir());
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
