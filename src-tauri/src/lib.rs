use std::sync::{Mutex, MutexGuard, TryLockError};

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
        match self.0.try_lock() {
            Ok(guard) => Ok(guard),
            // 任务 panic 后锁会带毒，恢复锁比让数据操作永久不可用更安全。
            Err(TryLockError::Poisoned(error)) => Ok(error.into_inner()),
            Err(TryLockError::WouldBlock) => Err("数据操作正在进行".into()),
        }
    }
}

pub fn run() -> Result<(), String> {
    server::serve(server::Options::default())
}
