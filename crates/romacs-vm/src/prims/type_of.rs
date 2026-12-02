//! GNU data.c Ftype_of preserves `integer` for both integer representations.
use super::*;
use crate::type_names::TypeName;

defsubr! { name = "type-of", gnu = "data.c:187", effect = Pure,
fn type_of(cx, object: Value) {
    classify(cx, object, false)
}}

defsubr! { name = "cl-type-of", gnu = "data.c:202", effect = Pure,
fn cl_type_of(cx, object: Value) {
    classify(cx, object, true)
}}

fn classify(cx: &mut Leaf<'_>, object: Value, precise: bool) -> Out {
    use crate::prim::leaf::Kind;
    let name = match cx.kind(object) {
        Kind::Integer if precise => TypeName::Fixnum,
        Kind::Bignum if precise => TypeName::Bignum,
        Kind::Integer | Kind::Bignum => TypeName::Integer,
        Kind::Symbol if precise && object == Value::NIL => TypeName::Null,
        Kind::Symbol if precise && object == Value::TRUE => TypeName::Boolean,
        Kind::Record => return Ok(cx.record_type(object)),
        Kind::Subr if precise => if crate::prim::name(object).and_then(super::special_forms::special_form_min).is_some() { TypeName::SpecialForm } else { TypeName::PrimitiveFunction },
        kind => kind.type_name().ok_or_else(|| Fault::Error("type-of: invalid Lisp object".into()))?,
    };
    Ok(cx.type_symbol(name))
}
