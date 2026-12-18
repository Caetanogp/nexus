//! A strict walker over protobuf's wire format, for files that agents write without a public schema (Antigravity's
//! conversation databases). It reads one field at a time and never guesses a message's type: the caller names the path
//! it walks, and every other field is skipped by its length.

/// Bytes that are not a well-formed protobuf on the path the reader walks.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Malformed;

/// One field's value as the walker sees it: a varint, the bytes of a length-delimited field (never looked into unless
/// the caller walks it), or a fixed-size value it skipped.
pub(crate) enum Wire<'a> {
    Varint(u64),
    Delimited(&'a [u8]),
    Fixed,
}

/// A protobuf message's fields, one at a time.
pub(crate) struct Fields<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Fields<'a> {
    pub(crate) fn of(bytes: &'a [u8]) -> Fields<'a> {
        Fields { bytes, at: 0 }
    }

    fn varint(&mut self) -> Result<u64, Malformed> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = *self.bytes.get(self.at).ok_or(Malformed)?;
            self.at += 1;
            // The tenth byte holds only the 64th bit.
            if shift == 63 && byte > 1 {
                return Err(Malformed);
            }
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(Malformed)
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], Malformed> {
        let end = self.at.checked_add(len).ok_or(Malformed)?;
        let taken = self.bytes.get(self.at..end).ok_or(Malformed)?;
        self.at = end;
        Ok(taken)
    }

    /// The next field's number and value; `None` at the end. Groups (wire types 3 and 4) are malformed here: no field
    /// a reader walks is one, and a reader cannot skip one without parsing it.
    pub(crate) fn next(&mut self) -> Result<Option<(u64, Wire<'a>)>, Malformed> {
        if self.at == self.bytes.len() {
            return Ok(None);
        }
        let key = self.varint()?;
        let field = key >> 3;
        if field == 0 {
            return Err(Malformed);
        }
        let value = match key & 7 {
            0 => Wire::Varint(self.varint()?),
            1 => {
                self.take(8)?;
                Wire::Fixed
            }
            2 => {
                let len = usize::try_from(self.varint()?).map_err(|_| Malformed)?;
                Wire::Delimited(self.take(len)?)
            }
            5 => {
                self.take(4)?;
                Wire::Fixed
            }
            _ => return Err(Malformed),
        };
        Ok(Some((field, value)))
    }
}
