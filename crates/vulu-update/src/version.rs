//! Sürüm ayrıştırma ve karşılaştırma (semver benzeri).
use std::cmp::Ordering;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Id {
    Num(u64),
    Text(String),
}

impl Ord for Id {
    fn cmp(&self, o: &Self) -> Ordering {
        match (self, o) {
            (Id::Num(a), Id::Num(b)) => a.cmp(b),
            (Id::Num(_), Id::Text(_)) => Ordering::Less,
            (Id::Text(_), Id::Num(_)) => Ordering::Greater,
            (Id::Text(a), Id::Text(b)) => a.cmp(b),
        }
    }
}
impl PartialOrd for Id {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

/// Ayrıştırılmış sürüm: `0.31`, `0.31.2`, `0.32.0-beta.3`; baştaki `v` ve `+meta` atılır.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ver {
    nums: [u64; 3],
    pre: Vec<Id>,
}

impl Ver {
    pub fn parse(s: &str) -> Option<Ver> {
        let s = s.trim();
        let s = s.strip_prefix(['v', 'V']).unwrap_or(s);
        let s = s.split('+').next()?;
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (s, None),
        };
        let mut nums = [0u64; 3];
        let parts: Vec<&str> = core.split('.').collect();
        if parts.len() < 2 || parts.len() > 3 {
            return None;
        }
        for (i, p) in parts.iter().enumerate() {
            if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            nums[i] = p.parse().ok()?;
        }
        let pre = match pre {
            None => Vec::new(),
            Some(p) => {
                let mut v = Vec::new();
                for id in p.split('.') {
                    if id.is_empty() {
                        return None;
                    }
                    v.push(if id.bytes().all(|b| b.is_ascii_digit()) {
                        Id::Num(id.parse().ok()?)
                    } else {
                        Id::Text(id.to_string())
                    });
                }
                v
            }
        };
        Some(Ver { nums, pre })
    }
}

impl Ord for Ver {
    fn cmp(&self, o: &Self) -> Ordering {
        self.nums.cmp(&o.nums).then_with(|| {
            // Ön sürümü olmayan, ön sürümlüden büyüktür.
            match (self.pre.is_empty(), o.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => self.pre.cmp(&o.pre),
            }
        })
    }
}
impl PartialOrd for Ver {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

/// `remote`, `local`'dan yeni mi? Ayrıştırılamazsa `false` (yanlış yöne güncelleme yok).
pub fn is_newer(remote: &str, local: &str) -> bool {
    match (Ver::parse(remote), Ver::parse(local)) {
        (Some(r), Some(l)) => r > l,
        _ => false,
    }
}
