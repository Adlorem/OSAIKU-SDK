//! What the system refuses, the kit refuses too.
use osaiku_runtime::{host, threads::TaskPool};
use osaiku_testkit::Computer;
use std::sync::Arc;

#[test]
fn the_window_thread_may_not_wait_for_a_pool() {
    static POOL: TaskPool<2> = TaskPool::new();
    fn fill() -> (bool, [usize; 8]) {
        let mut items = [0; 8];
        let done = POOL.for_each_chunk_mut(&mut items, 2, 1, |first, part| {
            for (i, item) in part.iter_mut().enumerate() {
                *item = 2 * first + i + 1;
            }
        });
        (done.is_ok(), items)
    }
    const FULL: (bool, [usize; 8]) = (true, [1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(fill(), FULL, "nobody has a window here");
    host::install(Some(Arc::new(Computer::new())));
    assert_eq!(fill(), (false, [0; 8]));
    assert_eq!(std::thread::spawn(fill).join().unwrap(), FULL);
    host::install(None);
    assert_eq!(fill(), FULL);
}
