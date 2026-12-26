//! The WinRT apartment every Windows Runtime call in this process uses.
//!
//! The `windows` crate keeps each agile activation factory it obtains
//! (`Uri`, `PackageManager`, …) in a process-wide cache and never releases
//! it. COM unloads the DLLs behind those factories when the multithreaded
//! apartment (MTA) ends, which happens as soon as the last thread that
//! initialized it uninitializes. A later call through the cache then jumps
//! into an unloaded DLL: the elevated helper crashed with 0xC0000005 in
//! iertutil.dll on its second `Uri::CreateUri`, after the first deploy had
//! entered and left the apartment.
//!
//! So the MTA is kept for the life of the process (`CoIncrementMTAUsage`,
//! never released), which is what the `windows` crate itself does when it
//! finds COM uninitialized. Each call still joins and leaves the apartment
//! on its own thread; only the apartment and its DLLs stay.
use std::sync::{Mutex, PoisonError};
use windows::Win32::System::Com::CoIncrementMTAUsage;
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

/// This thread's membership in the process MTA, for one WinRT call.
/// Balances every successful initialization, including S_FALSE on a thread
/// that was already in the MTA.
pub struct Apartment(());

impl Apartment {
    pub fn enter() -> windows::core::Result<Self> {
        keep_mta()?;
        unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
        Ok(Self(()))
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

/// Keep the MTA, and the DLLs loaded into it, until the process exits.
/// The cookie is never released: the cached factories live as long.
fn keep_mta() -> windows::core::Result<()> {
    static KEPT: Mutex<bool> = Mutex::new(false);
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if !*kept {
        unsafe { CoIncrementMTAUsage()? };
        *kept = true;
    }
    Ok(())
}
