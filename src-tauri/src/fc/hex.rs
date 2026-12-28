//! Intel HEX to one contiguous image.

pub struct Hex {
    pub address: u32,
    pub bytes: Vec<u8>,
}

/// Gaps are filled with 0xff, the value of erased flash.
pub fn parse(text: &str) -> Result<Hex, String> {
    let mut parts: Vec<(u32, Vec<u8>)> = Vec::new();
    let mut base = 0u32;
    let mut ended = false;
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let bad = |what: &str| format!("HEX line {}: {what}", n + 1);
        let body = line.strip_prefix(':').ok_or_else(|| bad("no colon"))?;
        if body.len() % 2 != 0 || !body.is_ascii() {
            return Err(bad("odd length"));
        }
        let raw: Vec<u8> = (0..body.len()).step_by(2).map(|i| u8::from_str_radix(&body[i..i + 2], 16)).collect::<Result<_, _>>().map_err(|_| bad("not hexadecimal"))?;
        if raw.len() < 5 || raw.len() != raw[0] as usize + 5 {
            return Err(bad("wrong length"));
        }
        if raw.iter().fold(0u8, |a, b| a.wrapping_add(*b)) != 0 {
            return Err(bad("checksum"));
        }
        let data = &raw[4..raw.len() - 1];
        let word = || data.iter().fold(0u32, |a, b| a << 8 | *b as u32);
        match raw[3] {
            0 => {
                let at = base + u32::from(raw[1]) * 256 + u32::from(raw[2]);
                match parts.last_mut() {
                    Some((start, bytes)) if *start + bytes.len() as u32 == at => bytes.extend_from_slice(data),
                    _ => parts.push((at, data.to_vec())),
                }
            }
            1 => {
                ended = true;
                break;
            }
            2 if data.len() == 2 => base = word() << 4,
            4 if data.len() == 2 => base = word() << 16,
            3 | 5 => {}
            _ => return Err(bad("unknown record")),
        }
    }
    if !ended {
        return Err("The HEX file is cut off: it has no end record".into());
    }
    parts.sort_by_key(|p| p.0);
    let (Some(first), Some(last)) = (parts.first(), parts.last()) else { return Err("The HEX file is empty".into()) };
    let address = first.0;
    let size = (last.0 - address) as usize + last.1.len();
    if size > 16 * 1024 * 1024 {
        return Err("The HEX file covers more than 16 MB".into());
    }
    let mut bytes = vec![0xff; size];
    let mut end = address;
    for (at, data) in &parts {
        if *at < end {
            return Err("The HEX file writes one address twice".into());
        }
        let from = (at - address) as usize;
        bytes[from..from + data.len()].copy_from_slice(data);
        end = at + data.len() as u32;
    }
    Ok(Hex { address, bytes })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_join_and_errors_are_named() {
        let ok = ":020000040800F2\n:0400000001020304F2\n:02000800AABB91\n:00000001FF\n";
        let h = parse(ok).unwrap();
        assert_eq!(h.address, 0x0800_0000);
        assert_eq!(h.bytes, [1, 2, 3, 4, 0xff, 0xff, 0xff, 0xff, 0xaa, 0xbb]);
        assert!(parse(&ok.replace("F2\n:02000800", "F3\n:02000800")).is_err());
        assert!(parse(ok.trim_end_matches(":00000001FF\n")).err().unwrap().contains("cut off"));
        assert!(parse("").is_err());
    }
}
