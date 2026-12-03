//! The host layout hook (ledger/divergences VM2-WTPS1). Within a measuring
//! primitive, the VM hands the host one window's display input, owned
//! text and faces, and the host answers with the geometry its own layout
//! gives that input, presenting nothing. No Lisp runs in the host.
use crate::{Value, Vm};
use romacs_layout_input::{Answer, Columns, FrameSnapshot, MeasureInput, Measured, Query, Question, Reply, TextView, WindowCtx, WindowEnd};

/// The embedder's layout, asked synchronously. A host that lays out in
/// character cells (a batch session's) counts a character's COLUMNS by
/// the VM's width rule, given with each question.
pub trait LayoutHost {
    fn measure(&mut self, input: &MeasureInput, columns: &dyn Columns) -> Result<Measured, String>;
    /// What painting FRAME's one window would report, presenting nothing,
    /// and QUESTION answered.
    fn ask(&mut self, frame: &FrameSnapshot, columns: &dyn Columns, question: Question) -> Result<(WindowEnd, Answer), String>;
    /// Answer pure layout QUERY over VIEW and CTX without building a snapshot.
    ///
    /// # Errors
    ///
    /// Returns an error if font resolution or layout fails.
    fn query(&mut self, view: &dyn TextView, ctx: &WindowCtx<'_>, columns: &dyn Columns, query: Query) -> Result<Reply, String>;
}

impl Vm {
    /// Attach (Some) or detach (None) the host layout. While attached, a
    /// window the host has laid out is measured with it.
    pub fn set_layout_host(&mut self, host: Option<Box<dyn LayoutHost>>) {
        let host = host.map(|host| Box::new(crate::host_calls::Counted(host)) as Box<dyn LayoutHost>);
        self.ui_set(host, |ui| &mut ui.layout_host);
    }
    pub(crate) fn has_layout_host(&self) -> bool { self.ui_ref(|ui| ui.layout_host.is_some()).unwrap_or(false) }
    /// Whether this session redisplays: a layout host is attached and it
    /// is not a batch session, whose layout answers questions but which
    /// never redisplays (GNU's `noninteractive`).
    pub(crate) fn redisplays(&mut self) -> bool {
        let slot = self.slot("noninteractive");
        self.has_layout_host() && self.variable_value(slot).is_ok_and(|v| matches!(v, Value::NIL | Value::UNBOUND))
    }
    /// INPUT's host geometry; an error when no host is attached.
    pub(crate) fn host_layout(&mut self, input: &MeasureInput) -> crate::Result<Measured> {
        let columns = self.width_rule()?;
        let measured = self.ui(|ui| ui.layout_host.as_mut().map(|host| host.measure(input, &columns))).flatten().ok_or("no layout host")??;
        if measured.glyphs.len() != input.text.utf8.chars().count() || measured.ascents.len() != measured.glyphs.len() || measured.fallback.len() != measured.glyphs.len() || measured.face_ascents.len() != measured.face_heights.len() || measured.face_heights.len() != input.faces.len() {
            return Err("layout host answered for other input".into());
        }
        Ok(measured)
    }
    /// What painting FRAME, one window showing BUFFER, would report for
    /// it, and QUESTION answered.
    pub(crate) fn host_ask(&mut self, frame: &FrameSnapshot, buffer: Value, question: Question) -> crate::Result<(WindowEnd, Answer)> {
        let columns = self.buffer_width_rule(buffer)?;
        self.ui(|ui| ui.layout_host.as_mut().map(|host| host.ask(frame, &columns, question))).flatten().ok_or("no layout host")?
    }
}
