const MAX_TEXT: usize = 4096;
const MAX_INPUT: usize = 64 * 1024;

#[derive(Default)]
enum Escape {
    #[default]
    Text,
    Start,
    Intermediate,
    Csi,
    Osc,
    OscEnd,
    String,
    StringEnd,
}

#[derive(Default)]
pub(crate) struct LoginBanner {
    text: String,
    escape: Escape,
    utf8: Vec<u8>,
    input: usize,
    full: bool,
    carriage_return: bool,
}

impl LoginBanner {
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn push(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            if self.full || self.input == MAX_INPUT {
                break;
            }
            // ANSI-only streams must also have a finite processing window.
            self.input += 1;
            match self.escape {
                Escape::Text => self.text_byte(byte),
                Escape::Start => {
                    self.escape = match byte {
                        b'[' => Escape::Csi,
                        b']' => Escape::Osc,
                        b'P' | b'X' | b'^' | b'_' => Escape::String,
                        0x20..=0x2f => Escape::Intermediate,
                        0x1b => Escape::Start,
                        _ => Escape::Text,
                    };
                }
                Escape::Intermediate => {
                    if !(0x20..=0x2f).contains(&byte) {
                        self.escape = Escape::Text;
                    }
                }
                Escape::Csi => match byte {
                    0x1b => self.escape = Escape::Start,
                    0x40..=0x7e => self.escape = Escape::Text,
                    _ => {}
                },
                Escape::Osc => match byte {
                    0x07 => self.escape = Escape::Text,
                    0x1b => self.escape = Escape::OscEnd,
                    _ => {}
                },
                Escape::OscEnd => {
                    self.escape = match byte {
                        b'\\' | 0x07 => Escape::Text,
                        0x1b => Escape::OscEnd,
                        _ => Escape::Osc,
                    };
                }
                Escape::String => {
                    if byte == 0x1b {
                        self.escape = Escape::StringEnd;
                    }
                }
                Escape::StringEnd => {
                    self.escape = match byte {
                        b'\\' => Escape::Text,
                        0x1b => Escape::StringEnd,
                        _ => Escape::String,
                    };
                }
            }
        }
    }

    fn text_byte(&mut self, byte: u8) {
        if !self.utf8.is_empty() {
            self.utf8.push(byte);
            match std::str::from_utf8(&self.utf8) {
                Ok(text) => {
                    let character = text.chars().next().unwrap();
                    self.utf8.clear();
                    self.character(character);
                }
                Err(error) if error.error_len().is_none() && self.utf8.len() < 4 => {}
                Err(_) => {
                    self.utf8.clear();
                    self.character('\u{fffd}');
                    self.text_byte(byte);
                }
            }
            return;
        }
        match byte {
            0x1b => self.escape = Escape::Start,
            0x9b => self.escape = Escape::Csi,
            0x9d => self.escape = Escape::Osc,
            0x90 | 0x98 | 0x9e | 0x9f => self.escape = Escape::String,
            0xc2..=0xf4 => self.utf8.push(byte),
            0x80..=0xff => self.character('\u{fffd}'),
            _ => self.character(char::from(byte)),
        }
    }

    fn character(&mut self, character: char) {
        match character {
            '\u{009b}' => self.escape = Escape::Csi,
            '\u{009d}' => self.escape = Escape::Osc,
            '\u{0090}' | '\u{0098}' | '\u{009e}' | '\u{009f}' => self.escape = Escape::String,
            '\r' => {
                self.append('\n');
                self.carriage_return = true;
            }
            '\n' => {
                if !self.carriage_return {
                    self.append('\n');
                }
                self.carriage_return = false;
            }
            '\t' => {
                self.append(character);
                self.carriage_return = false;
            }
            _ if character.is_control() => {}
            _ => {
                self.append(character);
                self.carriage_return = false;
            }
        }
    }

    fn append(&mut self, character: char) {
        if self.text.len() + character.len_utf8() > MAX_TEXT {
            self.full = true;
            return;
        }
        self.text.push(character);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_and_split_controls_produce_the_same_bounded_plain_text() {
        let bytes =
            "\x1b[32m欢迎\x1b[0m 日本語 🍅\r\n\x1b]0;private title\x07login\tready\r\n\x1b(B"
                .as_bytes();
        let mut complete = LoginBanner::default();
        complete.push(bytes);
        assert_eq!(complete.text(), "欢迎 日本語 🍅\nlogin\tready\n");
        for boundary in 0..=bytes.len() {
            let mut split = LoginBanner::default();
            split.push(&bytes[..boundary]);
            split.push(&bytes[boundary..]);
            assert_eq!(split.text(), complete.text());
        }
        let mut single = LoginBanner::default();
        for byte in bytes {
            single.push(&[*byte]);
        }
        assert_eq!(single.text(), complete.text());
    }

    #[test]
    fn osc_and_control_strings_never_keep_urls_clipboard_or_device_payloads() {
        let mut banner = LoginBanner::default();
        banner.push(b"\x1b]8;;https://private.example/token\x1b\\link\x1b]8;;\x1b\\");
        banner.push(b"\x1b]52;c;c2VjcmV0\x07\x1bPdevice-payload\x1b\\ok\0\x07");
        assert_eq!(banner.text(), "linkok");
    }

    #[test]
    fn text_limit_stops_at_a_valid_utf8_boundary_without_reopening() {
        let mut banner = LoginBanner::default();
        banner.push("界".repeat(2000).as_bytes());
        assert_eq!(banner.text().len(), 4095);
        assert!(banner.text().chars().all(|character| character == '界'));
        banner.push(b"must-not-appear");
        assert_eq!(banner.text().len(), 4095);
    }

    #[test]
    fn unterminated_control_strings_and_ansi_only_streams_remain_bounded() {
        let mut banner = LoginBanner::default();
        banner.push(b"hello\x1b]52;c;");
        banner.push(&vec![b'a'; MAX_INPUT]);
        banner.push(b"\x07must-not-appear");
        assert_eq!(banner.text(), "hello");
        assert_eq!(banner.input, MAX_INPUT);
    }

    #[test]
    fn invalid_utf8_cannot_hide_a_subsequent_escape_or_break_valid_text() {
        let mut banner = LoginBanner::default();
        banner.push(&[0xc3, 0x1b, b'[', b'3', b'1', b'm', b'x', 0xff]);
        assert_eq!(banner.text(), "\u{fffd}x\u{fffd}");
    }
}
