// `#[snapshot(check = "...")]` runs before a type's walk and settling; on a
// variant it would be dropped unread, so it is refused.
#[derive(romacs_snapshot::Snapshot)]
pub enum Guarded {
    #[snapshot(check = "Guarded::refuse")]
    Values(Vec<u8>),
    Empty,
}
impl Guarded {
    fn refuse(&self) {}
}
fn main() {}
