//! Revisioned row edits for sessions and helpers that agree on version 2.

use alacritty_terminal::grid::{ReflowedRow, SourceSpan};
use romacs_record::{Error, Reader, Writer};

use super::{Push, Row, kind, read_row, write_row};

/// Bounds reassembly of the row-order header. Cells arrive separately.
pub const MAX_DAMAGE_BYTES: usize = 128 << 20;
const PACKET: usize = 1 << 20;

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
    pub fn header_fits(&self) -> bool {
        let mut bytes = 1024 + self.state.colors.len() * 5;
        for grid in &self.grids {
            bytes += (grid.history.len() + grid.screen.len()) * 8;
            for row in &grid.reflow {
                bytes += 20 + row.sources.len() * 20;
                if bytes > MAX_DAMAGE_BYTES { return false; }
            }
        }
        bytes <= MAX_DAMAGE_BYTES
    }

    pub fn write_frames(mut self, mut send: impl FnMut(u16, &[u8]) -> bool) -> bool {
        let rows = self.grids.iter_mut().map(|grid| std::mem::take(&mut grid.rows)).collect::<Vec<_>>();
        let header = Writer::default().u32(count(rows.first().map_or(0, Vec::len)))
            .u32(count(rows.get(1).map_or(0, Vec::len))).bytes(&self.encode()).finish();
        if header.len() > MAX_DAMAGE_BYTES { return false; }
        let mut pieces = header.chunks(PACKET).peekable();
        while let Some(piece) = pieces.next() {
            let kind = if pieces.peek().is_some() { kind::PART } else { kind::DAMAGE };
            if !send(kind, piece) { return false; }
        }
        for (grid, rows) in rows.into_iter().enumerate() {
            if !write_grid_rows(grid as u8, rows, PACKET, &mut send) { return false; }
        }
        send(kind::COMMIT, &[])
    }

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

fn write_grid_rows(index: u8, rows: Vec<(u64, Row)>, packet_size: usize,
                   send: &mut impl FnMut(u16, &[u8]) -> bool) -> bool {
    let mut packet = Vec::new();
    for (id, row) in rows {
        let bytes = write_row(Writer::default().u8(index).u64(id), &row).finish();
        if !packet.is_empty() && packet.len() + bytes.len() > packet_size {
            if !send(kind::ROWS, &packet) { return false; }
            packet.clear();
        }
        packet.extend_from_slice(&bytes);
    }
    packet.is_empty() || send(kind::ROWS, &packet)
}

pub struct Incoming {
    damage: Damage,
    remaining: [u32; 2],
}

impl Incoming {
    pub fn resets(&self) -> bool { self.damage.base == 0 }

    pub fn start(bytes: &[u8]) -> Result<Self, Error> {
        let mut reader = Reader(bytes);
        let remaining = [reader.u32()?, reader.u32()?];
        let damage = Damage::decode(reader.bytes()?)?;
        if !reader.is_empty() { return Err(Error::Truncated); }
        for (index, &count) in remaining.iter().enumerate() {
            let available = damage.grids.get(index).map_or(0, |grid| grid.screen.len() + grid.history.len());
            if count as usize > available || damage.grids.get(index).is_some_and(|grid| !grid.rows.is_empty()) {
                return Err(Error::Truncated);
            }
        }
        Ok(Self { damage, remaining })
    }

    pub fn push(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let mut reader = Reader(bytes);
        while !reader.is_empty() {
            let index = usize::from(reader.u8()?);
            let count = self.remaining.get_mut(index).ok_or(Error::Truncated)?;
            if *count == 0 { return Err(Error::Truncated); }
            let grid = self.damage.grids.get_mut(index).ok_or(Error::Truncated)?;
            let id = reader.u64()?;
            let row = read_row(&mut reader)?;
            if row.len() > usize::from(self.damage.state.columns) { return Err(Error::Truncated); }
            grid.rows.push((id, row));
            *count -= 1;
        }
        Ok(())
    }

    pub fn finish(self) -> Result<Damage, Error> {
        if self.remaining != [0; 2] { return Err(Error::Truncated); }
        Ok(self.damage)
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
            writer = writer.u64(row.id).u64(row.hard_break.unwrap_or(0)).u32(count(row.sources.len()));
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
            let hard_break = r.u64()?;
            let sources = read_many(r, |r| Ok(SourceSpan {
                old_row: r.u64()?,
                old_column: r.u32()? as usize,
                new_column: r.u32()? as usize,
                columns: r.u32()? as usize,
            }))?;
            Ok(ReflowedRow { id, sources, hard_break: (hard_break != 0).then_some(hard_break) })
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
                    hard_break: Some(4),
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

    #[test]
    fn changed_rows_stream_under_one_revision_and_require_a_complete_commit() {
        let damage = sample();
        let mut frames = Vec::new();
        assert!(damage.clone().write_frames(|kind, payload| {
            frames.push((kind, payload.to_vec()));
            true
        }));
        assert_eq!(frames.iter().map(|frame| frame.0).collect::<Vec<_>>(), [kind::DAMAGE, kind::ROWS, kind::COMMIT]);
        assert!(Incoming::start(&frames[0].1).unwrap().finish().is_err());
        let mut incoming = Incoming::start(&frames[0].1).unwrap();
        incoming.push(&frames[1].1).unwrap();
        assert!(incoming.push(&frames[1].1).is_err());
        assert_eq!(incoming.finish(), Ok(damage));
    }
}
