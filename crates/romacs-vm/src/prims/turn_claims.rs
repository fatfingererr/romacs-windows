//! The host turns' buffer claims and fallback blocks seen from Lisp
//! (`crate::turn_claims`, `crate::owner_turn`). Not in GNU.
use crate::Value;

// An alist of (SITE . N), SITE interned, in site order.
fn site_counts(cx: &mut crate::prim::Leaf<'_>, counts: Vec<(&'static str, u64)>) -> std::result::Result<Value, crate::prim::Fault> {
    let mut list = Value::NIL;
    for (site, n) in counts.into_iter().rev() {
        let site = cx.intern(site);
        let n = Value::integer(i64::try_from(n).unwrap_or(i64::MAX)).map_err(crate::prim::Fault::Error)?;
        let pair = cx.cons(site, n);
        list = cx.cons(pair, list);
    }
    Ok(list)
}

// (romacs-turn-blocks): the waits a host turn blocked on in place, where it
// could not park, as an alist of (SITE . N): `read' and `read-timed' (a
// prompt, a prefix key, `sit-for'), `call-process', `process', `browser'.
defsubr! { name = "romacs-turn-blocks", gnu = "romacs:turns", effect = Reads,
fn turn_blocks(cx) {
    let counts = cx.vm_mut().turn_blocks();
    site_counts(cx, counts)
}}

// (romacs-turn-buried): the waiting turns a fallback block kept from
// resuming after their wait ended, as (COUNT TOTAL LONGEST), the times in
// seconds from ready to resumed.
defsubr! { name = "romacs-turn-buried", gnu = "romacs:turns", effect = Reads,
fn turn_buried(cx) {
    let (count, total, longest) = cx.vm_mut().turns_buried();
    let count = Value::integer(i64::try_from(count).unwrap_or(i64::MAX)).map_err(crate::prim::Fault::Error)?;
    let total = cx.float(total.as_secs_f64());
    let longest = cx.float(longest.as_secs_f64());
    Ok(cx.vm_mut().list_value(&[count, total, longest]))
}}

// (romacs-turn-claim-throughs): the writes into a buffer another turn
// held that went through rather than waiting, as an alist of (SITE . N),
// SITE a symbol: `text' or `point'.
defsubr! { name = "romacs-turn-claim-throughs", gnu = "romacs:turns", effect = Reads,
fn turn_claim_throughs(cx) {
    let counts = cx.vm_mut().claim_throughs();
    site_counts(cx, counts)
}}
