//! Terminal restore guard: error paths and the import-picker handoff must
//! restore exactly once.

use super::super::run::TerminalRestore;
use std::sync::atomic::{AtomicUsize, Ordering};

static RESTORES: AtomicUsize = AtomicUsize::new(0);

fn count_restore() {
    RESTORES.fetch_add(1, Ordering::SeqCst);
}

#[test]
fn terminal_restore_runs_on_drop_and_suspend_prevents_double_restore() {
    RESTORES.store(0, Ordering::SeqCst);
    {
        let mut guard = TerminalRestore::with_restore(count_restore);
        assert_eq!(RESTORES.load(Ordering::SeqCst), 0);
        guard.suspend();
        assert_eq!(RESTORES.load(Ordering::SeqCst), 1);
        guard.resume();
    }
    assert_eq!(
        RESTORES.load(Ordering::SeqCst),
        2,
        "resuming re-arms the guard so an error after handoff restores"
    );
    {
        let mut guard = TerminalRestore::with_restore(count_restore);
        guard.suspend();
        guard.resume();
        guard.suspend();
    }
    assert_eq!(
        RESTORES.load(Ordering::SeqCst),
        4,
        "an explicitly suspended guard does not restore again on drop"
    );
}
