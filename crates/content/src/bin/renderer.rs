//! Standalone renderer executable (used by tests and tools). The desktop browser runs the same
//! code via `aeris-desktop --type=renderer`.
fn main() {
    aeris_content::renderer_main()
}
