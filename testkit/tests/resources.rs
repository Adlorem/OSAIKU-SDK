use osaiku_runtime::{
    host,
    network::{self as net, error, op, Message},
    private_memory::PrivateMemory,
    threads::TaskPool,
};
use osaiku_testkit::{Computer, Exchange, Memory, Metered};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

#[global_allocator]
static HEAP: Metered = Metered;

#[test]
fn heap_and_page_mappings_share_a_budget_across_threads() {
    let pc = Computer::for_package("[package]\nmemory_bytes = 12_288 # 3 pages");
    let m = pc.memory();
    let mut buffer = m.run(|| {
        let mut v = Vec::<u8>::new();
        v.try_reserve_exact(4096).unwrap();
        v.push(17);
        let mut block = PrivateMemory::new(1).unwrap();
        assert_eq!(block.bytes().len(), 4096);
        assert!(block.bytes().iter().all(|v| *v == 0));
        assert_eq!(block.bytes().as_ptr() as usize % 4096, 0);
        block.bytes_mut()[0] = 77;
        assert!(PrivateMemory::new(4097).is_err());
        assert!(v.try_reserve_exact(8192).is_err());
        assert_eq!(v[0], 17);
        let leaked = block.leak();
        assert_eq!(leaked[0], 77);
        // No other owner or subsequent borrow of the block.
        drop(unsafe { PrivateMemory::reclaim(leaked.as_mut_ptr(), leaked.len()) });
        v.try_reserve_exact(8191).unwrap();
        v
    });
    assert_eq!(m.usage().used, 8192);
    assert_eq!(m.usage().refused, 2);
    pc.set_memory_limit(10);
    assert_eq!(m.usage().limit, 10);
    assert!(m.run(|| PrivateMemory::new(1)).is_err());
    buffer.shrink_to_fit();
    assert_eq!(m.usage().used, 1);
    std::thread::spawn(move || drop(buffer)).join().unwrap();
    assert_eq!(m.usage().used, 0);
    assert_eq!(m.usage().peak, 8192);
}

#[test]
fn worker_inherits_the_window_budget_and_restores_the_parent_scope() {
    static POOL: TaskPool<1> = TaskPool::new();
    static CHECKED: AtomicUsize = AtomicUsize::new(0);
    let outer = Memory::new(8192);
    let m = Memory::new(4096);
    outer.run(|| {
        m.run(|| {
            POOL.try_submit(&CHECKED, |checked| {
                let first = PrivateMemory::new(4096).unwrap();
                assert!(PrivateMemory::new(1).is_err());
                checked.store(first.bytes().len(), Ordering::Release);
            })
            .unwrap()
        });
        assert!(PrivateMemory::new(8192).is_ok());
    });
    loop {
        let (active, ended) = host::work();
        if active == 0 {
            break;
        }
        host::wait(ended);
    }
    assert_eq!(CHECKED.load(Ordering::Acquire), 4096);
    assert_eq!(m.usage().refused, 1);
    assert_eq!(m.usage().used, 0);
    assert_eq!(outer.usage().peak, 8192);
    assert!(PrivateMemory::new(1).is_err());
}

#[test]
fn scripted_network_is_permission_checked_and_never_uses_a_socket() {
    let request = Message::new(op::RECEIVE);
    let mut receipt = Message::new(op::RECEIVE);
    receipt.id = 17;
    let mut poll = Message::new(op::POLL);
    poll.id = 17;
    let mut received = Message::new(op::RECEIVE);
    received.length = 3;
    let denied = Computer::for_package("[package]\npermissions = 0");
    host::install(Some(Arc::new(denied)));
    assert_eq!(net::exchange(&request), Err(error::DENIED));
    let pc = Computer::for_package("[package]\npermissions = 512");
    host::install(Some(Arc::new(pc.clone())));
    pc.expect_network(Exchange::new(request, Ok(receipt)));
    pc.expect_network(Exchange::new(poll, Err(error::BUSY)));
    pc.expect_network(Exchange::new(poll, Ok(received)).bulk(b"abc"));
    assert_eq!(
        net::exchange(&Message::new(op::COMPLETE)),
        Err(error::DENIED)
    );
    let mut bytes = [0; 1025];
    assert_eq!(net::exchange_bulk(&request, &mut bytes).unwrap().id, 17);
    assert_eq!(net::exchange_bulk(&poll, &mut bytes), Err(error::BUSY));
    assert_eq!(net::exchange_bulk(&poll, &mut bytes).unwrap().length, 3);
    assert_eq!(&bytes[..4], b"abc\0");
    let mut send = Message::new(op::SEND);
    send.length = 3;
    pc.expect_network(Exchange::new(send, Err(error::RESET)).bulk(b"abc"));
    assert_eq!(net::exchange_bulk(&send, &mut bytes), Err(error::RESET));
    pc.check_services();
    assert_eq!(net::exchange(&request), Err(error::OFFLINE));
    host::install(None);
}
