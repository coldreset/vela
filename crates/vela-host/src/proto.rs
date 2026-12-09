//! A 60-line reader for the subset of protobuf wire format that
//! `payload.bin` manifests use. No codegen, no build step, no dependency.

/// One field out of a protobuf message.
#[derive(Clone, Copy, Debug)]
pub struct Field<'a> {
    pub number: u64,
    pub wire: u8,
    pub varint: u64,
    pub bytes: &'a [u8],
}

/// Read a base-128 varint.
pub fn read_varint(buf: &[u8], pos: &mut usize) -> Option<u64> {
    let mut out = 0u64;
    let mut shift = 0u32;
    loop {
        let byte = *buf.get(*pos)?;
        *pos += 1;
        out |= ((byte & 0x7f) as u64) << shift;
        if byte & 0x80 == 0 {
            return Some(out);
        }
        shift += 7;
        if shift > 63 {
            return None;
        }
    }
}

/// Walk every field in a message, top level only.
pub fn walk(buf: &[u8], mut f: impl FnMut(Field<'_>)) {
    let mut pos = 0usize;
    while pos < buf.len() {
        let Some(key) = read_varint(buf, &mut pos) else {
            break;
        };
        let number = key >> 3;
        let wire = (key & 0x7) as u8;
        let mut field = Field {
            number,
            wire,
            varint: 0,
            bytes: &[],
        };
        match wire {
            0 => match read_varint(buf, &mut pos) {
                Some(v) => field.varint = v,
                None => break,
            },
            1 => {
                if pos + 8 > buf.len() {
                    break;
                }
                field.bytes = &buf[pos..pos + 8];
                pos += 8;
            }
            2 => {
                let Some(len) = read_varint(buf, &mut pos) else {
                    break;
                };
                let len = len as usize;
                if pos + len > buf.len() {
                    break;
                }
                field.bytes = &buf[pos..pos + len];
                pos += len;
            }
            5 => {
                if pos + 4 > buf.len() {
                    break;
                }
                field.bytes = &buf[pos..pos + 4];
                pos += 4;
            }
            _ => break, // groups are not used by update_engine
        }
        f(field);
    }
}

/// Length-delimited field as UTF-8, if it is valid.
pub fn as_str(bytes: &[u8]) -> Option<&str> {
    std::str::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_varints() {
        let mut pos = 0;
        assert_eq!(read_varint(&[0x00], &mut pos), Some(0));
        let mut pos = 0;
        assert_eq!(read_varint(&[0xac, 0x02], &mut pos), Some(300));
        let mut pos = 0;
        assert_eq!(
            read_varint(&[0xff, 0xff, 0xff, 0xff, 0x0f], &mut pos),
            Some(u32::MAX as u64)
        );
    }

    #[test]
    fn walks_mixed_fields() {
        // field 1 varint 7, field 2 string "hi", field 3 fixed64
        let msg = [
            0x08, 0x07, 0x12, 0x02, b'h', b'i', 0x19, 1, 2, 3, 4, 5, 6, 7, 8,
        ];
        let mut seen = Vec::new();
        walk(&msg, |f| seen.push((f.number, f.wire)));
        assert_eq!(seen, vec![(1, 0), (2, 2), (3, 1)]);
    }
}
