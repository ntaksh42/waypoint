//! 入力が数式のときの計算 (FR-9.32)。
//!
//! 打鍵ごとに呼ぶが、数式でない入力は最初の文字種の確認で弾く。

use super::{Action, Entry};

/// 括弧の入れ子でスタックを使い切らないための入力長の上限。
const MAX_LEN: usize = 256;

/// 入力全体が数式なら、結果をコピーする候補を返す。
pub fn calc_entry(query: &str) -> Option<Entry> {
    let result = evaluate(query)?;
    Some(Entry {
        azure: None,
        name: result.clone(),
        breadcrumb: format!("{} =", query.trim()),
        path: result,
        action: Action::CopyResult,
        branch: None,
    })
}

/// 数値 2 つ以上と二項演算子 1 つ以上を含む数式を計算する。
/// 数式でない・計算できない (0 除算など) 場合は `None`。
pub fn evaluate(input: &str) -> Option<String> {
    let allowed =
        |c: char| c.is_ascii_digit() || c.is_ascii_whitespace() || "+-*/%^().".contains(c);
    if input.len() > MAX_LEN || !input.chars().all(allowed) {
        return None;
    }
    let mut parser = Parser {
        rest: input.as_bytes(),
        numbers: 0,
        operators: 0,
    };
    let value = parser.sum()?;
    if parser.peek().is_some() || parser.numbers < 2 || parser.operators == 0 {
        return None;
    }
    format_value(value)
}

/// 2 進小数の誤差 (`0.1+0.2`) を出さないよう丸める。
/// 2^53 以下の正確な整数は 15 桁丸めで壊さないようそのまま出し、
/// 極端に大きい / 小さい値は指数表記にする。
fn format_value(value: f64) -> Option<String> {
    if !value.is_finite() {
        return None;
    }
    if value == 0.0 {
        // -0 は 0 と出す
        return Some("0".to_string());
    }
    let abs = value.abs();
    // 2^53 (9_007_199_254_740_992) 以下の整数は IEEE 754 で正確に表現できる
    if value.fract() == 0.0 && abs <= 9_007_199_254_740_992.0 {
        return Some(format!("{}", value as i64));
    }
    let rounded: f64 = format!("{value:.14e}").parse().ok()?;
    if !rounded.is_finite() {
        // 最大値付近では丸めが表現範囲を超えるので、元の値を指数表記で返す
        return Some(format!("{value:e}"));
    }
    if rounded == 0.0 {
        return Some("0".to_string());
    }
    if !(1e-6..1e15).contains(&rounded.abs()) {
        return Some(format!("{rounded:e}"));
    }
    Some(rounded.to_string())
}

struct Parser<'a> {
    rest: &'a [u8],
    numbers: usize,
    operators: usize,
}

impl Parser<'_> {
    fn peek(&mut self) -> Option<u8> {
        self.rest = self.rest.trim_ascii_start();
        self.rest.first().copied()
    }

    fn take(&mut self, expected: &[u8]) -> Option<u8> {
        let next = self.peek().filter(|c| expected.contains(c))?;
        self.rest = &self.rest[1..];
        Some(next)
    }

    fn sum(&mut self) -> Option<f64> {
        let mut value = self.product()?;
        while let Some(operator) = self.take(b"+-") {
            self.operators += 1;
            let right = self.product()?;
            value = if operator == b'+' {
                value + right
            } else {
                value - right
            };
        }
        value.is_finite().then_some(value)
    }

    fn product(&mut self) -> Option<f64> {
        let mut value = self.signed()?;
        while let Some(operator) = self.take(b"*/%") {
            self.operators += 1;
            let right = self.signed()?;
            if operator != b'*' && right == 0.0 {
                return None;
            }
            value = match operator {
                b'*' => value * right,
                b'/' => value / right,
                _ => value % right,
            };
        }
        value.is_finite().then_some(value)
    }

    /// 単項の符号は `^` より弱い (`-2^2` は -4)。
    fn signed(&mut self) -> Option<f64> {
        match self.take(b"+-") {
            Some(b'-') => Some(-self.signed()?),
            Some(_) => self.signed(),
            None => self.power(),
        }
    }

    /// `^` は右結合 (`2^3^2` は 512)。
    fn power(&mut self) -> Option<f64> {
        let base = self.primary()?;
        if self.take(b"^").is_none() {
            return Some(base);
        }
        self.operators += 1;
        let value = base.powf(self.signed()?);
        value.is_finite().then_some(value)
    }

    fn primary(&mut self) -> Option<f64> {
        if self.take(b"(").is_some() {
            let value = self.sum()?;
            self.take(b")")?;
            return Some(value);
        }
        self.peek()?;
        let length = self
            .rest
            .iter()
            .take_while(|c| c.is_ascii_digit() || **c == b'.')
            .count();
        let (number, rest) = self.rest.split_at(length);
        let value = std::str::from_utf8(number).ok()?.parse().ok()?;
        self.rest = rest;
        self.numbers += 1;
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_with_precedence_and_associativity() {
        for (input, expected) in [
            ("1+2*3", "7"),
            ("(1 + 2) * 3", "9"),
            ("2^3^2", "512"),
            ("-2^2+0", "-4"),
            ("2^-1", "0.5"),
            ("7 % 4", "3"),
            ("0.1+0.2", "0.3"),
            ("10/4", "2.5"),
            ("1-1", "0"),
            ("-3*-2", "6"),
        ] {
            assert_eq!(evaluate(input).as_deref(), Some(expected), "{input}");
        }
    }

    #[test]
    fn ignores_inputs_that_are_not_calculations() {
        for input in [
            "", "12", "-3", "(4)", "1.2.3", "1+", "(1+2", "1 2", "1+2)", "a+1", "??1+1", "c:",
        ] {
            assert_eq!(evaluate(input), None, "{input}");
        }
    }

    #[test]
    fn ignores_results_that_cannot_be_computed() {
        for input in [
            "1/0",
            "5%0",
            "10^1000",
            "(0-8)^0.5",
            "((0-8)^0.5)^0",
            "1/(10^1000)",
            "1/(10^308*10)",
            "(10^308+10^308)^0",
        ] {
            assert_eq!(evaluate(input), None, "{input}");
        }
        assert_eq!(evaluate(&"(".repeat(10_000)), None);
    }

    #[test]
    fn preserves_exact_integers_up_to_two_to_the_fifty_third() {
        assert_eq!(evaluate("2^53-1").as_deref(), Some("9007199254740991"));
        assert_eq!(
            evaluate("1000000000000001+1").as_deref(),
            Some("1000000000000002")
        );
        assert_eq!(evaluate("2^53+0").as_deref(), Some("9007199254740992"));
        assert_eq!(evaluate("0-2^53+1").as_deref(), Some("-9007199254740991"));
    }

    #[test]
    fn formats_extreme_magnitudes_in_scientific_notation() {
        assert_eq!(evaluate("10^308+0").as_deref(), Some("1e308"));
        assert_eq!(evaluate("10^16+0").as_deref(), Some("1e16"));
        assert_eq!(evaluate("1/10000000").as_deref(), Some("1e-7"));
        assert_eq!(evaluate("1/1000000").as_deref(), Some("0.000001"));
    }

    #[test]
    fn rounding_a_finite_result_at_the_limit_does_not_show_infinity() {
        let result = evaluate("1.7976931348623157*10^308").unwrap();
        assert_eq!(result.parse::<f64>().unwrap(), f64::MAX);
    }
}
