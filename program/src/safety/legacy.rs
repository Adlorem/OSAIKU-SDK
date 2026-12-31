//! Import the former two-slot copy without exposing a partial list of documents.
use super::*;

const HEAD: &str = "copy";
const SLOTS: usize = 8;

fn field<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
    let (length, after) = rest.split_first_chunk::<4>()?;
    let (value, after) = after.split_at_checked(u32::from_le_bytes(*length) as usize)?;
    *rest = after;
    Some(value)
}

pub(super) fn import(header: &[u8]) -> Result<Vec<Entry>, u64> {
    let mut head = [0; 10];
    match read(HEAD, 0, &mut head) {
        Ok(0) | Err(status::UNAVAILABLE) => return Ok(Vec::new()),
        Ok(9) if head[0] < 2 => {}
        Ok(_) => return Err(status::FAILED),
        Err(error) => return Err(error),
    }
    let length = u64::from_le_bytes(head[1..9].try_into().unwrap());
    if length > (SLOTS * MAX_FILE_BYTES) as u64 {
        return Err(status::FAILED);
    }
    let length = length as usize;
    if length == 0 {
        return Ok(Vec::new());
    }
    let names = || (0..length.div_ceil(MAX_FILE_BYTES)).map(|i| format!("copy-{}-{i}", head[0]));
    let data = read_parts(length, names())?;
    let mut documents = Vec::new();
    if header.is_empty() {
        documents.push(("", data.as_slice()));
    } else {
        let mut rest = data.strip_prefix(header).ok_or(status::FAILED)?;
        while !rest.is_empty() {
            if documents.len() == PARTS {
                return Err(status::FAILED);
            }
            let title = core::str::from_utf8(field(&mut rest).ok_or(status::FAILED)?)
                .map_err(|_| status::FAILED)?;
            documents.push((title, field(&mut rest).ok_or(status::FAILED)?));
        }
        if documents.is_empty() {
            return Err(status::FAILED);
        }
    }

    // Until this single index write succeeds the old file is the only authority.
    let mut entries = Vec::new();
    for (i, (title, bytes)) in documents.into_iter().enumerate() {
        entries.push(stage(&entries, i as u64 + 1, title, bytes)?);
    }
    write(INDEX, &encode(&entries))?;
    if write(HEAD, &[]).is_ok() {
        for name in names() {
            let _ = write(&name, &[]);
        }
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use osaiku_testkit::Computer;

    fn previous(computer: &Computer, bytes: &[u8]) {
        let mut head = vec![1];
        head.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        computer.put_private_file(HEAD, &head);
        for (i, chunk) in bytes.chunks(MAX_FILE_BYTES).enumerate() {
            computer.put_private_file(&format!("copy-1-{i}"), chunk);
        }
    }

    #[test]
    fn upgrading_after_any_interruption_recovers_every_document_once() {
        let mut bytes = b"Doc1".to_vec();
        for field in ["Żółw", "first", "Two", "second"] {
            bytes.extend_from_slice(&(field.len() as u32).to_le_bytes());
            bytes.extend_from_slice(field.as_bytes());
        }
        for writes in 0..=6 {
            let computer = Computer::new();
            let _run = computer.run();
            previous(&computer, &bytes);
            computer.power_for(Some(writes));
            let mut keeper = Keeper::with_legacy(b"Doc1");
            keeper.work();
            computer.power_for(None);
            let mut keeper = Keeper::with_legacy(b"Doc1");
            keeper.work();
            let Care::Found(copies) = keeper.done else {
                panic!("after {writes} writes")
            };
            assert_eq!(copies.len(), 2);
            assert_eq!(copies[0].title, "Żółw");
            assert_eq!(copies[0].data, Ok(b"first".to_vec()));
            assert_eq!(copies[1].title, "Two");
            assert_eq!(copies[1].data, Ok(b"second".to_vec()));
            assert_ne!(copies[0].key, copies[1].key);
            keep(&[]).unwrap();
            assert!(found(Some(b"Doc1")).unwrap().is_empty());
        }
    }

    #[test]
    fn unreadable_legacy_work_stays_intact_and_stops_new_writes() {
        let computer = Computer::new();
        let _run = computer.run();
        previous(&computer, b"Doc1\x04\x00\x00\x00abc");
        let mut keeper = Keeper::with_legacy(b"Doc1");
        keeper.work();
        assert!(matches!(keeper.done, Care::ReadFailed(_)));
        keeper.task = Task::Keep(Vec::new(), 0);
        keeper.work();
        assert!(matches!(keeper.done, Care::Kept { result: Err(_), .. }));
        assert!(computer.private_file(INDEX).is_none());
        assert_eq!(
            computer.private_file("copy-1-0").unwrap(),
            b"Doc1\x04\x00\x00\x00abc"
        );
    }

    #[test]
    fn a_single_copy_spanning_two_parts_round_trips() {
        let computer = Computer::for_package("private_data_bytes = 16_777_216");
        let _run = computer.run();
        let bytes = vec![42; MAX_FILE_BYTES + 1];
        previous(&computer, &bytes);
        let mut restored = found(Some(b"")).unwrap();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored.remove(0).data, Ok(bytes));
        assert!(computer.private_file(HEAD).unwrap().is_empty());
    }
}
