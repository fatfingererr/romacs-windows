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

    #[test]
    fn a_view_reads_and_writes_the_owners_elements() {
        let mut master = Storage::from(vec![0u64; 8]);
        let mut view = master.view();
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
        let mut view = master.view();
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| master.as_slice().len())).is_err(), "read whole");
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| master.push(1))).is_err(), "grown");
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| view.push(1))).is_err(), "a view grown");
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| view[4])).is_err(), "past the view");
        drop(view);
        master.unshare();
        master.push(1);
        assert_eq!(master.len(), 5);
    }

    /// Two threads, each writing only its own elements, one through the
    /// owner and one through a view, borrowing two of its own at once: the
    /// case ThreadSanitizer checks (S6).
    #[test]
    fn two_threads_write_disjoint_elements_and_pairs_never_alias() {
        const N: usize = 4096;
        let mut master = Storage::from(vec![0u64; N]);
        let mut view = master.view();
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
