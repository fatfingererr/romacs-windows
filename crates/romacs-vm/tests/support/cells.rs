//! A batch session's layout host, as `crates/romacs-vm-gui/src/batch.rs`
//! attaches it: paint's layout in the frame's character cells, each
//! character the columns the VM's width rule gives it.
use romacs_layout_input::{Answer, Columns, FrameSnapshot, MeasureInput, Measured, Question};

struct Cells(romacs_layout::LayoutEngine);

impl romacs_vm::LayoutHost for Cells {
    fn measure(&mut self, input: &MeasureInput, columns: &dyn Columns) -> Result<Measured, String> { self.0.measure(input, columns) }
    fn ask(&mut self, frame: &FrameSnapshot, columns: &dyn Columns, question: Question) -> Result<(romacs_vm::WindowEnd, Answer), String> { self.0.ask(frame, columns, question) }
}

/// Lay VM's windows out in its frame's character cells.
pub fn attach(vm: &mut romacs_vm::Vm) {
    let (line, column) = vm.canonical_cell();
    vm.set_layout_host(Some(Box::new(Cells(romacs_layout::LayoutEngine::cells(line, column)))));
}
