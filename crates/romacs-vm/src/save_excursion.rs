//! GNU editfns.c:776-840: an excursion is a left-biased point marker,
//! not a numeric position or a binding of the current-buffer slot.
use crate::{Builder, Form, Op, Primitive, Result, Value, Vm, anchors::Bias, annotations::Marker, coordinates::ByteOffset, data::Object};

impl Vm {
    // Use immutable native callable constants: rebinding Lisp function cells
    // inside BODY must not intercept a special form's save/restore machinery.
    fn excursion_call(b: &mut Builder, primitive: Primitive, args: &[usize]) -> usize {
        Self::native_call(b, Value::reference(primitive as usize, 6), args)
    }
    pub(super) fn native_call(b: &mut Builder, callable: Value, args: &[usize]) -> usize {
        let target = b.reg();
        b.emit(Op::Const(target, callable));
        let start = b.next;
        for &arg in args {
            let r = b.reg();
            b.emit(Op::Move(r, arg));
        }
        let dest = b.reg();
        b.emit(Op::Call(dest, target, start, args.len()));
        dest
    }

    pub(super) fn save_excursion(&mut self, b: &mut Builder, body: &[crate::node::Node<'_>]) -> Result<usize> {
        use Primitive::*;
        let subr = |name| crate::prim::subr_named(name).expect("save-excursion subr");
        let marker = Self::native_call(b, subr("romacs--save-excursion"), &[]);
        let window = Self::excursion_call(b, SelectedWindow, &[]);
        let shown = Self::excursion_call(b, WindowBuffer, &[window]);
        let original = Self::native_call(b, subr("current-buffer"), &[]);
        let was_shown = Self::excursion_call(b, Eq, &[shown, original]);
        let dest = b.reg();
        let protect = b.emit(Op::Protect(dest, 0, 0));
        let result = self.progn_nodes(b, body)?;
        b.emit(Op::LeaveProtect(result));
        let cleanup = b.code.len();
        let buffer = Self::native_call(b, subr("romacs--restore-excursion"), &[marker]);
        let dead = b.emit(Op::Unless(buffer, 0));
        let not_shown = b.emit(Op::Unless(was_shown, 0));
        let live = Self::excursion_call(b, WindowLiveP, &[window]);
        let dead_window = b.emit(Op::Unless(live, 0));
        let selected = Self::excursion_call(b, SelectedWindow, &[]);
        let same = Self::excursion_call(b, Eq, &[window, selected]);
        let different = b.emit(Op::Unless(same, 0));
        let same_window = b.emit(Op::Jump(0));
        b.code[different] = Op::Unless(same, b.code.len());
        let shown_now = Self::excursion_call(b, WindowBuffer, &[window]);
        let still_shown = Self::excursion_call(b, Eq, &[shown_now, buffer]);
        let changed = b.emit(Op::Unless(still_shown, 0));
        let restored = Self::native_call(b, subr("point"), &[]);
        Self::excursion_call(b, SetWindowPoint, &[window, restored]);
        let end = b.code.len();
        for (branch, reg) in [(dead, buffer), (not_shown, was_shown), (dead_window, live), (changed, still_shown)] {
            b.code[branch] = Op::Unless(reg, end);
        }
        b.code[same_window] = Op::Jump(end);
        b.emit(Op::ResumeExit);
        b.code[protect] = Op::Protect(dest, cleanup, b.code.len());
        Ok(dest)
    }
}

impl Vm {
    /// F's body, when F is a `save-match-data` form the compiler makes
    /// itself (`match_save.rs`): its macro's expander is still subr.el's,
    /// which subr.el marks as its own (`romacs-native-form`). The macro stays for
    /// `macroexpand` and its callers, and one redefined is expanded.
    pub(super) fn native_save_match_data<'f>(&mut self, f: &'f Form) -> Option<&'f [Form]> {
        let Form::List(items) = f else { return None };
        let (Form::Sym(head), body) = items.split_first()? else { return None };
        if head != "save-match-data" { return None; }
        let slot = *self.names.get(head)?;
        let function = self.slots[slot].function;
        let key = self.intern("romacs-native-form");
        let mark = self.symbol_property(Value::reference(slot + 1, 7), key).ok()?;
        (self.macros.contains(&slot) && mark == function).then_some(body)
    }

    /// subr.el `save-match-data`: save the match data, run BODY, and restore
    /// it on every exit. The match buffer stays in a register of its own,
    /// rooted while BODY runs, for the restore.
    pub(super) fn save_match_data(&mut self, b: &mut Builder, body: &[Form]) -> Result<usize> {
        let subr = |name| crate::prim::subr_named(name).ok_or("save-match-data subr");
        let buffer = b.reg();
        b.emit(Op::Global(buffer, self.names["#:vm2-match-buffer"]));
        let saved = Self::native_call(b, subr("romacs--save-match-data")?, &[buffer]);
        let dest = b.reg();
        let protect = b.emit(Op::Protect(dest, 0, 0));
        let result = self.progn(b, body)?;
        b.emit(Op::LeaveProtect(result));
        let cleanup = b.code.len();
        Self::native_call(b, subr("romacs--restore-match-data")?, &[saved, buffer]);
        b.emit(Op::ResumeExit);
        b.code[protect] = Op::Protect(dest, cleanup, b.code.len());
        Ok(dest)
    }

    /// editfns.c save_excursion_save: a left-biased marker at point.
    pub(crate) fn save_excursion_data(&mut self) -> Result<Value> {
        let index = self.buffer_index()?;
        let buffer = self.buffer_cell();
        let point = match &self.objects[index] {
            Object::Buffer(t) => t.point,
            Object::ByteBuffer(b) => b.point,
            _ => return Err("buffer required".into()),
        };
        let anchor = self.marker_anchors_mut(buffer)?.create(point.0 as u32, Bias::Left).expect("excursion anchor");
        Ok(self.allocate_object(Object::Marker(Box::new(Marker { buffer, anchor: Some(anchor), bias: Bias::Left , last_position: 0 }))))
    }

    /// editfns.c save_excursion_restore's buffer and point half: unless the
    /// buffer was killed, make it current and move point to the saved
    /// position (clipped to the accessible portion, as goto-char does), then
    /// detach the marker. Returns the buffer, or nil when it was killed.
    pub(crate) fn restore_excursion_data(&mut self, data: Value) -> Result<Value> {
        let buffer = self.marker(data)?.buffer;
        if buffer == Value::NIL { return Ok(Value::NIL); }
        self.require_live_buffer(buffer)?;
        self.set_buffer_cell(buffer);
        let at = ByteOffset(self.marker_byte(self.marker(data)?)?.ok_or("invalid marker anchor")?);
        match self.object_mut(buffer)? {
            Object::Buffer(t) => {
                let accessible = t.accessible();
                t.point = at.clamp(accessible.start, accessible.end);
            }
            Object::ByteBuffer(b) => b.point = at.clamp(b.restriction.start, b.restriction.end),
            _ => unreachable!(),
        }
        self.set_marker_object(data, Value::NIL, Value::NIL)?;
        self.display_state.version += 1;
        Ok(buffer)
    }

    /// GNU editfns.c Fsave_restriction: save the restriction, run BODY, and
    /// restore it on every exit. Cleanup does not change the current buffer.
    pub(super) fn save_restriction(&mut self, b: &mut Builder, body: &[crate::node::Node<'_>]) -> Result<usize> {
        let subr = |name| crate::prim::subr_named(name).expect("save-restriction subr");
        let saved = Self::native_call(b, subr("romacs--save-restriction"), &[]);
        let dest = b.reg();
        let protect = b.emit(Op::Protect(dest, 0, 0));
        let result = self.progn_nodes(b, body)?;
        b.emit(Op::LeaveProtect(result));
        let cleanup = b.code.len();
        Self::native_call(b, subr("romacs--restore-restriction"), &[saved]);
        b.emit(Op::ResumeExit);
        b.code[protect] = Op::Protect(dest, cleanup, b.code.len());
        Ok(dest)
    }

    /// editfns.c `save_restriction_save`: `save_restriction_save_1`'s current
    /// buffer when it is not narrowed, else (BEG . END), a left-biased
    /// marker at BEGV and a right-biased one at ZV; then the buffer and its
    /// labeled restrictions (`prim/leaf/labeled_restrictions.rs`), as
    /// (DATA BUFFER . LABELS), unless it is neither narrowed nor labeled,
    /// when it is the buffer alone. The buffer is kept apart from the
    /// markers, which `buffer-swap-text` moves to the other buffer.
    pub(crate) fn save_restriction_data(&mut self) -> Result<Value> {
        let index = self.buffer_index()?;
        let restriction = self.saved_restriction(index)?;
        let labeled = self.labeled_restrictions(index);
        let buffer = self.buffer_cell();
        if restriction == buffer && labeled == Value::NIL { return Ok(buffer); }
        let labels = self.alloc_cons(buffer, labeled);
        Ok(self.alloc_cons(restriction, labels))
    }

    /// `save_restriction_save_1`.
    fn saved_restriction(&mut self, index: usize) -> Result<Value> {
        let buffer = self.buffer_cell();
        let bounds = match &self.objects[index] {
            Object::Buffer(t) if t.accessible() != (ByteOffset(0)..ByteOffset(t.len_bytes())) => t.accessible(),
            Object::ByteBuffer(b) if b.restriction != (ByteOffset(0)..ByteOffset(b.bytes.len())) => b.restriction.clone(),
            _ => return Ok(buffer),
        };
        let tree = self.marker_anchors_mut(buffer)?;
        let beg = tree.create(bounds.start.0 as u32, Bias::Left).expect("restriction anchor");
        let end = tree.create(bounds.end.0 as u32, Bias::Right).expect("restriction anchor");
        let [beg, end] = [(beg, Bias::Left), (end, Bias::Right)].map(|(anchor, bias)| {
            self.allocate_object(Object::Marker(Box::new(Marker { buffer, anchor: Some(anchor), bias, last_position: 0 })))
        });
        Ok(self.alloc_cons(beg, end))
    }

    /// editfns.c `save_restriction_restore`: the buffer's labeled
    /// restrictions as they were saved, then `save_restriction_restore_1`:
    /// widen a buffer saved unnarrowed, or restore a saved restriction and
    /// detach its markers, unless the buffer was killed. Point is clipped
    /// into the restored bounds.
    pub(crate) fn restore_restriction_data(&mut self, saved: Value) -> Result<()> {
        let (data, buffer, labeled) = match self.cons_pair(saved) {
            Ok((data, rest)) => {
                let (buffer, labeled) = self.cons_pair(rest)?;
                (data, buffer, labeled)
            }
            Err(_) => (saved, saved, Value::NIL),
        };
        if buffer != Value::NIL && self.buffer_state(buffer)?.live {
            self.set_labeled_restrictions(buffer.index(0)? - 1, labeled);
        }
        let Ok((car, cdr)) = self.cons_pair(data) else {
            if self.buffer_state(data)?.live {
                match self.object_mut(data)? {
                    Object::Buffer(t) => t.widen(),
                    Object::ByteBuffer(b) => b.restriction = ByteOffset(0)..ByteOffset(b.bytes.len()),
                    _ => unreachable!(),
                }
                self.display_state.version += 1;
            }
            return Ok(());
        };
        let buffer = self.marker(car)?.buffer;
        if let (Some(beg), Some(end)) = (self.marker_byte(self.marker(car)?)?, self.marker_byte(self.marker(cdr)?)?) {
            let bounds = ByteOffset(beg.min(end))..ByteOffset(beg.max(end));
            match self.object_mut(buffer)? {
                Object::Buffer(t) => t.narrow(bounds)?,
                Object::ByteBuffer(b) => {
                    b.point = b.point.clamp(bounds.start, bounds.end);
                    b.restriction = bounds;
                }
                _ => unreachable!(),
            }
            self.display_state.version += 1;
        }
        for marker in [car, cdr] { self.set_marker_object(marker, Value::NIL, Value::NIL)?; }
        Ok(())
    }
}
