//! The host turns' buffer claims seen from Lisp (`crate::turn_claims`).
//! Not in GNU.
use crate::Value;

// (romacs-turn-claim-throughs): the writes into a buffer another turn
// held that went through rather than waiting, as an alist of (SITE . N),
// SITE a symbol: `text' or `point'.
defsubr! { name = "romacs-turn-claim-throughs", gnu = "romacs:turns", effect = Reads,
fn turn_claim_throughs(cx) {
    let counts = cx.vm_mut().claim_throughs();
    let mut list = Value::NIL;
    for (site, n) in counts.into_iter().rev() {
        let site = cx.intern(site);
        let n = Value::integer(n as i64).map_err(crate::prim::Fault::Error)?;
        let pair = cx.cons(site, n);
        list = cx.cons(pair, list);
    }
    Ok(list)
}}
