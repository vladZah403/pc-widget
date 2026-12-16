//! The widget's grid: which cards it shows, in what order and how big.
//! In the settings a card is its name, with a size the user chose after it:
//! "gpu", "ram:half".

/// A card's place in the two columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    /// One of the two columns.
    Half,
    /// The whole row.
    Row,
    /// The whole row with the last minute drawn big under it (the cards look).
    Large,
}

impl Size {
    const NAMES: [(&'static str, Size); 3] =
        [("half", Size::Half), ("row", Size::Row), ("large", Size::Large)];
}

/// Every card, with its name in the menu and the settings.
pub const CARDS: &[(&str, &str)] = &[
    ("cpu", "Процессор"),
    ("gpu", "Видеокарта"),
    ("ram", "Память"),
    ("disks", "Диск"),
    ("temps", "Температура CPU"),
    ("cores", "Ядра"),
    ("net_graph", "График сети"),
    ("disk_io", "Чтение и запись диска"),
    ("battery", "Батарея"),
    ("ssd", "Здоровье SSD"),
    ("fans", "Вентиляторы"),
    ("uptime", "Время без перезагрузки"),
];
/// The first ones are there until the user chooses.
const USUAL: usize = 4;

/// The line under the cards.
pub const FOOTER: &[(&str, &str)] = &[("net", "Сеть"), ("ping", "Пинг")];

/// Cards with a last minute (or the cores) to draw.
const GRAPHS: &[&str] = &["cpu", "gpu", "ram", "disks", "cores", "net_graph", "disk_io"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Card {
    pub key: &'static str,
    /// None: as the look has it.
    pub size: Option<Size>,
}

impl Card {
    /// The card by its key, the look's size.
    pub fn new(key: &str) -> Option<Card> {
        CARDS.iter().find(|(k, _)| *k == key).map(|(k, _)| Card { key: k, size: None })
    }

    fn parse(text: &str) -> Option<Card> {
        let (key, size) = text.split_once(':').unwrap_or((text, ""));
        let size = Size::NAMES.iter().find(|(n, _)| *n == size).map(|(_, s)| *s);
        Card::new(key).map(|c| Card { size, ..c })
    }

    fn store(&self) -> String {
        match Size::NAMES.iter().find(|(_, s)| Some(*s) == self.size) {
            Some((name, _)) => format!("{}:{name}", self.key),
            None => self.key.to_string(),
        }
    }

    pub fn name(&self) -> &'static str {
        CARDS.iter().find(|(k, _)| *k == self.key).map_or("", |(_, n)| n)
    }

    /// The sizes it can have: gauges don't have the large one, nor do cards
    /// without anything to draw in it.
    pub fn sizes(&self, gauges: bool) -> &'static [Size] {
        if gauges || !GRAPHS.contains(&self.key) {
            &[Size::Half, Size::Row]
        } else {
            &[Size::Half, Size::Row, Size::Large]
        }
    }

    /// Its size in this look: the cards look has rows, the gauges look halves.
    pub fn sized(&self, gauges: bool) -> Size {
        let usual = if gauges { Size::Half } else { Size::Row };
        match self.size.unwrap_or(usual) {
            Size::Large if !self.sizes(gauges).contains(&Size::Large) => Size::Row,
            s => s,
        }
    }

    /// With the next of its sizes, after the largest the smallest.
    pub fn resized(&self, gauges: bool) -> Card {
        let all = self.sizes(gauges);
        let at = all.iter().position(|s| *s == self.sized(gauges)).unwrap_or(0);
        Card { size: Some(all[(at + 1) % all.len()]), ..*self }
    }
}

/// The cards a new user's widget has.
pub fn usual() -> Vec<Card> {
    CARDS[..USUAL].iter().map(|(key, _)| Card { key, size: None }).collect()
}

/// The settings' list; unknown and repeated cards are dropped.
pub fn parse(list: &[String]) -> Vec<Card> {
    let mut out: Vec<Card> = Vec::new();
    for c in list.iter().filter_map(|t| Card::parse(t)) {
        if !out.iter().any(|o| o.key == c.key) {
            out.push(c);
        }
    }
    out
}

pub fn store(cards: &[Card]) -> Vec<String> {
    cards.iter().map(Card::store).collect()
}

/// Where a card lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub row: usize,
    /// 0 or 1; whole rows are at 0.
    pub col: usize,
    pub size: Size,
}

/// The cards in two columns, in their order. A half with no half after it
/// takes the whole row, so the widget has no holes.
pub fn place(sizes: &[Size]) -> Vec<Place> {
    let mut out = Vec::with_capacity(sizes.len());
    let (mut i, mut row) = (0, 0);
    while i < sizes.len() {
        match (sizes[i], sizes.get(i + 1)) {
            (Size::Half, Some(Size::Half)) => {
                out.extend([0, 1].map(|col| Place { row, col, size: Size::Half }));
                i += 2;
            }
            (size, _) => {
                let size = if size == Size::Half { Size::Row } else { size };
                out.push(Place { row, col: 0, size });
                i += 1;
            }
        }
        row += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(t: &[&str]) -> Vec<String> {
        t.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn through_the_settings() {
        let cards = parse(&list(&["ram:half", "nope", "cpu", "ram", "fans:huge", "gpu:large"]));
        assert_eq!(store(&cards), ["ram:half", "cpu", "fans", "gpu:large"], "known, once, known sizes");
        assert_eq!(store(&usual()), ["cpu", "gpu", "ram", "disks"]);
        assert_eq!(cards[0].name(), "Память");
    }

    #[test]
    fn sizes_by_look() {
        let cpu = Card::new("cpu").unwrap();
        assert_eq!((cpu.sized(false), cpu.sized(true)), (Size::Row, Size::Half));
        let large = cpu.resized(false);
        assert_eq!((large.sized(false), large.sized(true)), (Size::Large, Size::Row));
        assert_eq!(large.resized(false).sized(false), Size::Half);
        // nothing to draw big
        let fans = Card { size: Some(Size::Large), ..Card::new("fans").unwrap() };
        assert_eq!(fans.sized(false), Size::Row);
        assert_eq!(fans.resized(false).size, Some(Size::Half));
    }

    #[test]
    fn no_holes() {
        use Size::*;
        let at = |s: &[Size]| place(s).iter().map(|p| (p.row, p.col, p.size)).collect::<Vec<_>>();
        assert_eq!(at(&[Half, Half, Half]), [(0, 0, Half), (0, 1, Half), (1, 0, Row)]);
        assert_eq!(at(&[Half, Row, Half, Half]), [(0, 0, Row), (1, 0, Row), (2, 0, Half), (2, 1, Half)]);
        assert_eq!(at(&[Large, Half]), [(0, 0, Large), (1, 0, Row)]);
        assert!(at(&[]).is_empty());
    }
}
