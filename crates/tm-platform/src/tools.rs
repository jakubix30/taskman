//! Cross-platform definitions for quick Windows repair & maintenance tools.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepairToolId {
    FreeRam,
    RestartExplorer,
    ResetSpooler,
    RestartSearch,
    RestartFontCache,
    IconCacheLight,
    IconCacheHard,
    RestartAudio,
}

#[derive(Debug, Clone, Copy)]
pub struct RepairToolSpec {
    pub id: RepairToolId,
    pub needs_admin: bool,
    pub confirm_required: bool,
}

impl RepairToolId {
    pub const ALL: [RepairToolSpec; 8] = [
        RepairToolSpec {
            id: Self::FreeRam,
            needs_admin: false,
            confirm_required: false,
        },
        RepairToolSpec {
            id: Self::RestartExplorer,
            needs_admin: false,
            confirm_required: false,
        },
        RepairToolSpec {
            id: Self::IconCacheLight,
            needs_admin: false,
            confirm_required: false,
        },
        RepairToolSpec {
            id: Self::IconCacheHard,
            needs_admin: false,
            confirm_required: true,
        },
        RepairToolSpec {
            id: Self::ResetSpooler,
            needs_admin: true,
            confirm_required: true,
        },
        RepairToolSpec {
            id: Self::RestartSearch,
            needs_admin: true,
            confirm_required: false,
        },
        RepairToolSpec {
            id: Self::RestartFontCache,
            needs_admin: true,
            confirm_required: false,
        },
        RepairToolSpec {
            id: Self::RestartAudio,
            needs_admin: true,
            confirm_required: false,
        },
    ];
}

pub fn run_repair_tool(id: RepairToolId) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        crate::win::tools::run(id)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = id;
        Err("Windows repair tools are only available on Windows.".into())
    }
}
