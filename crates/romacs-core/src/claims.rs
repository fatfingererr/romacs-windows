//! Buffer write claims: one writer turn per buffer, the others queued in
//! the order they asked (`CORE-SEAM.md` §3, step 4).

use std::collections::{BTreeMap, VecDeque};

use crate::seam::{BufferId, Busy, TurnId};

/// The holder of each claimed buffer and the turns queued behind it.
#[derive(Debug, Default)]
pub struct Claims {
    held: BTreeMap<BufferId, Claim>,
}

#[derive(Debug)]
struct Claim {
    holder: TurnId,
    queued: VecDeque<TurnId>,
}

impl Claims {
    /// Claim BUFFER for TURN: granted when free or already TURN's.
    ///
    /// # Errors
    /// [`Busy`] with the holder, TURN queued once behind it.
    pub fn claim(&mut self, buffer: BufferId, turn: TurnId) -> Result<(), Busy> {
        let claim = self.held.entry(buffer).or_insert_with(|| Claim {
            holder: turn,
            queued: VecDeque::new(),
        });
        if claim.holder == turn {
            return Ok(());
        }
        if !claim.queued.contains(&turn) {
            claim.queued.push_back(turn);
        }
        Err(Busy {
            holder: claim.holder,
        })
    }

    /// Claim BUFFER for TURN only when it is free or already TURN's: a
    /// refusal queues nothing, for a write that goes on regardless or a
    /// claim a turn need not wait for.
    pub fn grant(&mut self, buffer: BufferId, turn: TurnId) -> bool {
        let claim = self.held.entry(buffer).or_insert_with(|| Claim {
            holder: turn,
            queued: VecDeque::new(),
        });
        claim.holder == turn
    }

    /// Whether no buffer is claimed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    /// The turn writing BUFFER, if any.
    #[must_use]
    pub fn holder(&self, buffer: BufferId) -> Option<TurnId> {
        self.held.get(&buffer).map(|claim| claim.holder)
    }

    /// Release what TURN holds, each buffer handed to its first queued turn.
    /// Gives the (buffer, turn) pairs handed on, to resume in that order.
    pub fn release(&mut self, turn: TurnId) -> Vec<(BufferId, TurnId)> {
        let mut handed = Vec::new();
        self.held.retain(|&buffer, claim| {
            claim.queued.retain(|&queued| queued != turn);
            if claim.holder != turn {
                return true;
            }
            let Some(next) = claim.queued.pop_front() else {
                return false;
            };
            claim.holder = next;
            handed.push((buffer, next));
            true
        });
        handed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: BufferId = BufferId(1);
    const B: BufferId = BufferId(2);

    #[test]
    fn a_buffer_goes_to_its_queued_turns_in_order() {
        let mut claims = Claims::default();
        assert_eq!(claims.claim(A, TurnId(1)), Ok(()));
        assert_eq!(claims.claim(A, TurnId(1)), Ok(()));
        let busy = Busy { holder: TurnId(1) };
        assert_eq!(claims.claim(A, TurnId(3)), Err(busy));
        assert_eq!(claims.claim(A, TurnId(2)), Err(busy));
        assert_eq!(claims.claim(A, TurnId(3)), Err(busy));
        assert_eq!(claims.claim(B, TurnId(2)), Ok(()));
        assert_eq!(claims.release(TurnId(1)), [(A, TurnId(3))]);
        assert_eq!(claims.release(TurnId(3)), [(A, TurnId(2))]);
        assert_eq!(claims.release(TurnId(2)), []);
        assert_eq!((claims.holder(A), claims.holder(B)), (None, None));
    }

    #[test]
    fn a_grant_takes_a_free_buffer_and_queues_nothing() {
        let mut claims = Claims::default();
        assert!(claims.is_empty());
        assert!(claims.grant(A, TurnId(1)));
        assert!(claims.grant(A, TurnId(1)));
        assert!(!claims.grant(A, TurnId(2)));
        assert_eq!(claims.release(TurnId(1)), [], "the refused grant queued no turn");
        assert!(claims.is_empty());
    }

    #[test]
    fn a_released_turn_leaves_the_queues_it_was_in() {
        let mut claims = Claims::default();
        assert_eq!(claims.claim(A, TurnId(1)), Ok(()));
        assert!(claims.claim(A, TurnId(2)).is_err());
        assert_eq!(claims.release(TurnId(2)), []);
        assert_eq!(claims.release(TurnId(1)), []);
        assert_eq!(claims.holder(A), None);
    }
}
