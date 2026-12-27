//! Numbers written as a spreadsheet's formats ask: `#,##0.00`, `d-mmm-yy`.

use std::fmt::Write as _;

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Text(String),
    /// `0`, `#` or `?`.
    Digit(char),
    Point,
    Comma,
    Percent,
    Exponent(bool),
    Slash,
    /// `y`, `m`, `d`, `h`, `s`, or `n` for minutes, and how many of them.
    Date(char, usize),
    /// Hours, minutes or seconds in all, which don't start again.
    Elapsed(char, usize),
    /// Parts of a second, to so many digits.
    Part(usize),
    HalfDay(bool),
    /// The text of a cell that holds some.
    Words,
    General,
}

#[derive(Clone, Debug, Default)]
struct Section {
    tokens: Vec<Token>,
    condition: Option<(Compare, f64)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Compare {
    Less,
    LessOrEqual,
    More,
    MoreOrEqual,
    Equal,
    Unequal,
}

impl Compare {
    fn holds(self, value: f64, other: f64) -> bool {
        match self {
            Self::Less => value < other,
            Self::LessOrEqual => value <= other,
            Self::More => value > other,
            Self::MoreOrEqual => value >= other,
            Self::Equal => value == other,
            Self::Unequal => value != other,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Format(Vec<Section>);

/// The formats files name by a number alone.
pub fn built_in(id: u32) -> &'static str {
    match id {
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        5 => "$#,##0_);($#,##0)",
        6 => "$#,##0_);[Red]($#,##0)",
        7 => "$#,##0.00_);($#,##0.00)",
        8 => "$#,##0.00_);[Red]($#,##0.00)",
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        12 => "# ?/?",
        13 => "# ??/??",
        14 | 27..=31 | 50..=58 => "m/d/yyyy",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 | 32 | 34 => "h:mm",
        21 | 33 | 35 => "h:mm:ss",
        22 | 36 => "m/d/yyyy h:mm",
        37 => "#,##0_);(#,##0)",
        38 => "#,##0_);[Red](#,##0)",
        39 => "#,##0.00_);(#,##0.00)",
        40 => "#,##0.00_);[Red](#,##0.00)",
        41 => "_(* #,##0_);_(* (#,##0);_(* \"-\"_);_(@_)",
        42 => "_($* #,##0_);_($* (#,##0);_($* \"-\"_);_(@_)",
        43 => "_(* #,##0.00_);_(* (#,##0.00);_(* \"-\"??_);_(@_)",
        44 => "_($* #,##0.00_);_($* (#,##0.00);_($* \"-\"??_);_(@_)",
        45 => "mm:ss",
        46 => "[h]:mm:ss",
        47 => "mm:ss.0",
        48 => "##0.0E+0",
        49 => "@",
        _ => "General",
    }
}

impl Format {
    pub fn new(code: &str) -> Self {
        let mut sections = vec![Section::default()];
        let characters: Vec<char> = code.chars().collect();
        let mut at = 0;
        while at < characters.len() {
            let Some(section) = sections.last_mut() else {
                break;
            };
            let character = characters[at];
            let run = characters[at..]
                .iter()
                .take_while(|next| next.eq_ignore_ascii_case(&character))
                .count();
            let starts = |word: &str| {
                characters.len() >= at + word.len()
                    && characters[at..at + word.len()]
                        .iter()
                        .zip(word.chars())
                        .all(|(one, other)| one.eq_ignore_ascii_case(&other))
            };
            let mut length = 1;
            match character {
                ';' => sections.push(Section::default()),
                '"' => {
                    let words: String = characters[at + 1..]
                        .iter()
                        .take_while(|next| **next != '"')
                        .collect();
                    length = words.chars().count() + 2;
                    section.tokens.push(Token::Text(words));
                }
                '\\' | '!' => {
                    let next = characters.get(at + 1).copied();
                    section
                        .tokens
                        .extend(next.map(|next| Token::Text(next.into())));
                    length = 2;
                }
                // As wide as a character that isn't there.
                '_' => {
                    section.tokens.push(Token::Text(" ".into()));
                    length = 2;
                }
                // Fills a cell, whose width isn't known here.
                '*' => length = 2,
                '[' => {
                    let inside: String = characters[at + 1..]
                        .iter()
                        .take_while(|next| **next != ']')
                        .collect();
                    length = inside.chars().count() + 2;
                    bracketed(&inside, section);
                }
                '0' | '#' | '?' => section.tokens.push(Token::Digit(character)),
                '.' => {
                    let zeros = characters[at + 1..]
                        .iter()
                        .take_while(|next| **next == '0')
                        .count();
                    let is_time = section
                        .tokens
                        .iter()
                        .rev()
                        .find(|token| !matches!(token, Token::Text(_)))
                        .is_some_and(|token| {
                            matches!(token, Token::Date('s', _) | Token::Elapsed('s', _))
                        });
                    if is_time && zeros > 0 {
                        section.tokens.push(Token::Part(zeros));
                        length = zeros + 1;
                    } else {
                        section.tokens.push(Token::Point);
                    }
                }
                ',' => section.tokens.push(Token::Comma),
                '%' => section.tokens.push(Token::Percent),
                '/' => section.tokens.push(Token::Slash),
                '@' => section.tokens.push(Token::Words),
                _ if starts("General") => {
                    section.tokens.push(Token::General);
                    length = 7;
                }
                _ if starts("AM/PM") => {
                    section.tokens.push(Token::HalfDay(true));
                    length = 5;
                }
                _ if starts("A/P") => {
                    section.tokens.push(Token::HalfDay(false));
                    length = 3;
                }
                'E' | 'e' if matches!(characters.get(at + 1), Some('+' | '-')) => {
                    section
                        .tokens
                        .push(Token::Exponent(characters[at + 1] == '+'));
                    length = 2;
                }
                'y' | 'Y' | 'm' | 'M' | 'd' | 'D' | 'h' | 'H' | 's' | 'S' => {
                    section
                        .tokens
                        .push(Token::Date(character.to_ascii_lowercase(), run));
                    length = run;
                }
                'e' => section.tokens.push(Token::Date('y', 4)),
                _ => section.tokens.push(Token::Text(character.into())),
            }
            at += length;
        }
        for section in &mut sections {
            tell_minutes(&mut section.tokens);
        }
        Self(sections)
    }

    /// Whether it writes dates or times.
    #[cfg(test)]
    fn is_date(&self) -> bool {
        self.0.iter().any(Section::is_date)
    }

    /// A number as text. `is_1904` counts days from 1904 rather than 1900.
    pub fn show(&self, value: f64, is_1904: bool) -> String {
        if !value.is_finite() {
            return String::new();
        }
        let sections = &self.0;
        let has_conditions = sections.iter().any(|section| section.condition.is_some());
        let mut value = value;
        let (chosen, takes_sign) = if has_conditions {
            let found = sections.iter().find(|section| {
                section
                    .condition
                    .is_none_or(|(compare, other)| compare.holds(value, other))
            });
            (found.or(sections.last()), true)
        } else {
            match sections.len() {
                0 | 1 => (sections.first(), true),
                2 if value < 0. => (sections.get(1), false),
                2 => (sections.first(), true),
                _ if value < 0. => (sections.get(1), false),
                _ if value == 0. => (sections.get(2), true),
                _ => (sections.first(), true),
            }
        };
        let Some(section) = chosen else {
            return general(value);
        };
        if !takes_sign {
            value = value.abs();
        }
        section.show(value, is_1904)
    }

    /// What text is shown as, if that isn't the text itself.
    pub fn words(&self, words: &str) -> Option<String> {
        let section = match self.0.as_slice() {
            [_, _, _, section, ..] => section,
            [section] if section.tokens.contains(&Token::Words) => section,
            _ => return None,
        };
        let parts = section.tokens.iter().map(|token| match token {
            Token::Words => words,
            Token::Text(text) => text.as_str(),
            _ => "",
        });
        (section.tokens.as_slice() != [Token::Words]).then(|| parts.collect())
    }
}

fn bracketed(inside: &str, section: &mut Section) {
    let lower = inside.to_ascii_lowercase();
    if let Some(money) = inside.strip_prefix('$') {
        let sign = money.split('-').next().unwrap_or_default();
        if !sign.is_empty() {
            section.tokens.push(Token::Text(sign.to_owned()));
        }
    } else if !lower.is_empty()
        && ['h', 'm', 's']
            .iter()
            .any(|unit| lower.chars().all(|character| character == *unit))
    {
        let unit = lower.chars().next().unwrap_or('h');
        section.tokens.push(Token::Elapsed(unit, lower.len()));
    } else {
        let compare = [
            ("<=", Compare::LessOrEqual),
            (">=", Compare::MoreOrEqual),
            ("<>", Compare::Unequal),
            ("<", Compare::Less),
            (">", Compare::More),
            ("=", Compare::Equal),
        ];
        // Whatever else is there names a colour or a language.
        section.condition = compare
            .iter()
            .find_map(|(sign, compare)| {
                Some((*compare, lower.strip_prefix(sign)?.trim().parse().ok()?))
            })
            .or(section.condition);
    }
}

/// An `m` next to hours or seconds is minutes rather than months.
fn tell_minutes(tokens: &mut [Token]) {
    let units: Vec<(usize, char)> = tokens
        .iter()
        .enumerate()
        .filter_map(|(at, token)| match token {
            Token::Date(unit, _) | Token::Elapsed(unit, _) => Some((at, *unit)),
            _ => None,
        })
        .collect();
    for (index, (at, unit)) in units.iter().enumerate() {
        let after_hours = index > 0 && units[index - 1].1 == 'h';
        let before_seconds = units.get(index + 1).is_some_and(|next| next.1 == 's');
        if *unit == 'm'
            && (after_hours || before_seconds)
            && let Token::Date(unit, _) = &mut tokens[*at]
        {
            *unit = 'n';
        }
    }
}

impl Section {
    fn is_date(&self) -> bool {
        self.tokens
            .iter()
            .any(|token| matches!(token, Token::Date(..) | Token::Elapsed(..)))
    }

    fn show(&self, value: f64, is_1904: bool) -> String {
        if self.is_date() {
            return self.date(value, is_1904).unwrap_or_else(|| "#####".into());
        }
        let has = |wanted: &dyn Fn(&Token) -> bool| self.tokens.iter().any(wanted);
        if has(&|token| matches!(token, Token::Slash))
            && has(&|token| matches!(token, Token::Digit(_)))
        {
            return self.fraction(value);
        }
        if !has(&|token| matches!(token, Token::Digit(_))) {
            return self
                .tokens
                .iter()
                .map(|token| match token {
                    Token::General | Token::Words => general(value),
                    Token::Text(text) => text.clone(),
                    Token::Percent => "%".into(),
                    Token::Slash => "/".into(),
                    _ => String::new(),
                })
                .collect();
        }
        self.number(value)
    }

    fn number(&self, value: f64) -> String {
        let tokens = &self.tokens;
        let point = tokens
            .iter()
            .position(|token| *token == Token::Point)
            .unwrap_or(tokens.len());
        let exponent = tokens
            .iter()
            .position(|token| matches!(token, Token::Exponent(_)));
        let whole_end = point.min(exponent.unwrap_or(tokens.len()));
        let is_digit = |at: &usize| matches!(tokens[*at], Token::Digit(_));
        let wholes: Vec<usize> = (0..whole_end).filter(is_digit).collect();
        let parts: Vec<usize> = (whole_end..exponent.unwrap_or(tokens.len()))
            .filter(is_digit)
            .collect();
        let powers: Vec<usize> = (exponent.unwrap_or(tokens.len())..tokens.len())
            .filter(is_digit)
            .collect();
        // A comma between digits groups them; one after the last divides.
        let last = wholes.last().copied();
        let commas =
            |from: usize, to: usize| (from..to).filter(|at| tokens[*at] == Token::Comma).count();
        let is_grouped = match (wholes.first(), last) {
            (Some(first), Some(last)) => commas(*first, last) > 0,
            _ => false,
        };
        let thousands = last.map_or(0, |last| commas(last, whole_end))
            + parts
                .last()
                .map_or(0, |last| commas(*last, exponent.unwrap_or(tokens.len())));

        let percents = tokens
            .iter()
            .filter(|token| **token == Token::Percent)
            .count();
        let mut amount =
            value.abs() * 100f64.powi(percents as i32) / 1000f64.powi(thousands as i32);
        let mut power = 0i32;
        if exponent.is_some() && amount > 0. {
            power = amount.log10().floor() as i32;
            let step = wholes.len().max(1) as i32;
            // More than one digit before the point moves in steps of so many.
            if step > 1 {
                power = power.div_euclid(step) * step;
            }
            amount /= 10f64.powi(power);
            let rounded = round(amount, parts.len());
            if rounded.0.len() as i32 > step {
                power += step;
                amount /= 10f64.powi(step);
            }
        }
        let (whole, part) = round(amount, parts.len());
        let whole = whole.trim_start_matches('0');
        let is_zero = whole.is_empty() && part.bytes().all(|digit| digit == b'0');

        let mut text = String::new();
        if value < 0. && !is_zero {
            text.push('-');
        }
        let mut digits = whole.chars();
        // The first place takes whatever the others leave.
        let mut left = whole.len();
        let shown = part.trim_end_matches('0').len();
        let mut power_digits = power.unsigned_abs().to_string();
        for (at, token) in tokens.iter().enumerate() {
            match token {
                Token::Digit(kind) if at < whole_end => {
                    let places = wholes.iter().filter(|place| **place >= at).count();
                    let is_first = wholes.first() == Some(&at);
                    let take = if is_first {
                        left.saturating_sub(places - 1).max(1)
                    } else {
                        1
                    };
                    for place in (places..places + take).rev() {
                        let digit = if left >= place {
                            left -= 1;
                            digits.next()
                        } else {
                            match kind {
                                '0' => Some('0'),
                                '?' => Some(' '),
                                _ => None,
                            }
                        };
                        if let Some(digit) = digit {
                            text.push(digit);
                            if is_grouped
                                && place > 1
                                && (place - 1).is_multiple_of(3)
                                && digit != ' '
                            {
                                text.push(',');
                            }
                        }
                    }
                }
                Token::Digit(kind) if exponent.is_none_or(|exponent| at < exponent) => {
                    let place = parts.iter().filter(|place| **place < at).count();
                    let digit = part
                        .as_bytes()
                        .get(place)
                        .map_or('0', |digit| char::from(*digit));
                    if place < shown || *kind == '0' {
                        text.push(digit);
                    } else if *kind == '?' {
                        text.push(' ');
                    }
                }
                Token::Digit(_) => {
                    if powers.first() == Some(&at) {
                        while power_digits.len() < powers.len() {
                            power_digits.insert(0, '0');
                        }
                        text.push_str(&power_digits);
                    }
                }
                Token::Point => {
                    // `.0` writes the whole part too, unless it is nothing.
                    if wholes.is_empty() {
                        text.push_str(whole);
                    }
                    text.push('.');
                }
                Token::Exponent(plus) => {
                    text.push('E');
                    if power < 0 {
                        text.push('-');
                    } else if *plus {
                        text.push('+');
                    }
                }
                Token::Percent => text.push('%'),
                Token::Text(words) => text.push_str(words),
                Token::General => text.push_str(&general(value.abs())),
                _ => {}
            }
        }
        text
    }

    fn fraction(&self, value: f64) -> String {
        let Some(slash) = self.tokens.iter().position(|token| *token == Token::Slash) else {
            return general(value);
        };
        let digits = |tokens: &[Token]| {
            tokens
                .iter()
                .filter(|token| matches!(token, Token::Digit(_)))
                .count()
        };
        // The numerator is the last run of digits before the slash.
        let start = self.tokens[..slash]
            .iter()
            .rposition(|token| !matches!(token, Token::Digit(_)))
            .map_or(0, |at| at + 1);
        let has_whole = digits(&self.tokens[..start]) > 0;
        let fixed: String = self.tokens[slash + 1..]
            .iter()
            .map_while(|token| match token {
                Token::Text(text) if text.bytes().all(|byte| byte.is_ascii_digit()) => {
                    Some(text.as_str())
                }
                Token::Digit('0') => Some("0"),
                _ => None,
            })
            .collect();
        let amount = value.abs();
        let whole = if has_whole { amount.floor() } else { 0. };
        let rest = amount - whole;
        let (mut over, mut under) = match fixed.parse::<u64>() {
            Ok(under) if under > 0 => ((rest * under as f64).round() as u64, under),
            _ => {
                let most = 10u64.pow(digits(&self.tokens[slash + 1..]).clamp(1, 4) as u32) - 1;
                closest(rest, most)
            }
        };
        let mut whole = whole;
        if has_whole && over == under {
            whole += 1.;
            (over, under) = (0, 1);
        }
        let mut text = String::new();
        if value < 0. {
            text.push('-');
        }
        if has_whole && (whole > 0. || over == 0) {
            let _ = write!(text, "{whole}");
            if over > 0 {
                text.push(' ');
            }
        }
        if over > 0 || !has_whole {
            let _ = write!(text, "{over}/{under}");
        }
        text
    }

    fn date(&self, value: f64, is_1904: bool) -> Option<String> {
        if value < 0. {
            return None;
        }
        let part_digits = self
            .tokens
            .iter()
            .map(|token| match token {
                Token::Part(digits) => (*digits).min(3),
                _ => 0,
            })
            .max()
            .unwrap_or(0);
        // Counted in the smallest part shown, so that nothing reads 60.
        let unit = 10f64.powi(part_digits as i32);
        let ticks = (value * 86_400. * unit).round() / unit;
        let days = (ticks / 86_400.).floor();
        let seconds = ticks - days * 86_400.;
        let (year, month, day, weekday) = calendar(days as i64, is_1904)?;
        let whole = seconds.floor() as u64;
        let (hour, minute, second) = (whole / 3600, whole / 60 % 60, whole % 60);
        let halves = self
            .tokens
            .iter()
            .any(|token| matches!(token, Token::HalfDay(_)));

        let mut text = String::new();
        for token in &self.tokens {
            match token {
                Token::Date('y', 1 | 2) => {
                    let _ = write!(text, "{:02}", year % 100);
                }
                Token::Date('y', _) => {
                    let _ = write!(text, "{year:04}");
                }
                Token::Date('m', count) => match count {
                    1 => _ = write!(text, "{month}"),
                    2 => _ = write!(text, "{month:02}"),
                    3 => text.push_str(&MONTHS[month - 1][..3]),
                    5 => text.push_str(&MONTHS[month - 1][..1]),
                    _ => text.push_str(MONTHS[month - 1]),
                },
                Token::Date('d', count) => match count {
                    1 => _ = write!(text, "{day}"),
                    2 => _ = write!(text, "{day:02}"),
                    3 => text.push_str(&DAYS[weekday][..3]),
                    _ => text.push_str(DAYS[weekday]),
                },
                Token::Date(unit, count) => {
                    let number = match unit {
                        'h' if halves => (hour + 11) % 12 + 1,
                        'h' => hour,
                        'n' => minute,
                        _ => second,
                    };
                    let _ = if *count == 1 {
                        write!(text, "{number}")
                    } else {
                        write!(text, "{number:02}")
                    };
                }
                Token::Elapsed(unit, count) => {
                    let all = days as u64 * 86_400 + whole;
                    let number = match unit {
                        'h' => all / 3600,
                        'm' => all / 60,
                        _ => all,
                    };
                    let _ = write!(text, "{number:0count$}");
                }
                Token::Part(digits) => {
                    let part = format!("{:.*}", part_digits, seconds.fract());
                    let part = part.trim_start_matches('0').trim_start_matches('.');
                    let _ = write!(text, ".{part:0<digits$}");
                }
                Token::HalfDay(is_long) => text.push_str(match (hour < 12, is_long) {
                    (true, true) => "AM",
                    (false, true) => "PM",
                    (true, false) => "A",
                    (false, false) => "P",
                }),
                Token::Text(words) => text.push_str(words),
                Token::Slash => text.push('/'),
                Token::Comma => text.push(','),
                Token::Point => text.push('.'),
                _ => {}
            }
        }
        Some(text)
    }
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// Year, month, day and weekday of a day counted from 1900, whose February
/// is taken to have had 29 days, or from 1904.
fn calendar(days: i64, is_1904: bool) -> Option<(i64, usize, usize, usize)> {
    // The last day of the year 9999.
    if !(0..=2_958_465).contains(&days) {
        return None;
    }
    let days = if is_1904 { days + 1462 } else { days };
    let weekday = ((days + 6) % 7) as usize;
    match days {
        0 => return Some((1900, 1, 0, weekday)),
        60 => return Some((1900, 2, 29, weekday)),
        _ => {}
    }
    // Days from the first of March of the year nothing.
    let from_march = days + 693_899 + i64::from(days < 60);
    let era = from_march.div_euclid(146_097);
    let of_era = from_march.rem_euclid(146_097);
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * of_year + 2) / 153;
    let day = of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    Some((year, month as usize, day as usize, weekday))
}

/// A number's digits before and after its point, rounded as by hand: what is
/// written as a half goes up.
fn round(value: f64, places: usize) -> (String, String) {
    let places = places.min(30);
    // No more digits than a spreadsheet keeps.
    let exact = format!("{value:.14e}");
    let (digits, power) = exact.split_once('e').unwrap_or((&exact, "0"));
    let power: i32 = power.parse().unwrap_or(0);
    let mut digits: Vec<u8> = digits
        .bytes()
        .filter(u8::is_ascii_digit)
        .map(|digit| digit - b'0')
        .collect();
    // So many digits stand before the point.
    let mut point = power + 1;
    if point <= 0 {
        digits.splice(0..0, std::iter::repeat_n(0, (1 - point) as usize));
        point = 1;
    }
    let mut point = point as usize;
    let end = point + places;
    while digits.len() < end + 1 {
        digits.push(0);
    }
    let goes_up = digits[end] >= 5;
    digits.truncate(end);
    if goes_up {
        let mut at = end;
        loop {
            if at == 0 {
                digits.insert(0, 1);
                point += 1;
                break;
            }
            at -= 1;
            if digits[at] == 9 {
                digits[at] = 0;
            } else {
                digits[at] += 1;
                break;
            }
        }
    }
    let text = |digits: &[u8]| {
        digits
            .iter()
            .map(|digit| char::from(b'0' + digit))
            .collect::<String>()
    };
    let whole = text(&digits[..point]);
    let whole = whole.trim_start_matches('0');
    (
        if whole.is_empty() { "0" } else { whole }.to_owned(),
        text(&digits[point..]),
    )
}

/// A close fraction with no more than `most` under the bar, found the way
/// Excel does: not always the closest.
fn closest(value: f64, most: u64) -> (u64, u64) {
    let (mut before, mut best) = ((1f64, 0f64), (value.floor(), 1f64));
    let mut rest = value - value.floor();
    while rest > 1e-9 {
        let turned = 1. / rest;
        let times = turned.floor();
        let next = (times * best.0 + before.0, times * best.1 + before.1);
        if next.1 > most as f64 {
            break;
        }
        (before, best) = (best, next);
        rest = turned - times;
    }
    (best.0 as u64, best.1 as u64)
}

/// A number with no format of its own.
pub fn general(value: f64) -> String {
    if value == 0. || !value.is_finite() {
        return "0".into();
    }
    let sign = if value < 0. { "-" } else { "" };
    let amount = value.abs();
    let power = amount.log10().floor() as i32;
    let trimmed = |whole: String, part: String| {
        let part = part.trim_end_matches('0');
        if part.is_empty() {
            whole
        } else {
            format!("{whole}.{part}")
        }
    };
    if (-9..11).contains(&power) {
        let places = if power < 0 { 9 } else { (9 - power).max(0) } as usize;
        let (whole, part) = round(amount, places);
        let shown = trimmed(whole, part);
        // A very small one is written out only if nothing of it is lost.
        let is_whole = || {
            shown
                .parse::<f64>()
                .is_ok_and(|shown| (shown - amount).abs() < amount * 1e-14)
        };
        if power >= -4 || is_whole() {
            return format!("{sign}{shown}");
        }
    }
    let (mut whole, mut part) = round(amount / 10f64.powi(power), 5);
    let mut power = power;
    if whole == "10" {
        (whole, part) = ("1".into(), String::new());
        power += 1;
    }
    let mark = if power < 0 { '-' } else { '+' };
    format!("{sign}{}E{mark}{:02}", trimmed(whole, part), power.abs())
}

#[cfg(test)]
mod tests {
    use super::{Format, general};

    /// What Excel shows for each.
    #[test]
    fn writes_numbers_as_excel_does() {
        for (code, value, shown) in [
            ("General", 0.1 + 0.2, "0.3"),
            ("General", 1_234_567_890.123, "1234567890"),
            ("General", 123_456_789_012., "1.23457E+11"),
            ("General", 0.000_012_345_67, "1.23457E-05"),
            ("0.00", 2.675, "2.68"),
            ("0.00", -0.001, "0.00"),
            (".0", 45.6, "45.6"),
            (".0", 0.6, ".6"),
            ("#,##0", 1_234_567.5, "1,234,568"),
            ("#,##0.00_);(#,##0.00)", -1234.5, "(1,234.50)"),
            ("0.0,,\"M\"", 12_345_678., "12.3M"),
            ("0%", 0.125, "13%"),
            ("0.00E+00", 12_345., "1.23E+04"),
            ("##0.0E+0", 12_345., "12.3E+3"),
            ("# ?/?", 1.5, "1 1/2"),
            ("# ??/??", 5.142_857, "5 1/7"),
            ("000-0000", 5_551_234., "555-1234"),
            ("[<1000]0;[>=1000]0.0,\"k\"", 1500., "1.5k"),
            ("0;-0;\"none\"", 0., "none"),
            ("[$€-407]#,##0.00", 9.5, "€9.50"),
            ("#.##", 0.5, ".5"),
        ] {
            assert_eq!(Format::new(code).show(value, false), shown, "{code}");
        }
        assert_eq!(general(-0.000_012_34), "-0.00001234");
    }

    #[test]
    fn writes_dates_as_excel_does() {
        for (code, value, is_1904, shown) in [
            ("m/d/yyyy", 1., false, "1/1/1900"),
            // A day there never was, which Excel has all the same.
            ("yyyy-mm-dd", 60., false, "1900-02-29"),
            ("yyyy-mm-dd", 61., false, "1900-03-01"),
            (
                "dddd, mmmm d, yyyy",
                45_000.,
                false,
                "Wednesday, March 15, 2023",
            ),
            ("yyyy-mm-dd", 43_538., true, "2023-03-15"),
            ("h:mm AM/PM", 0.5, false, "12:00 PM"),
            ("[h]:mm:ss", 1.5, false, "36:00:00"),
            ("mm:ss.0", 0.000_010_4, false, "00:00.9"),
            ("d-mmm-yy", 45_291., false, "31-Dec-23"),
            ("h:mm", 0.999_999_9, false, "0:00"),
        ] {
            let format = Format::new(code);
            assert!(format.is_date());
            assert_eq!(format.show(value, is_1904), shown, "{code}");
        }
    }
}
