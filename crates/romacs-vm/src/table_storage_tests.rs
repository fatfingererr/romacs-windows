//! A table's storage (`table/storage.rs`): one element at a time, two
//! different elements at once, and, with `owner-heaps`, a view another
//! thread writes through beside the owner.
use super::storage::Storage;

#[cfg(not(feature = "owner-heaps"))]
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
        // The view's side is 3 and 5, the master's 1: each touches only its own.
        view[3] = 33;
        view[5] = view[3] + 22;
        master[1] = 11;
        assert_eq!((view.len(), master[1]), (8, 11));
        drop(view);
        master.unshare();
        assert_eq!(master.as_slice(), &[0, 11, 0, 33, 0, 55, 0, 0]);
    }

    /// A parked master indexes nothing inline: every element is reached on
    /// the cold path, and its buffer is where it was when it comes back.
    #[test]
    fn a_parked_master_reaches_its_elements_cold_and_keeps_its_buffer() {
        let mut master = Storage::from(vec![1u64, 2, 3, 4]);
        let address = master.as_ptr();
        master.park();
        assert_eq!((master.exclusive_len(), master.len(), master.is_exclusive()), (0, 4, false));
        master[2] = 30;
        assert_eq!((master[0], master.get(2).copied(), master.get(4)), (1, Some(30), None));
        master.unshare();
        assert_eq!((master.as_ptr(), master.exclusive_len()), (address, 4));
        assert_eq!(master.as_slice(), &[1, 2, 30, 4]);
    }

    /// Parked, a set card byte is only read and an unset one is set.
    #[test]
    fn a_parked_card_byte_is_set_through_the_cold_path() {
        let mut cards = Storage::from(vec![1u8, 0]);
        cards.park();
        cards.dirty(0);
        cards.dirty(1);
        cards.unshare();
        assert_eq!(cards.as_slice(), &[1, 1]);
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

    /// A world image's walk and settling refuse a shared storage itself, not
    /// only at their capture and census doors.
    #[test]
    fn a_shared_storage_refuses_a_snapshot_walk_and_settling() {
        let mut master = Storage::from(vec![0u64; 4]);
        let view = view_of(&mut master);
        let walked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut observe = |_: &dyn std::any::Any, _: &mut romacs_snapshot::Notes| {};
            romacs_snapshot::Walk::new(&mut observe).value(&master);
        }));
        assert!(walked.is_err(), "walked while shared");
        let settled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            romacs_snapshot::Schema::settle(&mut master, &mut romacs_snapshot::Settle::default());
        }));
        assert!(settled.is_err(), "settled while shared");
        drop(view);
        master.unshare();
        let mut observe = |_: &dyn std::any::Any, _: &mut romacs_snapshot::Notes| {};
        romacs_snapshot::Walk::new(&mut observe).value(&master);
        romacs_snapshot::Schema::settle(&mut master, &mut romacs_snapshot::Settle::default());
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

    /// Two threads, each reaching only its own elements, one through the
    /// owner and one through a view, which reads one of its own and writes
    /// another: the case ThreadSanitizer checks before S4.
    #[test]
    fn two_threads_write_disjoint_elements_and_pairs_never_alias() {
        const N: usize = 4096;
        let mut master = Storage::from(vec![0u64; N]);
        let mut view = view_of(&mut master);
        std::thread::scope(|scope| {
            scope.spawn(move || {
                for round in 1..=64u64 {
                    for i in (1..N - 2).step_by(2) {
                        let next = view[i + 2];
                        *view.at_mut(i) = next.wrapping_add(round);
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
