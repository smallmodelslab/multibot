//! Fractional indices: places between any two others, as Excalidraw orders
//! its elements. They sort as text.

const DIGITS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

fn digit(c: u8) -> Option<usize> {
    DIGITS.iter().position(|digit| *digit == c)
}

/// How long an index's whole part is, which its first letter tells.
fn whole_length(head: u8) -> Option<usize> {
    match head {
        b'a'..=b'z' => Some(usize::from(head - b'a') + 2),
        b'A'..=b'Z' => Some(usize::from(b'Z' - head) + 2),
        _ => None,
    }
}

/// An index's whole part and its fraction, if it is one.
fn split(index: &str) -> Option<(&str, &str)> {
    let whole = whole_length(*index.as_bytes().first()?)?;
    let valid = index.bytes().all(|c| digit(c).is_some())
        && index.len() >= whole
        && !(index.len() > whole && index.ends_with('0'))
        && !(index.starts_with('A') && index[1..].bytes().all(|c| c == b'0'));
    valid.then(|| index.split_at(whole))
}

/// A fraction between two others; without the second, below one.
fn midpoint(a: &str, b: Option<&str>) -> String {
    if let Some(b) = b {
        let at = |text: &str, at: usize| text.as_bytes().get(at).copied();
        let same = (0..b.len())
            .take_while(|n| at(a, *n).unwrap_or(b'0') == b.as_bytes()[*n])
            .count();
        if same > 0 {
            let rest = midpoint(a.get(same..).unwrap_or(""), Some(&b[same..]));
            return format!("{}{rest}", &b[..same]);
        }
    }
    let first = |text: &str| text.bytes().next().and_then(digit);
    let low = first(a).unwrap_or(0);
    let high = b.and_then(first).unwrap_or(DIGITS.len());
    if high - low > 1 {
        return char::from(DIGITS[(low + high).div_ceil(2)]).to_string();
    }
    match b {
        Some(b) if b.len() > 1 => b[..1].to_owned(),
        _ => format!(
            "{}{}",
            char::from(DIGITS[low]),
            midpoint(a.get(1..).unwrap_or(""), None)
        ),
    }
}

/// The next whole index up or down, or none past the last.
fn step(whole: &str, up: bool) -> Option<String> {
    let mut all = whole.as_bytes().to_vec();
    let last = if up { DIGITS[61] } else { DIGITS[0] };
    let first = if up { DIGITS[0] } else { DIGITS[61] };
    for at in (1..all.len()).rev() {
        if all[at] == last {
            all[at] = first;
        } else {
            let value = digit(all[at])?;
            all[at] = DIGITS[if up { value + 1 } else { value - 1 }];
            return String::from_utf8(all).ok();
        }
    }
    let head = match (all[0], up) {
        (b'Z', true) => return Some("a0".into()),
        (b'a', false) => return Some("Zz".into()),
        (b'z', true) | (b'A', false) => return None,
        (head, true) => head + 1,
        (head, false) => head - 1,
    };
    let length = whole_length(head)?;
    all.resize(length, first);
    all[0] = head;
    String::from_utf8(all).ok()
}

/// An index between two others, or past one without the other.
fn between(a: Option<&str>, b: Option<&str>) -> Option<String> {
    let a = match a {
        Some(a) => Some(split(a)?),
        None => None,
    };
    let b = match b {
        Some(b) => Some((b, split(b)?)),
        None => None,
    };
    match (a, b) {
        (None, None) => Some("a0".into()),
        (None, Some((b, (whole, fraction)))) => {
            if whole.starts_with('A') && whole[1..].bytes().all(|c| c == b'0') {
                Some(format!("{whole}{}", midpoint("", Some(fraction))))
            } else if whole < b {
                Some(whole.into())
            } else {
                step(whole, false)
            }
        }
        (Some((whole, fraction)), None) => Some(
            step(whole, true).unwrap_or_else(|| format!("{whole}{}", midpoint(fraction, None))),
        ),
        (Some((a_whole, a_fraction)), Some((b, (b_whole, b_fraction)))) => {
            if a_whole == b_whole {
                return (a_fraction < b_fraction)
                    .then(|| format!("{a_whole}{}", midpoint(a_fraction, Some(b_fraction))));
            }
            let next = step(a_whole, true)?;
            Some(if next.as_str() < b {
                next
            } else {
                format!("{a_whole}{}", midpoint(a_fraction, None))
            })
        }
    }
}

/// Several indices in order between two others. A bound that is no index is
/// taken as absent.
pub fn many_between(a: Option<&str>, b: Option<&str>, count: usize) -> Vec<String> {
    let a = a.filter(|a| split(a).is_some());
    let b = b.filter(|b| split(b).is_some() && a.is_none_or(|a| a < *b));
    let mut out = Vec::with_capacity(count);
    fill(a, b, count, &mut out);
    out
}

fn fill(a: Option<&str>, b: Option<&str>, count: usize, out: &mut Vec<String>) {
    if count == 0 {
        return;
    }
    let Some(middle) = between(a, b) else { return };
    match (a, b) {
        (_, None) => {
            let mut last = middle;
            for _ in 1..count {
                let next = between(Some(&last), None);
                out.push(last);
                let Some(next) = next else { return };
                last = next;
            }
            out.push(last);
        }
        (None, Some(_)) => {
            let from = out.len();
            let mut last = middle;
            for _ in 1..count {
                let next = between(None, Some(&last));
                out.push(last);
                let Some(next) = next else { return };
                last = next;
            }
            out.push(last);
            out[from..].reverse();
        }
        (Some(_), Some(_)) => {
            let before = count / 2;
            fill(a, Some(&middle), before, out);
            out.push(middle.clone());
            fill(Some(&middle), b, count - before - 1, out);
        }
    }
}

/// The new indices of those that are missing or out of order, by position.
pub fn repairs(indices: &[Option<&str>]) -> Vec<(usize, String)> {
    let known = |at: usize| indices[at].filter(|index| split(index).is_some());
    let mut repairs = Vec::new();
    let mut low: Option<&str> = None;
    let mut at = 0;
    // The next index above a bound, from a position on.
    let above = |from: usize, low: Option<&str>| {
        (from..indices.len())
            .find(|at| known(*at).is_some_and(|index| low.is_none_or(|low| low < index)))
    };
    while at < indices.len() {
        if let Some(index) = known(at)
            && low.is_none_or(|low| low < index)
            && above(at + 1, None).is_none_or(|next| known(next).is_some_and(|next| index < next))
        {
            low = Some(index);
            at += 1;
            continue;
        }
        // Everything up to the next that can stay goes between.
        let from = at;
        at += 1;
        let next = loop {
            match above(at, low) {
                None => break indices.len(),
                Some(next) => {
                    let index = known(next);
                    let after = above(next + 1, None).and_then(known);
                    if after.is_none_or(|after| index < Some(after)) {
                        break next;
                    }
                    at = next + 1;
                }
            }
        };
        let high = indices.get(next).copied().flatten();
        let made = many_between(low, high, next - from);
        repairs.extend((from..next).zip(made));
        at = next;
    }
    repairs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indices_are_the_ones_excalidraw_makes() {
        // From the fractional-indexing package's own tests.
        for (a, b, middle) in [
            (None, None, "a0"),
            (None, Some("a0"), "Zz"),
            (Some("a0"), None, "a1"),
            (Some("a0"), Some("a1"), "a0V"),
            (Some("a0V"), Some("a1"), "a0l"),
            (Some("Zz"), Some("a0"), "ZzV"),
            (Some("Zz"), Some("a1"), "a0"),
            (None, Some("Y00"), "Xzzz"),
            (Some("bzz"), None, "c000"),
            (Some("a0"), Some("a0V"), "a0G"),
            (Some("a0"), Some("a0G"), "a08"),
            (Some("b125"), Some("b129"), "b127"),
            (Some("a0"), Some("a1V"), "a1"),
            (None, Some("a0V"), "a0"),
        ] {
            assert_eq!(between(a, b).as_deref(), Some(middle), "{a:?} {b:?}");
        }
    }

    #[test]
    fn broken_orders_are_repaired_in_place() {
        for broken in [
            vec![None, None, None],
            vec![Some("a1"), Some("a0"), Some("a2")],
            vec![Some("a1"), Some("a1"), None, Some("a1")],
            vec![Some("a5"), None, Some("a3"), Some("a4"), Some("")],
        ] {
            let mut indices: Vec<_> = broken
                .iter()
                .map(|index| index.map(str::to_owned))
                .collect();
            for (at, index) in repairs(&broken) {
                indices[at] = Some(index);
            }
            assert!(indices.iter().all(Option::is_some), "{indices:?}");
            assert!(indices.is_sorted_by(|a, b| a < b), "{indices:?}");
        }
    }
}
