// Windows development gate. A platform without confinement must report Unsupported.
use aeris_sandbox::{enter_renderer_sandbox, SandboxError};
fn main() {
    assert!(matches!(
        enter_renderer_sandbox(),
        Err(SandboxError::Unsupported(_))
    ));
    println!("Windows renderer sandbox reported Unsupported");
}
