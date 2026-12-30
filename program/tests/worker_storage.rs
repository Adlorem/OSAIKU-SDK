use osaiku_program::worker::Worker;
use osaiku_testkit::{Memory, Metered};

#[global_allocator]
static HEAP: Metered = Metered;

#[test]
fn closing_workers_returns_inline_storage_to_the_process() {
    let memory = Memory::new(2 << 20);
    for i in 0..16 {
        let mut worker = memory.run(|| Worker::new([i; 65536], |_: &mut [u8; 65536]| {}));
        assert_eq!(worker.value().unwrap()[0], i);
        assert!(memory.usage().used >= 65536);
        drop(worker);
        assert_eq!(memory.usage().used, 0);
    }
}
