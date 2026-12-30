//! Exact, ordered service responses. No sockets or real disk I/O.
use osaiku_runtime::{
    network::{error, op, Message},
    packages::status,
};
use std::collections::VecDeque;

/// One application request and the service response to return. For bulk SEND
/// supply the expected bytes, for a successful bulk RECEIVE poll the returned
/// bytes. An empty slice means that no out-of-line data travels in this step.
pub struct Exchange {
    request: Message,
    response: Result<Message, i64>,
    bulk: Vec<u8>,
}
impl Exchange {
    pub fn new(request: Message, response: Result<Message, i64>) -> Self {
        Self {
            request,
            response,
            bulk: Vec::new(),
        }
    }
    pub fn bulk(mut self, bytes: &[u8]) -> Self {
        self.bulk = bytes.to_vec();
        self
    }
}
#[derive(Default)]
pub(crate) struct Services {
    pub network: VecDeque<Exchange>,
    pub private: VecDeque<(u64, u64)>,
    pub picker: VecDeque<(u64, u64)>,
    pub unexpected: usize,
}
impl Services {
    pub fn network(&mut self, r: &Message, bulk: Option<&mut [u8]>) -> Result<Message, i64> {
        let Some(next) = self.network.front() else {
            self.unexpected += 1;
            return Err(error::OFFLINE);
        };
        if *r != next.request {
            self.unexpected += 1;
            return Err(error::INVALID);
        }
        let capacity = bulk.as_ref().map_or(0, |b| b.len());
        let reply = next.response;
        if let Ok(answer) = reply {
            Message::decode_with_bulk(&answer.encode(), capacity)?;
        }
        let receive = reply
            .ok()
            .filter(|a| a.operation == op::RECEIVE && a.result == 0 && r.operation == op::POLL);
        let matches = match (bulk, receive) {
            (Some(data), _) if r.operation == op::SEND => {
                data.get(..r.length as usize) == Some(next.bulk.as_slice())
            }
            (Some(data), Some(answer)) => {
                let n = answer.length as usize;
                if n == next.bulk.len() && n <= data.len() {
                    data[..n].copy_from_slice(&next.bulk);
                    true
                } else {
                    false
                }
            }
            _ => next.bulk.is_empty(),
        };
        if !matches {
            self.unexpected += 1;
            return Err(error::INVALID);
        }
        self.network.pop_front();
        reply
    }
}

/// A fault is consumed only by the next matching operation. Other calls
/// continue normally, so tests can target the final PUBLISH in a long save.
pub(crate) fn fault(queue: &mut VecDeque<(u64, u64)>, operation: u64) -> Option<u64> {
    if queue.front()?.0 != operation {
        return None;
    }
    let (_, code) = queue.pop_front()?;
    debug_assert_ne!(code, status::OK);
    Some(code)
}
