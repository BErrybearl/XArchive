use std::sync::{Mutex, MutexGuard};

mod archive;
mod auth;
pub mod cli;
mod export;
mod layout_commands;
mod legacy;
mod licenses;
mod platform;
mod server;
pub mod storage;
#[cfg(all(test, windows))]
mod test_support;

struct StorageAccess(Mutex<()>);

impl StorageAccess {
    fn try_acquire(&self) -> Result<MutexGuard<'_, ()>, String> {
        self.0.try_lock().map_err(|_| "数据操作正在进行".into())
    }
}

pub fn run() -> Result<(), String> {
    server::serve(server::Options::default())
}
