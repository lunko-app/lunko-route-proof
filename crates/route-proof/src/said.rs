//! What a program has said so far, kept while it goes on speaking.

use std::io::Read;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use crate::journal::lock;

#[derive(Default)]
struct Heard {
    bytes: Vec<u8>,
    ended: bool,
}

#[derive(Clone, Default)]
pub struct Said(Arc<(Mutex<Heard>, Condvar)>);

impl Said {
    /// Listens to `pipe` until its end.
    pub fn of(mut pipe: impl Read + Send + 'static) -> Said {
        let said = Said::default();
        let told = said.clone();
        thread::spawn(move || {
            let mut piece = [0; 4096];
            loop {
                let size = pipe.read(&mut piece).unwrap_or(0);
                let (heard, changed) = &*told.0;
                let mut heard = lock(heard);
                heard.bytes.extend(&piece[..size]);
                heard.ended = size == 0;
                changed.notify_all();
                if size == 0 {
                    return;
                }
            }
        });
        said
    }

    /// Waits up to `wait` until `words` are said; `false` when they were not, also when the program can say
    /// no more.
    pub fn wait_for(&self, words: &str, wait: Duration) -> bool {
        let has = |heard: &Heard| {
            heard
                .bytes
                .windows(words.len().max(1))
                .any(|piece| piece == words.as_bytes())
        };
        let (heard, changed) = &*self.0;
        let (heard, _) = changed
            .wait_timeout_while(lock(heard), wait, |heard| !heard.ended && !has(heard))
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        has(&heard)
    }

    /// Everything it said, once its pipe has ended or `wait` is over.
    pub fn all(&self, wait: Duration) -> String {
        let (heard, changed) = &*self.0;
        let (heard, _) = changed
            .wait_timeout_while(lock(heard), wait, |heard| !heard.ended)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        String::from_utf8_lossy(&heard.bytes).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn words_are_heard_while_the_program_still_speaks() {
        let (reader, mut writer) = std::io::pipe().unwrap();
        let said = Said::of(reader);
        writer.write_all(b"The text.\nSend ").unwrap();
        assert!(!said.wait_for("Send it?", Duration::from_millis(50)));
        // The question has no end of a line after it, and comes in two pieces.
        writer.write_all(b"it? [y/N] ").unwrap();
        assert!(said.wait_for("Send it?", Duration::from_secs(5)));
        writer.write_all(b"\nYES").unwrap();
        drop(writer);
        assert_eq!(
            said.all(Duration::from_secs(5)),
            "The text.\nSend it? [y/N] \nYES"
        );
        assert!(!said.wait_for("NO", Duration::from_secs(5)));
    }
}
