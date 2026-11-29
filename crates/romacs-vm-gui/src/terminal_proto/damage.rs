//! Revisioned row edits for sessions and helpers that agree on version 2.

use alacritty_terminal::grid::{ReflowedRow, SourceSpan};
use romacs_record::{Error, Reader, Writer};

use super::{Push, Row, read_row, write_row};

/// Bounds the whole transaction, including all pieces of a PUSH.
pub const MAX_DAMAGE_BYTES: usize = 128 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Damage {
    /// Zero starts an independent publication after attach or resync.
    pub base: u64,
    /// Terminal metadata. Identified cell data lives in the grid edits.
    pub state: Push,
    pub grids: Vec<GridDamage>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GridDamage {
    pub alternate: bool,
    pub cleared: bool,
    pub reflowed: bool,
    pub drop_history: u32,
    pub keep_history: u32,
    pub history: Vec<u64>,
    pub screen: Vec<u64>,
    pub cursor_line: u16,
    pub cursor_column: u16,
    pub cursor_wraps: bool,
    pub rows: Vec<(u64, Row)>,
    pub reflow: Vec<ReflowedRow>,
}

fn count(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

fn read_many<T>(reader: &mut Reader<'_>, mut read: impl FnMut(&mut Reader<'_>) -> Result<T, Error>) -> Result<Vec<T>, Error> {
    let mut values = Vec::new();
    for _ in 0..reader.u32()? {
        values.push(read(reader)?);
    }
    Ok(values)
}

fn write_ids(mut writer: Writer, ids: &[u64]) -> Writer {
    writer = writer.u32(count(ids.len()));
    for &id in ids {
        writer = writer.u64(id);
    }
    writer
}

impl Damage {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut writer = Writer::default().u64(self.base).bytes(&self.state.encode()).u32(count(self.grids.len()));
        for grid in &self.grids {
            writer = grid.write(writer);
        }
        writer.finish()
    }

    /// Decode exactly one revision. The session validates it against the
    /// committed row order before applying it.
    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > MAX_DAMAGE_BYTES {
            return Err(Error::Oversized(count(bytes.len())));
        }
        let mut reader = Reader(bytes);
        let base = reader.u64()?;
        let state = Push::decode(reader.bytes()?)?;
        if state.revision <= base || state.columns < 2 || state.rows == 0 || !state.lines.is_empty() {
            return Err(Error::Truncated);
        }
        let grids = read_many(&mut reader, GridDamage::read)?;
        if !reader.is_empty() || grids.len() > 2
            || (grids.len() == 2 && grids[0].alternate == grids[1].alternate)
        {
            return Err(Error::Truncated);
        }
        Ok(Self { base, state, grids })
    }
}

impl GridDamage {
    fn write(&self, mut writer: Writer) -> Writer {
        writer = writer.u8(u8::from(self.alternate)).u8(u8::from(self.cleared)).u8(u8::from(self.reflowed))
            .u32(self.drop_history).u32(self.keep_history)
            .u16(self.cursor_line).u16(self.cursor_column).u8(u8::from(self.cursor_wraps));
        writer = write_ids(writer, &self.history);
        writer = write_ids(writer, &self.screen);
        writer = writer.u32(count(self.rows.len()));
        for (id, row) in &self.rows {
            writer = write_row(writer.u64(*id), row);
        }
        writer = writer.u32(count(self.reflow.len()));
        for row in &self.reflow {
            writer = writer.u64(row.id).u32(count(row.sources.len()));
            for span in &row.sources {
                writer = writer.u64(span.old_row).u32(count(span.old_column))
                    .u32(count(span.new_column)).u32(count(span.columns));
            }
        }
        writer
    }

    fn read(reader: &mut Reader<'_>) -> Result<Self, Error> {
        let alternate = boolean(reader)?;
        let cleared = boolean(reader)?;
        let reflowed = boolean(reader)?;
        let (drop_history, keep_history) = (reader.u32()?, reader.u32()?);
        let (cursor_line, cursor_column, cursor_wraps) = (reader.u16()?, reader.u16()?, boolean(reader)?);
        let history = read_many(reader, |r| r.u64())?;
        let screen = read_many(reader, |r| r.u64())?;
        let rows = read_many(reader, |r| Ok((r.u64()?, read_row(r)?)))?;
        let reflow = read_many(reader, |r| {
            let id = r.u64()?;
            let sources = read_many(r, |r| Ok(SourceSpan {
                old_row: r.u64()?,
                old_column: r.u32()? as usize,
                new_column: r.u32()? as usize,
                columns: r.u32()? as usize,
            }))?;
            Ok(ReflowedRow { id, sources })
        })?;
        Ok(Self { alternate, cleared, reflowed, drop_history, keep_history, history, screen, cursor_line,
            cursor_column, cursor_wraps, rows, reflow })
    }
}

fn boolean(reader: &mut Reader<'_>) -> Result<bool, Error> {
    match reader.u8()? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(Error::Truncated),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Damage {
        Damage {
            base: 7,
            state: Push { revision: 8, columns: 40, rows: 2, ..Push::default() },
            grids: vec![GridDamage {
                alternate: false,
                cleared: false,
                reflowed: true,
                drop_history: 1,
                keep_history: 9_999,
                history: vec![2],
                screen: vec![3, 4],
                cursor_line: 1,
                cursor_column: 4,
                cursor_wraps: false,
                rows: vec![(4, vec![super::super::Cell { c: '界', ..super::super::Cell::default() }])],
                reflow: vec![ReflowedRow {
                    id: 4,
                    sources: vec![SourceSpan {
                        old_row: 4, old_column: 0, new_column: 5, columns: 4,
                    }],
                }],
            }],
        }
    }

    #[test]
    fn roundtrip_with_untouched_rows_omitted() {
        let damage = sample();
        assert_eq!(Damage::decode(&damage.encode()), Ok(damage));
    }

    #[test]
    fn a_generation_cannot_refer_to_itself() {
        let mut damage = sample();
        damage.base = damage.state.revision;
        assert!(Damage::decode(&damage.encode()).is_err());
    }

    #[test]
    fn refused_transactions_cannot_hide_trailing_or_truncated_fields() {
        let bytes = sample().encode();
        assert!(Damage::decode(&bytes[..bytes.len() - 1]).is_err());
        let mut extended = bytes;
        extended.push(0);
        assert!(Damage::decode(&extended).is_err());
    }
}
