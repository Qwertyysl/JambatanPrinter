//! Installing a new version on Windows. The download happens here, with the
//! rights of whoever clicked; only the checked installer gets more.

use crate::api::user_dir;
use anyhow::Result;
use jambatan_node::update;

/// Loads the latest release and starts its installer, which ends this
/// program and opens the window again when it is done.
pub fn install(progress: impl FnMut(u64, u64)) -> Result<()> {
    let one = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let file = one.block_on(update::fetch_ours(&user_dir().join("update"), progress))?;
    #[cfg(windows)]
    {
        // Nobody can put another file there between the check and the start.
        let _held = update::hold(&file)?;
        crate::service::elevated(&file, "/S /UPDATE")
    }
    #[cfg(not(windows))]
    anyhow::bail!("{} is for Windows", file.display())
}
