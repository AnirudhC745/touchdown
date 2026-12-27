//! Pictures that the user pasted. They stay in memory and never become a file of their own.

use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Mutex;
use touchdown_models::Image;
use touchdown_models::media::{base64, sniff};

const NAME: &str = "screenshot-";
/// More than one message will ever need, and few enough that a long day does not fill the memory.
const MOST: usize = 20;

#[derive(Default)]
pub struct Pictures(Mutex<VecDeque<(String, Image)>>);

impl Pictures {
    /// Keeps a picture and returns the name that stands for it in a message, as `@name`.
    /// The name comes from the content, so an old message can never bring up another picture.
    pub fn keep(&self, bytes: &[u8]) -> Option<String> {
        let (_, mime) = sniff(bytes).filter(|(_, m)| m.starts_with("image/"))?;
        let mut h = DefaultHasher::new();
        bytes.hash(&mut h);
        let name = format!("{NAME}{:012x}", h.finish() >> 16);
        let mut all = self.0.lock().unwrap();
        all.retain(|(n, _)| *n != name);
        all.push_back((name.clone(), Image { mime: mime.into(), base64: base64(bytes) }));
        if all.len() > MOST {
            all.pop_front();
        }
        Some(name)
    }

    pub fn get(&self, name: &str) -> Option<Image> {
        self.0.lock().unwrap().iter().find(|(n, _)| n == name).map(|(_, i)| i.clone())
    }
}

/// Whether this is the name of a pasted picture, also of one that is gone.
pub fn is_name(s: &str) -> bool {
    s.strip_prefix(NAME).is_some_and(|h| h.len() == 12 && h.chars().all(|c| c.is_ascii_hexdigit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_newest_pictures_by_content() {
        let p = Pictures::default();
        let make = |n: u8| [touchdown_models::fake::PNG, &[n]].concat();
        let first = p.keep(&make(0)).unwrap();
        assert!(is_name(&first) && !is_name("screenshot-of-the-page") && !is_name("a.png"));
        assert_eq!(p.keep(&make(0)).unwrap(), first);
        assert_eq!(p.get(&first).unwrap().mime, "image/png");
        for n in 1..=20 {
            assert_ne!(p.keep(&make(n)).unwrap(), first);
        }
        assert!(p.get(&first).is_none() && p.0.lock().unwrap().len() == 20);
        assert!(p.keep(b"text").is_none());
    }
}
