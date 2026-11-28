// `#[snapshot(check = "...")]` runs before a type's walk and settling; on a
// field it would be dropped unread, so it is refused.
#[derive(romacs_snapshot::Snapshot)]
pub struct Guarded {
    #[snapshot(check = "Guarded::refuse")]
    values: Vec<u8>,
}
impl Guarded {
    fn refuse(&self) {}
}
fn main() {}
