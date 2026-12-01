//! Live images (`romacs_vm::world::save`): a VM copied in steps into the
//! save arena and written as an image, which another process of this test
//! binary adopts. The copy holds what the VM held, kind by kind, and the
//! VM is the same after a pass, completed or abandoned.
use romacs_vm::Vm;
use romacs_vm::world::arena::{self, Arena};
use romacs_vm::world::save::Stepped;
use serde_json::{Value as Json, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

#[global_allocator]
static ALLOCATOR: Arena = Arena;

const ROLE: &str = "ROMACS_LIVE_IMAGE_TEST";
const NAME: &str = "a_live_image_holds_the_vm_and_a_worker_adopts_it";
/// The world a test image derives from: any key will do.
const WORLD: [u8; 32] = [7; 32];

fn hex(key: &[u8; 32]) -> String {
    key.iter().map(|b| format!("{b:02x}")).collect()
}

fn eval(vm: &mut Vm, source: &str) -> String {
    vm.eval_source(source).unwrap_or_else(|e| panic!("{source}: {e:?}")).display().unwrap()
}

/// Each kind's count in VM's census, which a copy keeps: every kind but
/// the scalars (numbers and flags), of which a restore adds its own (the
/// image's bitmaps, `make_image_permanent`) and a copy its tables' cards.
fn counts(vm: &Vm) -> Vec<(String, u64)> {
    let census = romacs_vm::world::image::census(vm, &());
    let scalar = |name: &str| !name.contains([':', '<', '[', '(']);
    let mut counts: Vec<_> = census["kinds"].as_array().unwrap().iter()
        .map(|kind| (kind["type"].as_str().unwrap().to_owned(), kind["count"].as_u64().unwrap()))
        .filter(|(name, _)| !scalar(name)).collect();
    counts.sort();
    counts
}

/// A VM with something of each kind a session holds: conses, strings, a
/// vector, a hash table, a closure, a buffer with text, and garbage, so its
/// tables have holes.
fn session() -> Vm {
    let mut vm = Vm::new();
    eval(&mut vm, "(progn (setq live-list (list 1 2 \"three\") live-vector (make-vector 3 'x) live-table (make-hash-table :test 'equal))
                   (puthash \"key\" live-list live-table)
                   (fset 'live-function (let ((n 41)) (lambda () (setq n (1+ n)))))
                   (dotimes (i 2000) (list i i))
                   (set-buffer (get-buffer-create \"live\")) (insert \"some text in a buffer\") t)");
    vm.collect_garbage_until_key();
    eval(&mut vm, "(dotimes (i 500) (setq live-garbage (list i)))");
    vm
}

/// Ask VM for a live image in DIR: the first step starts its pass.
fn ask(vm: &mut Vm, dir: &Path) {
    eval(vm, &format!("(romacs--live-image-start {:?} {:?})", dir.to_str().unwrap(), hex(&WORLD)));
}

/// Step the pass VM was asked for until its image is written: the steps
/// it took, and the image. The state is read past Lisp, which would end
/// the pass.
fn pass(vm: &mut Vm, budget: Duration) -> (usize, Json) {
    let previous = vm.live_image_last().map(|last| last.generation);
    let mut steps = 0;
    let start = Instant::now();
    loop {
        let stepped = vm.live_image_step(budget);
        assert_ne!(stepped, Stepped::Abandoned, "{}", eval(vm, "(romacs--live-image-state)"));
        steps += usize::from(stepped != Stepped::Idle);
        if let Some(last) = vm.live_image_last().filter(|last| Some(last.generation) != previous) {
            return (steps, json!({"file": last.path, "generation": last.generation}));
        }
        assert!(start.elapsed() < Duration::from_secs(60), "no image: {}", eval(vm, "(romacs--live-image-state)"));
    }
}

/// A child of this test binary in ROLE.
fn child(role: &str, image: &Json) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["--exact", NAME, "--nocapture", "--test-threads=1"]).env(ROLE, role).env("ROMACS_LIVE_IMAGE", image.to_string());
    command
}

/// The worker's side: adopt the image, as a worker would, and say what it
/// holds.
fn adopt(image: &Json) {
    let file = std::fs::File::open(image["file"].as_str().unwrap()).unwrap();
    assert_eq!(arena::adopt(&file), arena::Restore::Mapped);
    let generation = u32::try_from(image["generation"].as_u64().unwrap()).unwrap();
    let key = romacs_vm::world::save::live_key(&WORLD, generation);
    let (mut vm, ()) = romacs_vm::world::image::restore::<()>(&key).unwrap();
    // As the image holds it, before this process makes its own state.
    let counts = counts(&vm);
    vm.live_reinit();
    let held = eval(&mut vm, "(list live-list (gethash \"key\" live-table) live-vector (funcall 'live-function)
                              (with-current-buffer \"live\" (buffer-string)) (romacs--written-p 'live-list))");
    // And it runs: what it makes now is its own.
    let fresh = eval(&mut vm, "(progn (setq live-new (make-list 3 'y)) (garbage-collect) (list live-new (funcall 'live-function)))");
    println!("LIVE-IMAGE {}", json!({"counts": counts, "held": held, "fresh": fresh}));
}

fn act_in_role() -> bool {
    let image = std::env::var("ROMACS_LIVE_IMAGE").ok().map(|image| serde_json::from_str::<Json>(&image).unwrap());
    match std::env::var(ROLE).as_deref() {
        Ok("adopt") => adopt(&image.unwrap()),
        _ => return false,
    }
    true
}

fn scratch() -> PathBuf {
    let scratch = std::env::temp_dir().join(format!("romacs-live-image-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).unwrap();
    scratch
}

#[test]
fn a_live_image_holds_the_vm_and_a_worker_adopts_it() {
    if act_in_role() {
        return;
    }
    let dir = scratch();
    let mut vm = session();
    ask(&mut vm, &dir);
    let before = counts(&vm);
    // A budget that ends each step at its first look at the clock: many steps.
    let (steps, image) = pass(&mut vm, Duration::ZERO);
    assert!(steps > 10, "a pass in steps: {steps}");
    assert_eq!(counts(&vm), before, "the VM is as it was after a pass");
    let output = child("adopt", &image).output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{text}{}", String::from_utf8_lossy(&output.stderr));
    let outcome = text.lines().find_map(|l| l.split_once("LIVE-IMAGE ").map(|(_, outcome)| outcome)).unwrap_or_else(|| panic!("no outcome: {text}{}", String::from_utf8_lossy(&output.stderr)));
    let adopted: Json = serde_json::from_str(outcome).unwrap();
    assert_eq!(adopted["counts"], json!(before), "the image holds every kind as the VM did");
    assert_eq!(adopted["held"], "((1 2 \"three\") (1 2 \"three\") [x x x] 42 \"some text in a buffer\" t)");
    assert_eq!(adopted["fresh"], "((y y y) 43)");
    // Written since the image: a variable is carried by its value, a
    // function no spawn can carry makes it start from the world.
    eval(&mut vm, "(setq live-vector (vector 'y))");
    let delta = eval(&mut vm, "(let ((delta (romacs--live-image-delta '(live-garbage)))) (list (car delta) (memq 'live-vector delta)))");
    assert_eq!(delta, "(written (live-vector))", "a variable written since the image is carried");
    eval(&mut vm, "(fset 'live-function (lambda () 0))");
    assert_eq!(eval(&mut vm, "(romacs--live-image-delta)"), "(stale live-function function)");
    // Something runs between two steps: the pass is abandoned, and the VM
    // is as the run left it.
    ask(&mut vm, &dir);
    assert_eq!(vm.live_image_step(Duration::ZERO), Stepped::Copying);
    eval(&mut vm, "(setq live-list (list 4))");
    let ran = counts(&vm);
    assert_eq!(vm.live_image_step(Duration::ZERO), Stepped::Abandoned);
    assert_eq!(counts(&vm), ran, "the VM is as it was after an abandoned pass");
    assert!(arena::save_census().is_none(), "the abandoned pass's arena is gone");
    // Input abandons a pass at once, its arena given back by a thread of
    // its own, which the next pass's arena waits for.
    ask(&mut vm, &dir);
    assert_eq!(vm.live_image_step(Duration::ZERO), Stepped::Copying);
    vm.live_image_abandon("input arrived");
    assert!(!vm.live_image_wanted() && arena::save_census().is_none(), "an abandoned pass ends at once");
    // The next image holds the new value; the previous image is gone.
    ask(&mut vm, &dir);
    let (_, next) = pass(&mut vm, Duration::from_millis(1));
    assert!(next["generation"].as_u64() > image["generation"].as_u64());
    assert!(!Path::new(image["file"].as_str().unwrap()).exists(), "one generation is kept");
    let _ = std::fs::remove_dir_all(&dir);
}
