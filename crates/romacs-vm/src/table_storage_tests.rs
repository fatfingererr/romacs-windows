//! A table's storage (`table/storage.rs`): one element at a time, two
//! different elements at once, and, with `owner-heaps`, a view another
//! thread writes through beside the owner.
use super::storage::Storage;

#[test]
fn a_pair_is_two_different_elements() {
    let mut s = Storage::from(vec![10u64, 20, 30, 40]);
    let (target, source) = s.pair_mut(3, 1);
    *target += *source;
    let (target, source) = s.pair_mut(0, 2);
    *target += *source;
    assert_eq!(s.as_slice(), &[40, 20, 30, 60]);
    assert!(std::panic::catch_unwind(move || { let mut s = s; s.pair_mut(1, 1).0.clone_from(&0); }).is_err(), "one element twice");
}

#[test]
fn an_element_is_read_and_written_by_its_index() {
    let mut s = Storage::from(vec![1u8, 2, 3]);
    s[1] = 7;
    *s.at_mut(2) += 1;
    assert_eq!((s[0], s[1], s[2], s.get(3)), (1, 7, 4, None));
    s.push(5);
    assert_eq!(s.len(), 4);
}

#[cfg(feature = "owner-heaps")]
mod shared {
    use super::Storage;

    /// A view of MASTER's elements, for these tests.
    fn view_of<T>(master: &mut Storage<T>) -> Storage<T> {
        // SAFETY: each test reaches an element through only one of the master
        // and its views (the two-thread test splits them by parity), which is
        // the partition `view` requires.
        // UNSAFE(raw element access: a view shares another table's elements, and its safety is the caller's partition of them, which no type here can state)
        unsafe { master.view() }
    }

    #[test]
    fn a_view_reads_and_writes_the_owners_elements() {
        let mut master = Storage::from(vec![0u64; 8]);
        let mut view = view_of(&mut master);
        view[3] = 33;
        let (target, source) = view.pair_mut(5, 3);
        *target = *source + 22;
        master[1] = 11;
        assert_eq!((view.len(), view[1], master[3], master[5]), (8, 11, 33, 55));
        drop(view);
        master.unshare();
        assert_eq!(master.as_slice(), &[0, 11, 0, 33, 0, 55, 0, 0]);
    }

    #[test]
    fn a_shared_storage_is_never_read_whole_nor_changes_length() {
        let mut master = Storage::from(vec![0u8; 4]);
        let mut view = view_of(&mut master);
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| master.as_slice().len())).is_err(), "read whole");
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| master.push(1))).is_err(), "grown");
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| view.push(1))).is_err(), "a view grown");
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| view[4])).is_err(), "past the view");
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| master.unshare())).is_err(), "unshared under a live view");
        drop(view);
        master.unshare();
        master.push(1);
        assert_eq!(master.len(), 5);
    }

    /// A master dropped while a view of it lives ends the process: the view
    /// would point at freed elements. Run in a child of this test binary.
    #[test]
    fn a_master_dropped_under_a_live_view_ends_the_process() {
        const CHILD: &str = "ROMACS_P1_STORAGE_DROP_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let mut master = Storage::from(vec![0u64; 4]);
            let view = view_of(&mut master);
            drop(master);
            let _ = view.len();
            return;
        }
        let exe = std::env::current_exe().expect("this test binary");
        let out = std::process::Command::new(exe)
            .args(["--exact", "table::storage_tests::shared::a_master_dropped_under_a_live_view_ends_the_process", "--nocapture", "--test-threads=1"])
            .env(CHILD, "1").output().expect("a child");
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(out.status.signal(), Some(libc::SIGABRT), "aborted: {out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("dropped while a view of it lives"));
    }

    /// Two threads, each writing only its own elements, one through the
    /// owner and one through a view, borrowing two of its own at once: the
    /// case ThreadSanitizer checks (S6).
    #[test]
    fn two_threads_write_disjoint_elements_and_pairs_never_alias() {
        const N: usize = 4096;
        let mut master = Storage::from(vec![0u64; N]);
        let mut view = view_of(&mut master);
        std::thread::scope(|scope| {
            scope.spawn(move || {
                for round in 1..=64u64 {
                    for i in (1..N - 2).step_by(2) {
                        let (target, source) = view.pair_mut(i, i + 2);
                        *target = source.wrapping_add(round);
                    }
                }
            });
            for round in 1..=64u64 {
                for i in (0..N).step_by(2) {
                    *master.at_mut(i) += round;
                }
            }
        });
        master.unshare();
        let sum: u64 = (1..=64).sum();
        assert!(master.as_slice().iter().step_by(2).all(|&v| v == sum), "the owner's elements are its own");
        assert_eq!(master[N - 1], 0, "the view never wrote past its pairs");
    }
}
