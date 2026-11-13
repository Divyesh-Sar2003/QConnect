use qtonz_core::AppCore;
use std::sync::Arc;

/// Managed Tauri state wrapping the core.
pub struct CoreState(pub Arc<AppCore>);
