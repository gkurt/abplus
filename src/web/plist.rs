//! Reads binary property lists, as far as Safari's web archives need them. macOS does that itself.

/// A property list. Nothing is unpacked before it is asked for.
pub struct Plist<'a> {
    bytes: &'a [u8],
    /// How many bytes a place in the file has, and the number of an object.
    place: usize,
    number: usize,
    /// Where the places of all objects are.
    table: usize,
    count: usize,
    first: usize,
}

pub enum Value<'a> {
    Data(&'a [u8]),
    Text(String),
    List(Vec<usize>),
    /// The numbers of the keys and of their values.
    Dict(Vec<usize>, Vec<usize>),
}

fn big(bytes: &[u8]) -> Option<usize> {
    bytes.iter().try_fold(0usize, |n, b| Some(n.checked_mul(256)? + usize::from(*b)))
}

impl<'a> Plist<'a> {
    pub fn read(bytes: &'a [u8]) -> Option<Plist<'a>> {
        let end = bytes.strip_prefix(b"bplist0")?.last_chunk::<32>()?;
        let long = |at: usize| big(&end[at..at + 8]);
        let list = Plist { bytes, place: end[6].into(), number: end[7].into(), count: long(8)?, first: long(16)?, table: long(24)? };
        let sizes = (1..=8).contains(&list.place) && (1..=8).contains(&list.number);
        (sizes && list.count.checked_mul(list.place)?.checked_add(list.table)? <= bytes.len()).then_some(list)
    }

    pub fn first(&self) -> usize {
        self.first
    }

    fn slice(&self, at: usize, length: usize) -> Option<&'a [u8]> {
        self.bytes.get(at..at.checked_add(length)?)
    }

    pub fn value(&self, object: usize) -> Option<Value<'a>> {
        if object >= self.count {
            return None;
        }
        let at = big(self.slice(self.table + object * self.place, self.place)?)?;
        let mark = *self.bytes.get(at)?;
        let (mut at, mut length) = (at + 1, usize::from(mark & 15));
        // A larger length is a number of its own.
        if length == 15 && mark >> 4 != 0 {
            let size = 1usize << (*self.bytes.get(at)? & 15).min(4);
            length = big(self.slice(at + 1, size)?)?;
            at += 1 + size;
        }
        let numbers = |at: usize| Some(self.slice(at, length.checked_mul(self.number)?)?.chunks(self.number).filter_map(big).collect::<Vec<_>>());
        Some(match mark >> 4 {
            4 => Value::Data(self.slice(at, length)?),
            5 => Value::Text(self.slice(at, length)?.iter().map(|b| char::from(*b)).collect()),
            6 => {
                let units: Vec<u16> = self.slice(at, length.checked_mul(2)?)?.chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                Value::Text(String::from_utf16_lossy(&units))
            }
            10 => Value::List(numbers(at)?),
            13 => Value::Dict(numbers(at)?, numbers(at + length * self.number)?),
            _ => return None,
        })
    }

    /// The value of a key in the object `dict`.
    pub fn get(&self, dict: usize, key: &str) -> Option<usize> {
        let Value::Dict(keys, values) = self.value(dict)? else { return None };
        keys.into_iter().zip(values).find(|(k, _)| matches!(self.value(*k), Some(Value::Text(t)) if t == key)).map(|(_, v)| v)
    }

    pub fn text(&self, dict: usize, key: &str) -> Option<String> {
        match self.value(self.get(dict, key)?)? {
            Value::Text(t) => Some(t),
            _ => None,
        }
    }

    pub fn data(&self, dict: usize, key: &str) -> Option<&'a [u8]> {
        match self.value(self.get(dict, key)?)? {
            Value::Data(d) => Some(d),
            _ => None,
        }
    }

    pub fn list(&self, dict: usize, key: &str) -> Vec<usize> {
        match self.get(dict, key).and_then(|o| self.value(o)) {
            Some(Value::List(l)) => l,
            _ => Vec::new(),
        }
    }
}
