//! buffer.c Fbuffer_swap_text: two buffers exchange their text.
//!
//! A buffer object is its text (with point, narrowing, markers, overlays,
//! properties and modification counts) and its identity (name, liveness,
//! per-buffer variables, tables and keymap). Unibyteness is the object's
//! kind, so it travels with the text, as GNU swaps
//! `enable_multibyte_characters`: the two objects trade places in the
//! arena and their identities go back.
use super::*;
use crate::data::Object;

/// What stays with a buffer when its text leaves.
struct Identity {
    name: Option<String>,
    name_slot: Option<usize>,
    display_id: u64,
    live: bool,
    inhibit_buffer_hooks: bool,
    window_named: bool,
    order_node: Option<u32>,
    terminal: Option<u64>,
    per_buffer: crate::forwarded::PerBuffer,
    case_tables: [Value; 4],
    local_keymap: Value,
    syntax_table: Value,
    category_table: Value,
}

fn take_identity(object: &mut Object) -> Identity {
    macro_rules! take {
        ($b:expr) => {{
            let state = &mut $b.state;
            state.defun_start = None;
            Identity {
                name: state.name.take(),
                name_slot: state.name_slot.take(),
                display_id: state.display_id,
                live: state.live,
                inhibit_buffer_hooks: state.inhibit_buffer_hooks,
                window_named: state.window_named,
                order_node: state.order_node,
                terminal: state.terminal,
                per_buffer: std::mem::take(&mut $b.per_buffer),
                case_tables: $b.case_tables,
                local_keymap: $b.local_keymap,
                syntax_table: $b.syntax_table,
                category_table: $b.category_table,
            }
        }};
    }
    match object {
        Object::Buffer(b) => take!(b),
        Object::ByteBuffer(b) => take!(b),
        _ => unreachable!("a buffer"),
    }
}

fn put_identity(object: &mut Object, id: Identity) {
    macro_rules! put {
        ($b:expr) => {{
            $b.state.name = id.name;
            $b.state.name_slot = id.name_slot;
            $b.state.display_id = id.display_id;
            $b.state.live = id.live;
            $b.state.inhibit_buffer_hooks = id.inhibit_buffer_hooks;
            $b.state.window_named = id.window_named;
            $b.state.order_node = id.order_node;
            $b.state.terminal = id.terminal;
            $b.per_buffer = id.per_buffer;
            $b.case_tables = id.case_tables;
            $b.local_keymap = id.local_keymap;
            $b.syntax_table = id.syntax_table;
            $b.category_table = id.category_table;
        }};
    }
    match object {
        Object::Buffer(b) => put!(b),
        Object::ByteBuffer(b) => put!(b),
        _ => unreachable!("a buffer"),
    }
}

fn per_buffer(object: &mut Object) -> &mut crate::forwarded::PerBuffer {
    match object {
        Object::Buffer(b) => &mut b.per_buffer,
        Object::ByteBuffer(b) => &mut b.per_buffer,
        _ => unreachable!("a buffer"),
    }
}

fn state(object: &mut Object) -> &mut bytes::BufferState {
    match object {
        Object::Buffer(b) => &mut b.state,
        Object::ByteBuffer(b) => &mut b.state,
        _ => unreachable!("a buffer"),
    }
}

/// The per-buffer variables GNU swaps with the text.
const TEXT_VARIABLES: &[&str] = &[
    "buffer-undo-list", "mark-active", "bidi-display-reordering",
    "bidi-paragraph-direction", "bidi-paragraph-separate-re", "bidi-paragraph-start-re",
];

impl Vm {
    /// Swap the current buffer's text with OTHER's (Fbuffer_swap_text).
    pub(crate) fn buffer_swap_text(&mut self, other: Value) -> std::result::Result<(), prim::Fault> {
        use prim::Fault;
        // The current buffer resolved as everywhere else: nil makes
        // `*scratch*` current, so no index is taken from nil.
        let ia = self.buffer_index().map_err(Fault::Error)?;
        let current = self.buffer_cell();
        if !matches!(self.object_if(other), Some(Object::Buffer(_) | Object::ByteBuffer(_))) {
            return Err(Fault::Wrong("bufferp", other));
        }
        if !self.live_buffer_value(other) { return Err(Fault::Error("Cannot swap a dead buffer’s text".into())); }
        for buffer in [other, current] {
            match self.object_if(buffer) {
                Some(Object::Buffer(b)) if b.base != Value::NIL => return Err(Fault::Error("Cannot swap indirect buffers’s text".into())),
                Some(Object::Buffer(b)) if !b.indirect.is_empty() => return Err(Fault::Error("One of the buffers to swap has indirect buffers".into())),
                // VM2-IFC-HELD1: insert-file-contents holds its text buffer.
                Some(Object::ByteBuffer(b)) if b.held.is_some() =>
                    return Err(Fault::Error("VM2 cannot swap text while insert-file-contents decides its coding".into())),
                _ => {}
            }
        }
        // OTHER is a live buffer (checked above), so its index is at least 1.
        let ib = other.index(0).map_err(Fault::Error)? - 1;
        let mut members = self.buffer_referrers(ia);
        members.extend(self.buffer_referrers(ib));
        members.sort_unstable();
        members.dedup();
        if ia != ib {
            self.objects.swap(ia, ib);
            let (a, b) = (take_identity(self.objects.entry_mut(ia)), take_identity(self.objects.entry_mut(ib)));
            put_identity(self.objects.entry_mut(ia), b);
            put_identity(self.objects.entry_mut(ib), a);
            // The identities came back; the text's variables go with it.
            let slots: Vec<u16> = TEXT_VARIABLES.iter().filter_map(|name| match crate::forwarded::Forwarded::lookup(name) {
                Some(crate::forwarded::Fwd::Buffer(i)) => Some(i),
                _ => None,
            }).collect();
            let mut b_vars = std::mem::take(per_buffer(self.objects.entry_mut(ib)));
            per_buffer(self.objects.entry_mut(ia)).swap_text_slots(&mut b_vars, &slots);
            *per_buffer(self.objects.entry_mut(ib)) = b_vars;
            // The markers and overlays of each text now belong to the other.
            let swapped = |b: Value| if b == current { Some(other) } else if b == other { Some(current) } else { None };
            for i in members {
                let to = match self.objects.entry_mut(i) {
                    Object::Marker(m) => swapped(m.buffer).inspect(|&to| m.buffer = to),
                    Object::Overlay(o) => swapped(o.buffer).inspect(|&to| o.buffer = to),
                    _ => None,
                };
                if let Some(to) = to { self.note_referrer(to, i); }
            }
        }
        for index in [ia, ib] { state(self.objects.entry_mut(index)).record_change(true); }
        // A window's markers stay in its own buffer: point at BEGV and the
        // start at 1, as set-window-buffer starts (VM2-WB1).
        let windows: Vec<Value> = self.referrers().windows.clone().into_iter().filter_map(|i| match &self.objects[i] {
            Object::Window(w) if !w.dead && (w.buffer == current || w.buffer == other) => Some(Value::reference(i + 1, 0)),
            _ => None,
        }).collect();
        for window in windows {
            let (buffer, point, start, id) = { let w = self.window(window).map_err(Fault::Error)?; (w.buffer, w.point, w.start, w.id) };
            // Its text changed with no edit its snapshot's key could see.
            self.display_state.forget_window(id);
            let begv = Value::integer(self.buffer_begv(buffer).map_err(Fault::Error)?).map_err(Fault::Error)?;
            self.set_marker_object(point, begv, buffer).map_err(Fault::Error)?;
            self.set_marker_object(start, Value::integer(1).map_err(Fault::Error)?, buffer).map_err(Fault::Error)?;
        }
        self.display_state.version += 1;
        Ok(())
    }

    /// BUFFER's accessible start as a character position.
    fn buffer_begv(&self, buffer: Value) -> Result<i64> {
        let text = self.text(buffer)?;
        text.position(text.accessible().start)
    }
}

#[cfg(test)]
mod tests {
    use crate::Vm;

    /// The first form of a fresh VM finds its `*scratch*' not yet made, the
    /// current buffer nil: `buffer-swap-text' swaps with the `*scratch*' nil
    /// resolves to, and takes no index from nil.
    #[test]
    fn swapping_text_as_the_first_form_swaps_with_scratch() {
        let mut vm = Vm::new();
        let swapped = vm.eval_source_raw("(let ((b (get-buffer-create \"swap-target\" t))) (buffer-swap-text b) (insert \"here\") \
            (list (buffer-name) (buffer-string) (buffer-size b)))").unwrap();
        assert_eq!(vm.display(swapped).unwrap(), "(\"*scratch*\" \"here\" 0)");
    }
    /// A window reset reads BEGV alone: one byte-to-character conversion, not
    /// one for ZV as well.
    #[test]
    fn begv_converts_only_the_start() {
        let mut vm = Vm::new();
        let buffer = vm.eval_source_raw("(progn (insert \"aéλz\") (narrow-to-region 2 4) (current-buffer))").unwrap();
        let before = crate::text::char_conversions();
        assert_eq!(vm.buffer_begv(buffer).unwrap(), 2);
        assert_eq!(crate::text::char_conversions() - before, 1);
    }
}
