//! Native Custom declaration metadata, without loading the GNU Custom UI,
//! and the walk of a theme's settings.
use super::*;

defsubr! { name = "custom-autoload", gnu = "custom.el:681", effect = MutatesArgs,
fn custom_autoload(cx, symbol: Value, load: Value; optional noset: Value) {
    cx.custom_autoload_metadata(symbol, load, noset)
}}

defsubr! { name = "custom-add-load", gnu = "custom.el:674", effect = MutatesArgs,
fn custom_add_load(cx, symbol: Value, load: Value) {
    cx.custom_load_metadata(symbol, load, None)
}}

defsubr! { name = "custom-add-option", gnu = "custom.el:648", effect = MutatesArgs,
fn custom_add_option(cx, symbol: Value, option: Value) {
    cx.custom_list_metadata(symbol, option, "custom-options")
}}

defsubr! { name = "romacs--theme-setting", gnu = "custom.el:962", effect = Reads,
fn theme_setting(cx, settings: Value, prop: Value, symbol: Value) {
    // `custom-push-theme''s walk of a theme's SETTINGS, each (PROP SYMBOL
    // THEME VALUE): the last for PROP and SYMBOL, or nil.
    let (mut found, mut tail, mut tortoise, mut steps) = (Value::NIL, settings, settings, 0);
    while let Some((setting, _)) = cx.pair(tail) {
        let (head, rest) = match cx.pair(setting) {
            Some(pair) => pair,
            None if setting == Value::NIL => (Value::NIL, Value::NIL),
            None => return Err(Fault::Wrong("listp", setting)),
        };
        if cx.eq(head, prop) && cx.eq(cx.pair(rest).map_or(Value::NIL, |(second, _)| second), symbol) {
            found = setting;
        }
        (tail, tortoise, steps) = super::fns_equal::for_each_tail_step(cx, tail, tortoise, steps)?;
    }
    if tail != Value::NIL { return Err(Fault::Wrong("listp", tail)); }
    Ok(found)
}}

#[cfg(test)]
mod tests {
    use crate::Vm;
    #[test]
    fn metadata_keeps_load_order_deduplicates_equal_names_and_preserves_value() {
        let mut vm = Vm::new();
        let result = vm.eval_source_raw("(progn (setq sample-option 42) (custom-autoload 'sample-option \"one\") (custom-autoload 'sample-option (copy-sequence \"one\") t) (custom-autoload 'sample-option \"two\" t) (list sample-option (get 'sample-option 'custom-autoload) (get 'sample-option 'custom-loads) (custom-autoload 'sample-option \"two\")))").unwrap();
        assert_eq!(vm.display(result).unwrap(), "(42 noset (\"two\" \"one\") nil)");
    }

    #[test]
    fn option_metadata_preserves_order_values_and_equal_identity() {
        let mut vm = Vm::new();
        vm.set_collection_floor(1);
        let source = "(progn (setq sample-option 42) (custom-add-option 'sample-option '(a)) (custom-add-option 'sample-option '(b)) (list (custom-add-option 'sample-option '(a)) (get 'sample-option 'custom-options) sample-option))";
        assert_eq!(vm.eval_source(source).unwrap().display().unwrap(), "(nil ((b) (a)) 42)");
    }

    #[test]
    fn theme_setting_is_the_last_for_its_property_and_symbol() {
        let mut vm = Vm::new();
        let source = "(let ((s '((theme-face a user 1) (theme-value a user 2) nil (theme-value b user 3) (theme-value a user 4))))
                        (list (romacs--theme-setting s 'theme-value 'a) (romacs--theme-setting s 'theme-face 'b) (romacs--theme-setting nil 'theme-value 'a)
                              (condition-case err (romacs--theme-setting '(junk) 'theme-value 'a) (wrong-type-argument (cdr err)))))";
        assert_eq!(vm.eval_source(source).unwrap().display().unwrap(), "((theme-value a user 4) nil nil (listp junk))");
    }
}
