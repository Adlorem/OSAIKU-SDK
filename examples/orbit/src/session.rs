//! One atomic replacement contains both documents. No pointers, scopes or
//! pending tasks survive a restart. A failed read must never trigger a write.
use crate::model::Recipe;
use osaiku_runtime::{
    packages::status,
    private_data::{self as data, exchange_patiently},
};
const NAME: &[u8] = b"orbit-v1";

#[derive(Clone, Copy)]
pub enum Session {
    Load,
    Loaded(Result<Option<[Recipe; 2]>, ()>),
    Save([Recipe; 2]),
    Saved([Recipe; 2], bool),
}
impl Session {
    pub fn work(&mut self) {
        *self = match *self {
            Self::Load => Self::Loaded(read()),
            Self::Save(recipes) => Self::Saved(
                recipes,
                data::replace_with(1, NAME, &encode(recipes), exchange_patiently).is_ok(),
            ),
            _ => return,
        }
    }
}
fn encode(recipes: [Recipe; 2]) -> [u8; 10] {
    let mut buffer = *b"ORB1......";
    for (row, r) in buffer[4..].chunks_exact_mut(3).zip(recipes) {
        row.copy_from_slice(&[r.shape, r.palette, r.zoom]);
    }
    buffer
}
fn decode(bytes: &[u8]) -> Result<[Recipe; 2], ()> {
    if bytes.len() != 10 || !bytes.starts_with(b"ORB1") {
        return Err(());
    }
    let mut docs = crate::model::START;
    for (r, row) in docs.iter_mut().zip(bytes[4..].chunks_exact(3)) {
        if row[0] >= 4 || row[1] >= 3 || row[2] >= 5 {
            return Err(());
        }
        *r = Recipe {
            shape: row[0],
            palette: row[1],
            zoom: row[2],
        };
    }
    Ok(docs)
}
fn read() -> Result<Option<[Recipe; 2]>, ()> {
    let mut req = data::Request {
        operation: data::READ,
        sequence: 1,
        length: 11,
        ..data::Request::EMPTY
    };
    req.name[..NAME.len()].copy_from_slice(NAME);
    let response = exchange_patiently(&req).map_err(|_| ())?;
    match response.status {
        status::UNAVAILABLE => Ok(None),
        status::OK => decode(&response.bytes[..response.length as usize]).map(Some),
        _ => Err(()),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshots_have_a_version_exact_length_and_bounded_parameters() {
        let docs = crate::model::START;
        let mut bytes = encode(docs);
        assert_eq!(decode(&bytes), Ok(docs));
        assert!(decode(&bytes[..9]).is_err());
        assert!(decode(&[0; 11]).is_err());
        bytes[3] = b'2';
        assert!(decode(&bytes).is_err());
        bytes[3] = b'1';
        bytes[8] = 3;
        assert!(decode(&bytes).is_err());
    }
}
