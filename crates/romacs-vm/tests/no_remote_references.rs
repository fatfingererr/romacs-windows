//! Every place a Value can live outside the four heap tables, named. A later
//! collector relies on the rule that a trace of a table entry reads only that
//! entry's own storage, and that a Value anywhere else is a root or shades at
//! its store (design note gc-smooth.md 4.15). Nothing else enumerates these:
//! a field in no root list is invisible to the collector and to `gc_check`.
//!
//! So each `Vm` field and each `Object` variant has a class here, and a new
//! one fails until it has one, as does a name that is gone. The class is a
//! decision read from the code, not something this test can prove; it makes
//! the decision someone's to take when the field is added.
#[path = "support/rust_tokens.rs"]
mod rust_tokens;
use rust_tokens::{Token, tokens, tokens_at};
use std::collections::BTreeSet;
use std::path::Path;

#[derive(Clone, Copy, Debug)]
enum Class {
    /// The collector reads it as a root at every mark.
    Root,
    /// Holds Values a later collector learns of at their stores: the hook runs.
    Barrier,
    /// Holds Values that shade at their stores once C1 adds the shade. Until
    /// then a store here runs nothing: not `Barrier`.
    Owed,
    /// Read for what a mark reached (an own-obarray symbol, a marked region).
    /// An incremental mark will have to read it again at its finish; until C
    /// does, nothing reads it twice.
    Rescanned,
    /// Holds no heap Value.
    Free,
    /// Keeps nothing alive: the collector clears or checks what it holds, or a
    /// stale one is inert by use.
    Cache,
    /// Holds Values only between two points where no collection runs.
    Transient,
}
use Class::{Barrier, Cache, Free, Owed, Rescanned, Root, Transient};

/// Every `Vm` field, a field of its `mutator` or `mutator_rest`
/// (`mutator.rs`) counting as one of `Vm`'s: moving a field there keeps its class.
const FIELDS: &[(&str, Class)] = &[
    ("charsets", Root), ("standard_case_tables", Root), ("command_point", Root),
    ("change_prepared", Free),
    // Which mutator takes the process's OS signals (`Mutator::process_signals`).
    ("process_signals", Free),
    ("change_slots", Free), ("case_symbols_slot", Free), ("print_number_index", Free), ("undo_list_slot", Free),
    // `Shown`'s Values are compared only while `collections` still matches, and
    // `previous` and the bar's caches go the same way; faces are hidden slots.
    ("display_state", Cache),
    ("window_state", Free), ("world_version", Free), ("native_quit", Free),
    // The current buffer as last resolved: a collection and a kill clear it,
    // and a slot holding another value resolves afresh (buffer.rs).
    ("resolved_buffer", Cache), ("buffer_resolutions", Free),
    ("variable_read_probes", Free), ("speculative_hits", Free), ("inline_hits", Free), ("disable_inline", Free), ("speculative_misses", Free),
    ("regexp", Free),
    // A pattern's syntax table goes at every collection (`forget_table_bound_patterns`).
    ("regexp_cache", Cache),
    // Compiled tree-sitter queries by grammar and text: no Value (`treesit::query_memo`).
    ("treesit_queries", Free),
    // Copies of char tables' entries, dropped at every collection
    // (`clear_collection_caches`) and every char-table write.
    ("flat_tables", Cache),
    // An entry goes when the value it was converted from dies (gc.rs), and
    // a moving collection rewrites that value.
    ("mode_line_forms", Cache),
    // An ephemeron table: unlike `mode_line_forms`, whose entries keep
    // nothing alive, an entry here is traced while its list, the key, lives
    // (gc.rs `weak_round`), so what it holds survives through it.
    ("lambda_lists", Root),
    ("images", Free),
    // A `Band`: its object constants are `Rooted` handles, and its `rule` keeps
    // a `CharTableView` no root list reads. Inert: those Values reach only
    // `== NIL` and `integer_value()` (width_rule.rs), so a stale one changes
    // nothing.
    ("status_bar_line", Cache),
    ("execution_fatal", Free), ("loader", Free), ("source_cache", Free), ("macros", Free), ("expanding", Free),
    ("compile_depth", Free), ("eval_depth", Free), ("dynamic_scope", Free),
    ("propagated_escape", Root),
    ("site_leaf", Free),
    ("signal_handlers", Root), ("backtrace", Root), ("profiler", Root),
    ("propagated_escape_hooked", Free), ("propagated_eval_depth", Free), ("propagate_next", Free),
    ("host_input", Free), ("host_wait", Free), ("deferred_event", Free), ("ui_key", Free), ("visual", Free), ("idle_since", Free),
    ("typing", Free),
    ("redisplay_since_mark", Free), ("treesit_plain", Free), ("treesit_deferred", Free), ("treesit_parse_owed", Free),
    ("quit", Free), ("force_quit_count", Free), ("deferred_escapes", Free), ("quit_slots", Free),
    // Interned symbols, which no collection frees, and indices.
    ("face_keys", Free),
    ("debug_event_slots", Free), ("echo_function_slots", Free), ("keymap_generation", Free), ("process_jobs", Free), ("subprocesses", Free),
    ("environment_snapshot", Free), ("trapped", Free), ("retrap", Free), ("doc_file", Free),
    ("terminal_bindings", Root),
    // The buffer list's order: read at every mark and rewritten when objects
    // move. Its buffers' name slots are symbols Lisp can set, so the order
    // roots them itself (buffer_order.rs).
    ("buffer_order", Root),
    ("pending_specials", Free), ("file_specials", Free), ("seed_file_specials", Free), ("file_level_request", Free),
    ("lazy_regime", Free), ("interpreting_source", Free), ("defer_expansion_errors", Free), ("evaluating", Free), ("quit_unwinding", Free),
    // Weak: one whose error a Rust caller discarded goes at the next collection.
    ("thrown_no_catch", Cache),
    ("strict_root", Free), ("reached_head", Free), ("reached_generated", Free), ("loader_order_request", Free),
    ("keep_captures", Free), ("closure_key_extra", Free), ("lambda_depth", Free), ("window_change_seen", Free), ("macro_record", Free), ("expanded_symbols", Free),
    ("image", Free),
    // A frozen region's symbols, read once it is marked. Written when it is
    // placed and when its hash tables are put in, both before it is returned
    // and before any heap Value names it, with no collection between
    // (frozen.rs), so no store.
    ("regions", Rescanned),
    ("region_free", Free), ("region_young", Free), ("region_collect", Free), ("isolates", Free), ("keeper", Free), ("inotify", Free),
    ("buffer_slot", Free), ("multibyte_slot", Free), ("truncate_lines_slot", Free), ("obarray_slot", Free),
    ("permanent_local_slot", Free), ("permanent_local_hook_slot", Free), ("change_major_mode_hook_slot", Free),
    ("defun_start_epoch", Free),
    ("suspension_ids", Free),
    // An alias names a symbol slot, a Value in all but type.
    ("variable_redirects", Owed),
    ("forwarded", Root),
    // The input streams and the reads in progress (command_loop/stream.rs).
    ("streams", Root), ("reads", Root),
    ("fixnum_slots", Free), ("textget_slots", Free),
    ("gc_stats", Free), ("gc_times", Free), ("gc_census", Free), ("collection_log", Free), ("gc_retained", Free), ("gc_payload_bytes", Free),
    ("gc_retained_slots", Free), ("gc_code", Free), ("gc_floor", Free), ("job_budget", Free), ("gc_retained_payload", Free),
    ("gc_holds", Free), ("running_engines", Free), ("rooted_write", Free), ("gc_stress", Free), ("allocation", Free),
    // The restored image's symbols of obarrays of their own, by slot: roots of
    // every full (a minor reclaims no symbol); the rest of it holds no Value.
    ("world_image", Root),
    ("names", Free), ("initial_obarray", Free), ("symbol_names", Free),
    // L1's segment counter and its heap stamps' offset (stamps.rs): numbers.
    ("segment", Free), ("stamp_base", Free),
    // Whether L1 is on, whether this mutator replays, and the ordered
    // receiver's count (stamps.rs): flags and a number.
    ("l1", Free), ("replaying", Free), ("l1_ordered", Free),
    // Read for the symbols marked, which own-obarray ones are only if reached.
    ("obarray_symbol_names", Rescanned),
    ("permanent_symbol_names", Root),
    // What that map took since the last collection: a minor's roots for it,
    // a full reading the map; emptied at every collection.
    ("names_added", Root),
    // Object indices and call-cache ids, as a minor reads them (gc.rs).
    ("shared_holders", Free), ("caches_filled", Free), ("payload_settled", Free),
    // Weak references to nodes the case tables own.
    ("native_case_roots", Cache),
    ("obarray_free_slots", Free), ("generated_symbols", Free), ("generated_slots", Free),
    ("slots", Root),
    ("specials", Free), ("special_changes", Free), ("special_cache", Free),
    // Each function's ops hold constants, traced from the code that is live.
    ("functions", Root),
    ("request_code", Root),
    // Lowered code, which adds nothing to its function's ops, and registers.
    ("execution", Root), ("spare_programs", Root),
    ("reader_trampolines", Free),
    ("closures", Barrier), ("cells", Barrier), ("conses", Barrier), ("objects", Barrier),
    // A paired cell's trace pushes the pair's Value, and its writes will shade.
    ("cell_pairs", Owed),
    ("random", Free), ("tracking", Free), ("mktime_offset", Free), ("tz_rule_dstoff", Free),
    ("local_zone", Free), ("recent_keys", Free), ("lossage_limit", Free),
    ("referrers", Cache),
    ("completion_walks", Free), ("command_set", Free), ("completion_case_memo", Free),
    ("caches", Cache),
    // Every register file: the current, the suspended and the kernel's
    // (registers.rs); the kernel's is empty between calls.
    ("stack", Root), ("external_roots", Root),
    // Not roots: the collector dooms those it does not reach.
    ("finalizers", Cache),
    ("doomed_finalizers", Root),
    ("post_gc_due", Free), ("undo_offers_due", Free), ("unwinding", Free), ("aftermath_runs", Free),
    ("suspended", Root),
    // A native call's watched writes, from the write to its engine's drain;
    // `may_collect` refuses while any waits (`watchers.rs`).
    ("deferred_writes", Transient),
    ("dynamic", Root),
    // Custom symbols' entries are read with their symbol, and will shade at their store.
    ("conditions", Owed),
    ("rooted", Root),
];

/// Every `Object` variant. `Barrier`: a whole-entry store hooks its entry
/// (`Table::entry_mut`), and its trace reads what `visit_values` reads.
const VARIANTS: &[(&str, Class)] = &[
    ("SyntaxTable", Free), ("Float", Free), ("Bignum", Free),
    ("Window", Barrier), ("Frame", Barrier), ("Terminal", Barrier), ("WindowConfiguration", Barrier),
    ("Sqlite", Free), ("Treesit", Barrier), ("Process", Barrier), ("Finalizer", Barrier), ("Thread", Free), ("Backing", Free),
    ("String", Barrier), ("RawString", Barrier), ("Vector", Barrier), ("BoolVector", Free), ("Record", Barrier),
    // Their nodes are shared and locked, so a node's store hooks no one entry:
    // their contents are written only through char_table.rs's funnel (`wrote`),
    // which every write method passes and the collector's barrier will hook.
    // Past it only the collector's own visits write (PAST_THE_BARRIER).
    ("CharTable", Barrier), ("SubCharTable", Barrier), ("MapKeymapCursor", Barrier),
    // Text shared by indirect buffers is traced from the base alone.
    ("Buffer", Barrier),
    ("Marker", Barrier), ("Overlay", Barrier), ("Bytes", Free), ("ByteBuffer", Barrier),
    // Stores go through its setters (`Table::hash_mut`, hash.rs alone), weak ones' too.
    ("HashTable", Barrier),
    ("Obarray", Barrier), ("Free", Free),
];

fn source(name: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(name)).unwrap()
}

/// The body's tokens of the item `KEYWORD NAME { ... }`, between its braces.
fn body_of(toks: &[Token], keyword: &str, name: &str) -> Vec<String> {
    let start = toks
        .windows(2)
        .position(|w| w[0] == Token::Ident(keyword.into()) && w[1] == Token::Ident(name.into()))
        .unwrap_or_else(|| panic!("no {keyword} {name}"));
    let open = (start..toks.len()).find(|&i| toks[i] == Token::Punct('{')).unwrap();
    let mut depth = 0;
    let mut out = vec![];
    for t in &toks[open..] {
        match t {
            Token::Punct('{') => depth += 1,
            Token::Punct('}') if depth == 1 => return out,
            Token::Punct('}') => depth -= 1,
            _ => {}
        }
        out.push(match t {
            Token::Ident(name) => name.clone(),
            Token::Punct(c) => c.to_string(),
        });
    }
    panic!("{keyword} {name} never closes");
}

/// The members a body declares: an identifier at depth 0 at the start of a
/// member, past its attributes and visibility, up to `,` at depth 0.
fn members(body: &[String]) -> BTreeSet<String> {
    member_declarations(body).into_iter().map(|(name, _)| name).collect()
}

/// Each member a body declares, in order and as often as declared, with
/// where its name stands in BODY.
fn member_declarations(body: &[String]) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    let (mut depth, mut start, mut i) = (0i32, true, 1);
    while i < body.len() {
        let t = body[i].as_str();
        if start && t == "#" {
            let mut d = 0;
            i += 1;
            loop {
                match body[i].as_str() {
                    "[" => d += 1,
                    "]" => d -= 1,
                    _ => {}
                }
                i += 1;
                if d == 0 { break; }
            }
            continue;
        }
        if start && t == "pub" {
            i += 1;
            if body[i] == "(" {
                while body[i] != ")" { i += 1; }
                i += 1;
            }
            continue;
        }
        if start {
            out.push((t.to_owned(), i));
            start = false;
        }
        match t {
            "(" | "[" | "{" | "<" => depth += 1,
            // A `->` or a `>` of `=>` closes nothing; neither appears in these bodies.
            ")" | "]" | "}" | ">" => depth -= 1,
            "," if depth == 0 => start = true,
            _ => {}
        }
        i += 1;
    }
    out
}

/// What NAMED and FOUND differ by, as complaints about WHAT.
fn differences(what: &str, named: &[(&str, Class)], found: &BTreeSet<String>) -> Vec<String> {
    let listed: BTreeSet<String> = named.iter().map(|(name, _)| (*name).to_owned()).collect();
    let mut out: Vec<String> = found.difference(&listed).map(|name| format!("{what} {name} has no class here")).collect();
    out.extend(listed.difference(found).map(|name| format!("{what} {name} is gone: drop its row")));
    if listed.len() != named.len() {
        out.push(format!("a {what} is listed twice"));
    }
    out
}

#[test]
fn every_vm_field_and_object_variant_has_a_class() {
    let vm_body = body_of(&tokens(&source("lib.rs")), "struct", "Vm");
    // Each flattened only while Vm declares it once, as the struct alone.
    let mut vm = members(&vm_body);
    for (field, ty) in [("mutator", "Mutator"), ("mutator_rest", "MutatorRest")] {
        let declared: Vec<usize> = member_declarations(&vm_body).into_iter().filter(|(name, _)| name == field).map(|(_, at)| at).collect();
        assert!(declared.len() == 1 && vm_body.get(declared[0] + 1..declared[0] + 7).is_some_and(|t| t == [":", "mutator", ":", ":", ty, ","]),
                "Vm declares `{field}: mutator::{ty}` once");
        let inner = members(&body_of(&tokens(&source("mutator.rs")), "struct", ty));
        assert!(vm.remove(field) && !inner.is_empty(), "Vm holds a {ty} with fields");
        assert!(vm.is_disjoint(&inner), "a name both on Vm and its {ty}");
        vm.extend(inner);
    }
    let object = members(&body_of(&tokens(&source("data.rs")), "enum", "Object"));
    assert!(vm.len() > 100 && object.len() > 20, "the parse found too little: {} fields, {} variants", vm.len(), object.len());
    let mut problems = differences("Vm field", FIELDS, &vm);
    problems.extend(differences("Object variant", VARIANTS, &object));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// The check can fire, both ways.
#[test]
fn a_new_name_and_a_stale_name_are_both_refused() {
    let found: BTreeSet<String> = ["kept", "added"].map(str::to_owned).into();
    let problems = differences("Vm field", &[("kept", Root), ("gone", Free)], &found);
    assert_eq!(problems, ["Vm field added has no class here", "Vm field gone is gone: drop its row"]);
    let parsed = members(&body_of(
        &tokens("struct Vm { #[cfg(test)] a: Vec<(u8, u8)>, pub(crate) b: [u8; 2], /// c\n c: std::collections::HashMap<u8, u8>, }"),
        "struct",
        "Vm",
    ));
    assert_eq!(parsed, ["a", "b", "c"].map(str::to_owned).into());
    let parsed = members(&body_of(&tokens("enum Object { A(Box<u8>), B, /// c\n C(Vec<u8>, u8), }"), "enum", "Object"));
    assert_eq!(parsed, ["A", "B", "C"].map(str::to_owned).into());
}

/// The `Table` methods that write past the barrier, and who may name them:
/// the collector's own rewrites, and the hash table's setters, whose `Stores`
/// handle tells each store but whose `&mut HashTable` would let a caller write
/// around it. Each name is the method's alone, so any use of it counts. The
/// rule covers names only: a wrapper in an allowed file that hands a method out
/// is that file's to answer for.
const PAST_THE_BARRIER: &[(&str, MayCall)] = &[
    ("collector_entries_mut", collector), ("collector_compact", collector), ("collector_prepend", collector),
    ("hash_mut", |file| ["table.rs", "table_tests.rs", "hash.rs"].contains(&file)),
    ("collector_visit_node", char_table_collector), ("collector_visit_values", char_table_collector),
    // L1's hooks' bypasses (`heap_part.rs`): the collector's writes, each
    // from where it is made.
    ("collector_entry_mut", |file| collector(file) || ["forwarded.rs", "undo.rs"].contains(&file)),
    ("collector_set_cdr", |file| collector(file) || ["undo.rs", "heap_part_tests.rs"].contains(&file)),
    ("collector_set_undo_list_of", |file| ["forwarded.rs", "undo.rs"].contains(&file)),
    ("collector_slot_mut", |file| collector(file) || file == "slots.rs"),
    ("collector_change", |file| ["functions.rs", "request_code.rs"].contains(&file)),
    // A secret's wipe (`clear-string`), which L1 must not copy.
    ("unlogged_entry_mut", |file| ["table.rs", "prim.rs"].contains(&file)),
    // Past the value-cell funnel (`slots.rs`: `Vm::var`, `Vm::set_var`): the
    // collector's reads and rewrites, the code image's export and restore.
    ("raw_value", |file| collector(file) || ["slots.rs", "code_image.rs"].contains(&file)),
    ("raw_value_mut", |file| collector(file) || file == "slots.rs"),
    ("image_slot", |file| ["slots.rs", "code_image.rs"].contains(&file)),
];

/// Whether a file under `src` may call a method.
type MayCall = fn(&str) -> bool;

fn collector(file: &str) -> bool {
    ["table.rs", "table_tests.rs", "table_image_tests.rs", "stamps_tests.rs", "gc.rs", "gc_mark.rs", "gc_check.rs"].contains(&file)
}

/// The collector, and the char table and keymap cursor files that give it
/// their visits: those write node contents past char_table.rs's funnel.
fn char_table_collector(file: &str) -> bool {
    collector(file) || file == "char_table.rs" || file == "map_keymap.rs"
}

/// Each file under `src` that names a method of PAST_THE_BARRIER it may not,
/// as `FILE: METHOD`: a call, a path to it, a reference to it or a macro's
/// argument, any use of the identifier. A comment or a string never counts.
fn names_past_the_barrier(sources: &[(String, String)]) -> Vec<String> {
    let mut problems = vec![];
    for (file, text) in sources {
        let toks = tokens(text);
        for (method, allowed) in PAST_THE_BARRIER {
            if !allowed(file) && toks.contains(&Token::Ident((*method).into())) {
                problems.push(format!("{file}: {method}"));
            }
        }
    }
    problems
}

#[test]
fn only_the_collector_and_the_hash_setters_write_past_the_barrier() {
    let problems = names_past_the_barrier(&sources());
    assert!(problems.is_empty(), "past the barrier: {}", problems.join(", "));
}

/// The check can fire: each method, named from a file that may not, by a
/// call, a path, a reference and a macro's argument.
#[test]
fn a_name_past_the_barrier_is_refused() {
    let file = |name: &str, text: &str| (name.to_owned(), text.to_owned());
    let sources = [
        file("window.rs", "fn f(vm: &mut Vm) { vm.objects.hash_mut(1); vm.conses.collector_compact(|_| {}); }"),
        file("prim/gc_leaf.rs", "fn f(vm: &mut Vm) { vm.cells.collector_entries_mut(); Table::collector_prepend(&mut vm.cells, 1, || NIL); }"),
        file("gc.rs", "fn f(vm: &mut Vm) { vm.cells.collector_entries_mut(); let g = Table::hash_mut; g(&mut vm.objects, 2); }"),
        file("frame.rs", "fn f(vm: &mut Vm) { through!(vm.objects, hash_mut, 3); }"),
        file("hash.rs", "fn f(vm: &mut Vm) { vm.objects.hash_mut(1); } // collector_compact in a comment"),
        file("handle.rs", "fn f(vm: &mut Vm) { let collector_compact_count = 0; vm.hash_mut_ish(); let s = \"collector_prepend\"; }"),
        file("gcov.rs", "fn f(vm: &mut Vm) { vm.cells.collector_entries_mut(); }"),
        file("prim/leaf/casetab.rs", "fn f(t: &mut CharTable) { t.collector_visit_values(&mut seen, &mut |v| *v = NIL); char_table::collector_visit_node(t.root(), &mut seen, &mut |_| {}); }"),
        file("map_keymap.rs", "fn f(n: &CharTableNodeHandle) { collector_visit_node(n, &mut seen, &mut |_| {}); }"),
    ];
    assert_eq!(names_past_the_barrier(&sources), [
        "window.rs: collector_compact", "window.rs: hash_mut",
        "prim/gc_leaf.rs: collector_entries_mut", "prim/gc_leaf.rs: collector_prepend",
        "gc.rs: hash_mut",
        "frame.rs: hash_mut",
        "gcov.rs: collector_entries_mut",
        "prim/leaf/casetab.rs: collector_visit_node", "prim/leaf/casetab.rs: collector_visit_values",
    ]);
}

// What a store could write past the barrier, in two lists.
//
// 1. An inventory of the declarations behind a cell or lock: a field, an
//    enum's body or an alias, anywhere under `src`. A shared borrow writes
//    through a cell, so one holding a Value is a store the barrier never sees;
//    those are `Held`, and their number only falls. A declaration says its
//    class where it is declared, in a `// CELL(Class)` comment above it, and
//    its class is the reason. An alias or a generic type that holds a cell
//    counts as one wherever it is named.
// 2. The table entry types, enforced: each VM table names its entry type, each
//    entry enum's variants name their payload types, and an entry type with a
//    field that isn't private is listed until its fields are all private. A
//    `&mut` to an entry comes only from `entry_mut`, which runs the barrier.
//
// Both read declarations by their spelling, so neither proves the barrier sees
// every store. They don't see:
// - a cell type from another crate that `CELL_TYPES` doesn't name, or a cell of
//   the crate's imported under another name (`use crate::indirect::Shared as
//   Hidden`);
// - a cell inside another crate's type, or behind `dyn` or `impl`: the mark's
//   graves ride in a rayon job;
// - a type a macro declares, or a cell held in a local or a closure's capture;
// - statics. The global-state rule in `rooting_brand_rules.rs` sees one whose
//   type spells `Value`, and in a converted module's production code a
//   `static mut`, a `thread_local!`, or a `Cell`, `RefCell`, `Mutex` or
//   `OnceLock`. A static holding a crate type that holds Values, as
//   `gc_mark.rs`'s `GRAVES` does, is seen by neither;
// - a public field of a type an entry holds or derefs to: `AnnotatedBuffer`
//   derefs to `Text`, whose syntax and category tables are `pub(crate)`;
// - which type a name means, beyond this: a name two crate types share must
//   be spelled in its own file or after its own module (`frame::Frame`, or
//   `crate::` for `lib.rs`), only the path's last word compared with the
//   file's name, which can repeat across directories. A name only one crate
//   type has is taken to mean it, even spelled through a re-export or from
//   another crate. An alias is expanded one level, by the first alias of its
//   name in path order, an impl's associated type (`type Target`) among them.
// Atomics are not cells here: a root handle keeps Value bits in one, and the
// root lists cover it. Raw-pointer writes are the unsafe census's. What these
// lists miss is the collector verifier's to catch (`ROMACS_GC_VERIFY`).

#[derive(Clone, Copy, PartialEq, Debug)]
enum Behind {
    /// Holds no Value.
    Plain,
    /// Holds a Value a shared borrow can write: the barrier never sees it.
    Held,
    /// The collector's roots, read at every mark.
    Rooted,
    /// Holds a Value only while no collection can run.
    Passing,
    /// The collector's own, during a mark.
    Collector,
    /// What dead objects owned, kept only to be dropped.
    Dead,
    /// A cell around a type parameter: each use of it is a row of its own.
    Generic,
}
use Behind::{Collector, Dead, Generic, Held, Passing, Plain, Rooted};

/// Cells and locks, from the standard library and the crates the VM uses,
/// counted only when followed by `<`.
const CELL_TYPES: &[&str] = &["Cell", "RefCell", "Mutex", "RwLock", "UnsafeCell", "OnceCell", "OnceLock", "LazyCell", "LazyLock", "Injector"];

/// What a declaration behind a cell carries in the comment lines directly
/// above it (its attributes may come between): `// CELL(Class)`, or
/// `// CELL(Class): why`, with one of `Behind`'s names. A row of the census is
/// such a declaration, keyed `FILE:TYPE.FIELD`, or `FILE:NAME` for an enum's
/// body or an alias; no list of them is kept here.
const CELL_MARK: &str = "// CELL(";

fn behind(name: &str) -> Option<Behind> {
    [Plain, Held, Rooted, Passing, Collector, Dead, Generic].into_iter().find(|class| format!("{class:?}") == name)
}

/// The index of the first of LINES at or after FROM that is neither a comment
/// nor part of an attribute, which may run over several lines.
fn covered(lines: &[&str], from: usize) -> usize {
    let mut k = from;
    while k < lines.len() {
        let line = lines[k].trim_start();
        if line.starts_with("#[") {
            // To the line that closes the attribute's brackets.
            let mut depth = 0i32;
            while k < lines.len() {
                depth += lines[k].chars().map(|c| match c { '[' => 1, ']' => -1, _ => 0 }).sum::<i32>();
                k += 1;
                if depth <= 0 { break; }
            }
        } else if line.starts_with("//") {
            k += 1;
        } else {
            break;
        }
    }
    k
}

/// The CELL marks of a file's TEXT: the line each is on, the line it covers
/// (the first below it that is neither a comment nor an attribute), and the
/// class it names, as written.
fn cell_marks(text: &str) -> Vec<(usize, usize, String)> {
    let lines: Vec<&str> = text.lines().collect();
    lines.iter().enumerate().filter_map(|(i, line)| {
        let rest = line.trim_start().strip_prefix(CELL_MARK)?;
        Some((i + 1, covered(&lines, i + 1) + 1, rest.split(')').next().unwrap_or(rest).to_owned()))
    }).collect()
}

/// The census's cell rows, read where SOURCES declare them, and what is wrong
/// with the marks: a declaration behind a cell with none, a mark that names no
/// class, a mark above nothing that is behind a cell. A declaration without a
/// class is given `Plain` here, so that it is reported once.
fn marked_cells(sources: &[(String, String)]) -> (Vec<(String, Behind)>, Vec<String>) {
    let shapes = shapes(sources);
    let cells = cell_declarations(&shapes);
    let (mut rows, mut out) = (std::collections::BTreeMap::new(), vec![]);
    for (file, text) in sources {
        let marks = cell_marks(text);
        let mut used = BTreeSet::new();
        for s in shapes.iter().filter(|s| &s.file == file) {
            for ((field, _, _), line) in s.fields.iter().zip(&s.lines) {
                let key = key(s, field);
                if !cells.contains(&key) { continue; }
                let class = if let Some((at, _, name)) = marks.iter().find(|(_, covered, _)| covered == line) {
                    used.insert(*at);
                    behind(name).or_else(|| { out.push(format!("{file}:{at}: CELL({name}) names no class of `Behind`")); None })
                } else {
                    out.push(format!("{file}:{line}: {key} is behind a cell: say what it holds in a `// CELL(Class)` comment directly above it"));
                    None
                };
                rows.insert(key, class.unwrap_or(Plain));
            }
        }
        out.extend(marks.iter().filter(|(at, _, _)| !used.contains(at))
            .map(|(at, _, _)| format!("{file}:{at}: a CELL mark above nothing that is behind a cell; delete it")));
    }
    (rows.into_iter().collect(), out)
}

/// How many declarations are marked `Held`. It only falls: a new one fails,
/// and a gone one fails until this is lowered. It counts declarations, not
/// locks.
const HELD: usize = 10;

/// Each `Table` field of the VM, with its entry type as `FILE:TYPE`, or none
/// where an entry is Values only.
const TABLES: &[(&str, &[&str])] = &[
    ("closures", &["lib.rs:Closure"]), ("cells", &[]), ("conses", &[]), ("objects", &["data.rs:Object"]),
];

/// The enums whose variants hold table entries, each variant with its payload
/// types as `FILE:TYPE`: `data.rs:Object` first, and the enums its payloads
/// name.
const ENTRIES: &[(&str, Variants)] = &[
    ("data.rs:Object", &[
        ("SyntaxTable", &[]), ("Float", &[]), ("Bignum", &[]),
        ("Window", &["window.rs:Window"]), ("Frame", &["frame.rs:Frame"]), ("Terminal", &["frame.rs:Terminal"]),
        ("WindowConfiguration", &["window_config.rs:WindowConfiguration"]), ("Sqlite", &["sqlite.rs:Handle"]),
        ("Treesit", &["treesit/mod.rs:Object"]),
        ("Process", &["subprocess.rs:Process"]), ("Finalizer", &[]), ("Thread", &[]), ("Backing", &["frozen.rs:Backing"]),
        ("String", &["data.rs:LispString"]), ("RawString", &["data.rs:LispString"]), ("Vector", &[]),
        ("BoolVector", &["bool_vector.rs:BoolVector"]), ("Record", &[]),
        ("CharTable", &["char_table.rs:CharTable"]), ("SubCharTable", &["char_table.rs:CharTableNode"]),
        ("MapKeymapCursor", &["map_keymap.rs:Cursor"]), ("Buffer", &["annotations.rs:AnnotatedBuffer"]),
        ("Marker", &["annotations.rs:Marker"]), ("Overlay", &["annotations.rs:Overlay"]), ("Bytes", &[]),
        ("ByteBuffer", &["bytes.rs:ByteBuffer"]), ("HashTable", &["hash.rs:HashTable"]), ("Obarray", &["obarray.rs:Obarray"]),
        ("Free", &[]),
    ]),
    ("frozen.rs:Backing", &[("Inline", &[]), ("Sealed", &[])]),
    ("treesit/mod.rs:Object", &[
        ("Parser", &["treesit/mod.rs:Parser"]), ("Node", &["treesit/mod.rs:Node"]),
        ("Query", &["treesit/mod.rs:Query"]), ("Task", &["treesit/mod.rs:Task"]),
    ]),
];

/// An entry enum's variants, each with its payload types.
type Variants = &'static [(&'static str, &'static [&'static str])];

/// Today's table entry types with a field that isn't private, each with what
/// will make them all private.
const PUBLIC_ALLOWED: &[(&str, &str)] = &[
    ("annotations.rs:AnnotatedBuffer", "buffer accessors"), ("annotations.rs:Marker", "marker accessors"),
    ("annotations.rs:Overlay", "overlay accessors"), ("bool_vector.rs:BoolVector", "bool-vector accessors"),
    ("bytes.rs:ByteBuffer", "buffer accessors"),
    ("data.rs:LispString", "string accessors"), ("frame.rs:Frame", "frame accessors"), ("frame.rs:Terminal", "terminal accessors"),
    ("hash.rs:HashTable", "hash table accessors"), ("obarray.rs:Obarray", "obarray accessors"),
    ("sqlite.rs:Handle", "sqlite handle accessors"), ("subprocess.rs:Process", "process accessors"),
    ("treesit/mod.rs:Node", "tree-sitter accessors"), ("treesit/mod.rs:Parser", "tree-sitter accessors"),
    ("treesit/mod.rs:Query", "tree-sitter accessors"), ("treesit/mod.rs:Task", "tree-sitter accessors"),
    ("window.rs:Window", "window accessors"),
];

#[derive(Clone, Copy, PartialEq)]
enum Kind { Struct, Enum, Alias }

/// A declaration: a struct's fields, an enum's body as one field, or an
/// alias's right side as one field.
struct Shape {
    file: String,
    name: String,
    kind: Kind,
    generic: bool,
    fields: Vec<(String, bool, Vec<String>)>,
    /// The line each of `fields` is declared on, from 1.
    lines: Vec<usize>,
}

/// What the census is checked against: the lists above, or a test's own.
struct Census<'c> {
    cells: &'c [(&'c str, Behind)],
    held: usize,
    tables: &'c [(&'c str, &'c [&'c str])],
    entries: &'c [(&'c str, Variants)],
    public: &'c [(&'c str, &'c str)],
}

fn is_type_name(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_uppercase()) && word.chars().all(|c| c.is_alphanumeric() || c == '_')
}

fn words(text: &str) -> Vec<String> {
    tokens(text).into_iter().map(|t| match t { Token::Ident(name) => name, Token::Punct(c) => c.to_string() }).collect()
}

/// The line each of `words(text)` starts on.
fn word_lines(text: &str) -> Vec<usize> {
    tokens_at(text).into_iter().map(|(_, line)| line).collect()
}

/// The index of the bracket closing the one at I; a `->` closes nothing.
fn close(t: &[String], i: usize) -> usize {
    let mut depth = 0;
    let mut k = i;
    while k < t.len() {
        if t[k] == "-" && t.get(k + 1).is_some_and(|w| w == ">") {
            k += 2;
            continue;
        }
        match t[k].as_str() {
            "(" | "[" | "{" | "<" => depth += 1,
            ")" | "]" | "}" | ">" => depth -= 1,
            _ => {}
        }
        if depth == 0 { return k; }
        k += 1;
    }
    t.len() - 1
}

/// T split at its top-level commas.
fn split_top(t: &[String]) -> Vec<Vec<String>> {
    let mut parts = vec![];
    let mut part = vec![];
    let mut depth = 0;
    let mut k = 0;
    while k < t.len() {
        if t[k] == "-" && t.get(k + 1).is_some_and(|w| w == ">") {
            part.extend_from_slice(&t[k..k + 2]);
            k += 2;
            continue;
        }
        match t[k].as_str() {
            "(" | "[" | "{" | "<" => depth += 1,
            ")" | "]" | "}" | ">" => depth -= 1,
            _ => {}
        }
        if t[k] == "," && depth == 0 { parts.push(std::mem::take(&mut part)); } else { part.push(t[k].clone()); }
        k += 1;
    }
    if !part.is_empty() { parts.push(part); }
    parts
}

/// A member past its attributes, and whether it is public.
fn member(mut p: &[String]) -> (bool, &[String]) {
    while p.first().is_some_and(|w| w == "#") {
        let open = if p.get(1).is_some_and(|w| w == "!") { 2 } else { 1 };
        p = &p[close(p, open) + 1..];
    }
    if p.first().is_some_and(|w| w == "pub") {
        p = &p[1..];
        if p.first().is_some_and(|w| w == "(") { p = &p[close(p, 0) + 1..]; }
        return (true, p);
    }
    (false, p)
}

/// The declarations in a file's words T, each word on the line AT gives it:
/// structs, unions, enums and aliases.
fn declarations(file: &str, t: &[String], at: &[usize]) -> Vec<Shape> {
    let mut out = vec![];
    let mut i = 0;
    while i + 2 < t.len() {
        let kind = match t[i].as_str() {
            "struct" | "union" => Some(Kind::Struct),
            "enum" => Some(Kind::Enum),
            "type" => Some(Kind::Alias),
            _ => None,
        };
        let Some(kind) = kind.filter(|_| is_type_name(&t[i + 1])) else { i += 1; continue };
        let mut shape = Shape { file: file.to_owned(), name: t[i + 1].clone(), kind, generic: false, fields: vec![], lines: vec![] };
        let mut j = i + 2;
        if t[j] == "<" {
            let end = close(t, j);
            // A lifetime reads as a lower-case word, a type parameter or bound does not.
            shape.generic = t[j + 1..end].iter().any(|w| is_type_name(w));
            j = end + 1;
        }
        if kind == Kind::Alias {
            if t.get(j).is_some_and(|w| w == "=") {
                let end = (j..t.len()).find(|&k| t[k] == ";").unwrap_or(t.len());
                shape.fields.push((String::new(), false, t[j + 1..end].to_vec()));
                shape.lines.push(at[i + 1]);
                out.push(shape);
                i = end;
            } else {
                i += 1;
            }
            continue;
        }
        while j < t.len() && !["{", "(", ";"].contains(&t[j].as_str()) { j += 1; }
        if j < t.len() && t[j] != ";" {
            let end = close(t, j);
            let body = &t[j + 1..end];
            // A part is its words and then a comma: START is where it begins in T,
            // and a member begins where its attributes and visibility end.
            let mut start = j + 1;
            if kind == Kind::Enum {
                shape.fields.push((String::new(), false, body.to_vec()));
                shape.lines.push(at[i + 1]);
            } else if t[j] == "{" {
                for part in split_top(body) {
                    let (public, p) = member(&part);
                    if p.len() >= 2 && p[1] == ":" {
                        shape.fields.push((p[0].clone(), public, p[2..].to_vec()));
                        shape.lines.push(at[start + part.len() - p.len()]);
                    }
                    start += part.len() + 1;
                }
            } else {
                for (n, part) in split_top(body).iter().enumerate() {
                    let (public, p) = member(part);
                    shape.fields.push((n.to_string(), public, p.to_vec()));
                    shape.lines.push(at[(start + part.len() - p.len()).min(end)]);
                    start += part.len() + 1;
                }
            }
            j = end;
        }
        out.push(shape);
        i = j + 1;
    }
    out
}

fn sources() -> Vec<(String, String)> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut stack = vec![src.clone()];
    let mut out = vec![];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push((path.strip_prefix(&src).unwrap().to_string_lossy().into_owned(), std::fs::read_to_string(&path).unwrap()));
            }
        }
    }
    out.sort();
    out
}

/// What FOUND has that LISTED lacks, and what LISTED has that FOUND lacks.
fn diff(found: &BTreeSet<String>, listed: &BTreeSet<String>) -> (Vec<String>, Vec<String>) {
    (found.difference(listed).cloned().collect(), listed.difference(found).cloned().collect())
}

/// What FOUND and an ALLOWED list differ by: a new offender, or a listed one gone.
fn ratchet(what: &str, found: &BTreeSet<String>, allowed: &[(&str, &str)]) -> Vec<String> {
    let listed: BTreeSet<String> = allowed.iter().map(|(name, _)| (*name).to_owned()).collect();
    let (new, gone) = diff(found, &listed);
    let mut out: Vec<String> = new.into_iter().map(|name| format!("{name}: {what}")).collect();
    out.extend(gone.into_iter().map(|name| format!("{name}: no longer {what}; drop its line, the list only shrinks")));
    out
}

fn key(s: &Shape, field: &str) -> String {
    if s.kind == Kind::Struct { format!("{}:{}.{field}", s.file, s.name) } else { format!("{}:{}", s.file, s.name) }
}

/// Every declaration in SHAPES behind a cell, keyed as a census row is. A
/// declaration found that is an alias or generic makes its own name a cell,
/// until nothing more is found.
fn cell_declarations(shapes: &[Shape]) -> BTreeSet<String> {
    let mut named: BTreeSet<&str> = BTreeSet::new();
    loop {
        let has_cell = |ty: &[String]| ty.iter().enumerate().any(|(k, w)| {
            (CELL_TYPES.contains(&w.as_str()) && ty.get(k + 1).is_some_and(|n| n == "<")) || named.contains(w.as_str())
        });
        let mut found = BTreeSet::new();
        let mut naming = named.clone();
        for s in shapes {
            for (field, _, ty) in &s.fields {
                if has_cell(ty) {
                    found.insert(key(s, field));
                    if s.kind == Kind::Alias || s.generic { naming.insert(s.name.as_str()); }
                }
            }
        }
        if naming == named { return found; }
        named = naming;
    }
}

fn split_key(key: &str) -> (&str, &str) {
    key.split_once(':').unwrap_or(("", key))
}

/// A crate type a type names: its name, the module word spelled before it
/// (`frame` in `frame::Frame`), and the file it is spelled in.
struct Named { name: String, path: Option<String>, file: String }

/// The module a file is: `crate` for `lib.rs`.
fn module(file: &str) -> &str {
    if file == "lib.rs" { return "crate"; }
    let file = file.strip_suffix("/mod.rs").unwrap_or(file);
    let stem = file.rsplit('/').next().unwrap_or(file);
    stem.strip_suffix(".rs").unwrap_or(stem)
}

/// The crate types other than `Value` that TY, spelled in FILE, names, an
/// alias standing for what it names.
fn named_types(ty: &[String], file: &str, shapes: &[Shape], crate_types: &BTreeSet<&str>) -> Vec<Named> {
    let direct = |ty: &[String], file: &str| -> Vec<Named> {
        ty.iter().enumerate().filter(|(_, w)| crate_types.contains(w.as_str()) && *w != "Value").map(|(k, w)| {
            let path = (k >= 3 && ty[k - 1] == ":" && ty[k - 2] == ":").then(|| ty[k - 3].clone());
            Named { name: w.clone(), path, file: file.to_owned() }
        }).collect()
    };
    let mut out = direct(ty, file);
    for alias in ty.iter().filter_map(|w| shapes.iter().find(|s| s.kind == Kind::Alias && &s.name == w)) {
        out.extend(direct(&alias.fields[0].2, &alias.file));
    }
    out
}

/// WHERE's problems with NAMED against the LISTED types: one named and not
/// listed, one listed and not named, or a name two crate types share spelled
/// so that it may mean the other.
fn match_named(at: &str, named: &[Named], listed: &[&str], shapes: &[Shape]) -> Vec<String> {
    let mut out = vec![];
    for n in named {
        if !listed.iter().any(|ty| split_key(ty).1 == n.name) { out.push(format!("{at}: holds {}, not listed", n.name)); }
    }
    for ty in listed {
        let (file, name) = split_key(ty);
        let spellings: Vec<&Named> = named.iter().filter(|n| n.name == name).collect();
        if spellings.is_empty() { out.push(format!("{at}: lists {ty}, which it doesn't hold")); }
        let files: BTreeSet<&str> = shapes.iter().filter(|s| s.name == name && s.kind != Kind::Alias).map(|s| s.file.as_str()).collect();
        let means = |n: &Named| n.path.as_deref().map_or(n.file == file, |path| path == module(file));
        if files.len() > 1 && !spellings.iter().all(|&n| means(n)) {
            out.push(format!("{at}: {name} names more than one type, and this spelling may not be {ty}"));
        }
    }
    out
}

/// The tables' and entry enums' problems, and the entry structs they name.
fn entry_types(shapes: &[Shape], census: &Census) -> (Vec<String>, BTreeSet<String>) {
    let mut problems = vec![];
    let mut structs = BTreeSet::new();
    let crate_types: BTreeSet<&str> = shapes.iter().filter(|s| matches!(s.kind, Kind::Struct | Kind::Enum)).map(|s| s.name.as_str()).collect();
    let enums: BTreeSet<&str> = census.entries.iter().map(|(key, _)| *key).collect();
    // An entry type is an enum listed below, or a struct whose fields are checked.
    let mut entry = |ty: &str, problems: &mut Vec<String>| {
        let (file, name) = split_key(ty);
        if enums.contains(ty) { return; }
        if shapes.iter().any(|s| s.file == file && s.name == name && s.kind == Kind::Struct) {
            structs.insert(ty.to_owned());
        } else {
            problems.push(format!("{ty}: no such struct or listed enum"));
        }
    };
    // Each table's entry type, read from the VM's own `Table<...>` fields.
    let tables: Vec<(String, Vec<Named>)> = shapes.iter()
        .filter(|s| s.file == "lib.rs" && s.name == "Vm" && s.kind == Kind::Struct)
        .flat_map(|s| &s.fields)
        .filter_map(|(field, _, ty)| {
            let at = ty.iter().position(|w| w == "Table").filter(|&k| ty.get(k + 1).is_some_and(|w| w == "<"))?;
            Some((field.clone(), named_types(&ty[at + 2..], "lib.rs", shapes, &crate_types)))
        })
        .collect();
    let declared: BTreeSet<String> = tables.iter().map(|(field, _)| field.clone()).collect();
    let listed: BTreeSet<String> = census.tables.iter().map(|(field, _)| (*field).to_owned()).collect();
    let (new, gone) = diff(&declared, &listed);
    problems.extend(new.into_iter().map(|f| format!("Vm.{f}: a table TABLES doesn't name")));
    problems.extend(gone.into_iter().map(|f| format!("Vm.{f}: listed, not a table")));
    for (field, named) in &tables {
        let Some(&(_, types)) = census.tables.iter().find(|(f, _)| f == field) else { continue };
        problems.extend(match_named(&format!("Vm.{field}"), named, types, shapes));
        for ty in types { entry(ty, &mut problems); }
    }
    for (enum_key, variants) in census.entries {
        let (file, name) = split_key(enum_key);
        let Some(shape) = shapes.iter().find(|s| s.file == file && s.name == name && s.kind == Kind::Enum) else {
            problems.push(format!("{enum_key}: no such enum"));
            continue;
        };
        let body: Vec<(String, Vec<String>)> = split_top(&shape.fields[0].2).iter()
            .filter_map(|part| { let (_, p) = member(part); p.first().map(|v| (v.clone(), p[1..].to_vec())) })
            .collect();
        let declared: BTreeSet<String> = body.iter().map(|(v, _)| v.clone()).collect();
        let listed: BTreeSet<String> = variants.iter().map(|(v, _)| (*v).to_owned()).collect();
        let (new, gone) = diff(&declared, &listed);
        problems.extend(new.into_iter().map(|v| format!("{enum_key}::{v}: a variant ENTRIES doesn't name")));
        problems.extend(gone.into_iter().map(|v| format!("{enum_key}::{v}: listed, not declared")));
        for (variant, types) in *variants {
            let Some((_, payload)) = body.iter().find(|(v, _)| v == variant) else { continue };
            let named = named_types(payload, file, shapes, &crate_types);
            problems.extend(match_named(&format!("{enum_key}::{variant}"), &named, types, shapes));
            for ty in *types { entry(ty, &mut problems); }
        }
    }
    (problems, structs)
}

/// Every way SOURCES differ from CENSUS.
fn shapes(sources: &[(String, String)]) -> Vec<Shape> {
    sources.iter().flat_map(|(file, text)| declarations(file, &words(text), &word_lines(text))).collect()
}

fn problems(sources: &[(String, String)], census: &Census) -> Vec<String> {
    let shapes = shapes(sources);
    let mut out = vec![];
    let listed: BTreeSet<String> = census.cells.iter().map(|(key, _)| (*key).to_owned()).collect();
    if listed.len() != census.cells.len() { out.push("a cell is listed twice".to_owned()); }
    let (new, gone) = diff(&cell_declarations(&shapes), &listed);
    out.extend(new.into_iter().map(|key| format!("{key}: behind a cell, and no class here")));
    out.extend(gone.into_iter().map(|key| format!("{key}: no longer behind a cell; drop its row")));
    let held = census.cells.iter().filter(|(_, class)| *class == Held).count();
    if held != census.held { out.push(format!("{held} Held rows against HELD = {}: it only falls", census.held)); }
    let (entry_problems, structs) = entry_types(&shapes, census);
    out.extend(entry_problems);
    let public: BTreeSet<String> = structs.into_iter().filter(|ty| {
        let (file, name) = split_key(ty);
        shapes.iter().any(|s| s.file == file && s.name == name && s.kind == Kind::Struct && s.fields.iter().any(|(_, public, _)| *public))
    }).collect();
    out.extend(ratchet("a table entry type with a field that isn't private", &public, census.public));
    out
}

#[test]
fn cells_and_public_entry_fields_only_shrink() {
    let sources = sources();
    let (cells, mut found) = marked_cells(&sources);
    let cells: Vec<(&str, Behind)> = cells.iter().map(|(key, class)| (key.as_str(), *class)).collect();
    found.extend(problems(&sources, &Census { cells: &cells, held: HELD, tables: TABLES, entries: ENTRIES, public: PUBLIC_ALLOWED }));
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// A class is read from the comment above a declaration, past its attributes
/// (one of them over several lines), and each fault of a mark is said where
/// it is.
#[test]
fn each_rule_of_the_marks_fires() {
    let text = "\
struct A {
    // CELL(Held): shared with the views.
    // More of why.
    #[cfg(
        test
    )]
    #[doc(hidden)]
    pub(crate) held: RefCell<Value>,
    bare: Cell<usize>,
    // CELL(Sometimes)
    odd: Mutex<u8>,
    // CELL(Plain)
    plain: usize,
}
// CELL(Generic)
struct Shared<T>(Rc<UnsafeCell<T>>);
";
    let (cells, found) = marked_cells(&[("a.rs".to_owned(), text.to_owned())]);
    assert_eq!(cells, [("a.rs:A.bare".to_owned(), Plain), ("a.rs:A.held".to_owned(), Held), ("a.rs:A.odd".to_owned(), Plain),
                       ("a.rs:Shared.0".to_owned(), Generic)]);
    assert_eq!(found, [
        "a.rs:9: a.rs:A.bare is behind a cell: say what it holds in a `// CELL(Class)` comment directly above it",
        "a.rs:10: CELL(Sometimes) names no class of `Behind`",
        "a.rs:12: a CELL mark above nothing that is behind a cell; delete it",
    ]);
}

/// Every diagnostic can fire: on a source that breaks each rule against a
/// census that lists the rest.
#[test]
fn each_rule_of_the_census_fires() {
    let file = |name: &str, text: &str| (name.to_owned(), text.to_owned());
    let sources = [
        file("lib.rs", "pub(crate) struct Vm { closures: table::Table<Closure>, conses: Table<(Value, Value)>,
                                              objects: Table<data::Object>, extra: Table<Value>, renamed: Table<Closure2>,
                                              strays: Table<other::Object>, aliased: Table<Slot>, rooted: Table<crate::Closure> }
                        pub(crate) struct Closure { pub captures: Vec<Value> } pub(crate) struct Closure2 { v: Value }
                        pub(crate) struct Value(u64); type Slot = Box<entry::Thing>;"),
        file("data.rs", "pub(super) enum Object { A(Box<entry::Open>), B(Value), C(Box<entry::Closed>), D(Box<entry::Gone>),
                                                  F(Value), G(Box<Object>), H(Hid), I(Box<Object>), N(Box<Nested>) }
                         pub(super) enum Nested { P(Box<entry::Inner>) } type Hid = Box<entry::Hidden>;"),
        file("other.rs", "pub(crate) struct Object { x: Value } pub(crate) struct Closure { y: Value }"),
        file("entry.rs", "pub(crate) struct Open { pub v: Value, s: Shared<u8> } pub(crate) struct Closed { v: Value, h: Handle }
                          pub(crate) struct Inner { pub w: Value } pub(crate) struct Hidden { v: Value }
                          pub(crate) struct Thing { pub t: Value }
                          pub(crate) struct Shared<T>(Rc<UnsafeCell<T>>); type Handle = Arc<Mutex<Closed>>;
                          type S<T> = RefCell<T>; struct UsesS { x: S<Value>, plain: Cell<usize>, bare: Cell, q: Injector<Value> }"),
    ];
    let census = Census {
        cells: &[("entry.rs:Shared.0", Generic), ("entry.rs:Handle", Held), ("entry.rs:Open.s", Plain), ("entry.rs:Closed.h", Held),
                 ("entry.rs:S", Plain), ("entry.rs:UsesS.plain", Plain), ("entry.rs:UsesS.plain", Plain), ("entry.rs:Stale", Plain)],
        held: 1,
        tables: &[("closures", &["lib.rs:Closure"]), ("conses", &[]), ("objects", &["data.rs:Object"]), ("renamed", &["lib.rs:Closure"]),
                  ("strays", &["data.rs:Object"]), ("aliased", &["entry.rs:Thing"]),
                  ("rooted", &["lib.rs:Closure"]), ("gone", &[])],
        entries: &[
            ("data.rs:Object", &[("A", &["entry.rs:Open"]), ("B", &["entry.rs:Open"]), ("C", &[]), ("D", &["entry.rs:Gone"]), ("E", &[]),
                                 ("G", &["other.rs:Object"]), ("H", &[]), ("I", &["data.rs:Object"]), ("N", &["data.rs:Nested"])]),
            ("data.rs:Nested", &[("P", &["entry.rs:Inner"])]),
            ("data.rs:Missing", &[]),
        ],
        public: &[("entry.rs:Open", "accessors"), ("entry.rs:Was", "accessors")],
    };
    let mut found = problems(&sources, &census);
    found.sort();
    let mut expected = [
        "a cell is listed twice",
        "entry.rs:UsesS.x: behind a cell, and no class here",
        "entry.rs:UsesS.q: behind a cell, and no class here",
        "entry.rs:Stale: no longer behind a cell; drop its row",
        "2 Held rows against HELD = 1: it only falls",
        "Vm.extra: a table TABLES doesn't name",
        "Vm.gone: listed, not a table",
        "Vm.renamed: holds Closure2, not listed",
        "Vm.renamed: lists lib.rs:Closure, which it doesn't hold",
        "Vm.strays: Object names more than one type, and this spelling may not be data.rs:Object",
        "data.rs:Object::G: Object names more than one type, and this spelling may not be other.rs:Object",
        "lib.rs:Closure: a table entry type with a field that isn't private",
        "entry.rs:Thing: a table entry type with a field that isn't private",
        "data.rs:Object::B: lists entry.rs:Open, which it doesn't hold",
        "data.rs:Object::D: lists entry.rs:Gone, which it doesn't hold",
        "data.rs:Object::C: holds Closed, not listed",
        "data.rs:Object::E: listed, not declared",
        "data.rs:Object::F: a variant ENTRIES doesn't name",
        "data.rs:Object::H: holds Hidden, not listed",
        "data.rs:Missing: no such enum",
        "entry.rs:Gone: no such struct or listed enum",
        "entry.rs:Inner: a table entry type with a field that isn't private",
        "entry.rs:Was: no longer a table entry type with a field that isn't private; drop its line, the list only shrinks",
    ].map(str::to_owned);
    expected.sort();
    assert_eq!(found, expected);
}
