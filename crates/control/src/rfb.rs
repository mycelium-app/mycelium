pub const HANDSHAKE_LENGTH: usize = 14;

pub struct ClientFilter {
    pending: Vec<u8>,
    handshake_remaining: usize,
    lost_sync: bool,
}

enum Message {
    Incomplete,
    Unknown,
    Known { length: usize, input: bool },
}

fn read_u16(bytes: &[u8], at: usize) -> usize {
    u16::from_be_bytes([bytes[at], bytes[at + 1]]) as usize
}

fn read_u32(bytes: &[u8], at: usize) -> usize {
    u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]) as usize
}

fn next_message(bytes: &[u8]) -> Message {
    let Some(kind) = bytes.first() else {
        return Message::Incomplete;
    };
    let needs = |length: usize| if bytes.len() < length { None } else { Some(length) };
    let known = |length: Option<usize>, input: bool| match length {
        Some(length) => Message::Known { length, input },
        None => Message::Incomplete,
    };

    match kind {
        0 => known(needs(20), false),
        2 => match needs(4) {
            Some(_) => known(needs(4 + 4 * read_u16(bytes, 2)), false),
            None => Message::Incomplete,
        },
        3 => known(needs(10), false),
        4 => known(needs(8), true),
        5 => known(needs(6), true),
        6 => match needs(8) {
            Some(_) => known(needs(8 + read_u32(bytes, 4)), true),
            None => Message::Incomplete,
        },
        150 => known(needs(10), false),
        248 => match needs(9) {
            Some(_) => known(needs(9 + bytes[8] as usize), false),
            None => Message::Incomplete,
        },
        250 => known(needs(4), false),
        251 => match needs(8) {
            Some(_) => known(needs(8 + 16 * read_u16(bytes, 6)), true),
            None => Message::Incomplete,
        },
        255 => match bytes.get(1) {
            None => Message::Incomplete,
            Some(0) => known(needs(12), true),
            Some(1) => known(needs(4), false),
            Some(_) => Message::Unknown,
        },
        _ => Message::Unknown,
    }
}

impl Default for ClientFilter {
    fn default() -> ClientFilter {
        ClientFilter { pending: Vec::new(), handshake_remaining: HANDSHAKE_LENGTH, lost_sync: false }
    }
}

impl ClientFilter {
    pub fn pass(&mut self, received: &[u8], person_controls: bool) -> Vec<u8> {
        if self.lost_sync {
            return if person_controls { received.to_vec() } else { Vec::new() };
        }

        self.pending.extend_from_slice(received);

        let mut allowed = Vec::new();

        let handshake = self.handshake_remaining.min(self.pending.len());

        allowed.extend(self.pending.drain(..handshake));
        self.handshake_remaining -= handshake;

        loop {
            match next_message(&self.pending) {
                Message::Incomplete => break,
                Message::Unknown => {
                    self.lost_sync = true;

                    if person_controls {
                        allowed.append(&mut self.pending);
                    }

                    self.pending.clear();

                    break;
                }
                Message::Known { length, input } => {
                    let message: Vec<u8> = self.pending.drain(..length).collect();

                    if person_controls || !input {
                        allowed.extend(message);
                    }
                }
            }
        }

        allowed
    }
}
