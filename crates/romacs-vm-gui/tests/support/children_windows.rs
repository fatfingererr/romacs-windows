//! A VM's processes, quiet until one is told to speak, for the waits' tests:
//! a wait on Windows names a VM's own source, where Unix's takes any
//! descriptor.
#![allow(dead_code, reason = "each test file takes what it needs")]

pub struct Children(romacs_vm::Vm);

impl Children {
    /// COUNT that say back what they are told.
    pub fn new(count: usize) -> Self {
        Self::running(count, r#"("findstr" "^")"#)
    }

    /// COUNT running COMMAND, a Lisp list.
    pub fn running(count: usize, command: &str) -> Self {
        let mut vm = romacs_vm::Vm::new();
        vm.install_lisp_prelude().unwrap();
        vm.eval_source(&format!(r#"(progn (setq children nil)
            (dotimes (n {count}) (setq children (cons (make-process :name "child" :command '{command} :connection-type 'pipe :noquery t) children)))
            (setq children (nreverse children)))"#)).unwrap();
        Self(vm)
    }

    /// What a wait names each by, in the order they were made.
    pub fn sources(&mut self) -> Vec<(romacs_core::turn::WaitSource, i16)> {
        self.0.process_wait_fds()
    }

    /// Have the Nth say a line, and wait until it is there to read.
    pub fn speak(&mut self, n: usize) {
        self.0.eval_source(&format!("(progn (process-send-string (nth {n} children) \"x\\n\") (process-send-eof (nth {n} children)))")).unwrap();
        let sources = self.sources();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while romacs_vm::poll_now(&sources).unwrap()[n] == 0 {
            assert!(std::time::Instant::now() < end, "the child never spoke");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}
