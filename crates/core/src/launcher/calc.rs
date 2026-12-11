//! The launcher's calculator (W4): `= expr` or a bare arithmetic expression.
//!
//! Grammar (lowest binding first): `+ -`, then `* / %`, then unary minus, then `^` (right-associative, so
//! `-2^2` is −4 and `2^3^2` is 512), then numbers (`12`, `0.5`, `.5`) and parentheses. `×` and `÷` count as `*` and
//! `/`. Anything else, a word or a number followed by letters ("7z"), is not an expression.

/// Why an expression has no value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalcError {
    /// Not arithmetic (a word, "7z"): the launcher shows no calculator row.
    NotAnExpression,
    DivideByZero,
    /// The value is too large for a float.
    Overflow,
    /// No real value (`(-8)^0.5`).
    Undefined,
}

/// How deep parentheses and unary minus may nest: a long query must not exhaust the stack.
const DEPTH: usize = 64;

/// The value of `expr` (`+ - * / % ^`, parentheses, unary minus, decimals).
pub fn eval(expr: &str) -> Result<f64, CalcError> {
    let mut p = Parser { s: expr.as_bytes(), i: 0, depth: 0 };
    let v = p.sum()?;
    p.blank();
    if p.i != p.s.len() {
        return Err(CalcError::NotAnExpression);
    }
    finite(v)
}

/// Whether `query` reads as a calculation for the launcher: `= expr`, or a bare expression with an operator
/// (a bare number such as "42" or "-3" is not a calculation).
#[must_use]
pub fn wanted(query: &str) -> Option<&str> {
    let q = query.trim();
    if let Some(rest) = q.strip_prefix('=') {
        return Some(rest.trim());
    }
    let ops = q.char_indices().any(|(i, c)| matches!(c, '+' | '*' | '/' | '%' | '^' | '(' | '×' | '÷') || (c == '-' && i > 0));
    (ops && q.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '(' | '-' | '.'))).then_some(q)
}

/// A result as people write it: whole numbers without a fraction, others to 10 significant digits without trailing
/// zeros, very large or small ones in exponent form.
#[must_use]
pub fn format(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    let a = v.abs();
    if v.fract() == 0.0 && a < 1e15 {
        return format!("{v:.0}");
    }
    if !(1e-6..1e15).contains(&a) {
        let s = format!("{v:.9e}");
        let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
        return format!("{}e{e}", trim_zeros(m));
    }
    let digits = (9 - a.log10().floor() as i32).clamp(0, 15) as usize;
    trim_zeros(&format!("{v:.digits$}")).to_string()
}

fn trim_zeros(s: &str) -> &str {
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { s }
}

fn finite(v: f64) -> Result<f64, CalcError> {
    if v.is_nan() {
        Err(CalcError::Undefined)
    } else if v.is_infinite() {
        Err(CalcError::Overflow)
    } else {
        Ok(v)
    }
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    depth: usize,
}

impl Parser<'_> {
    fn blank(&mut self) {
        while self.s.get(self.i).is_some_and(u8::is_ascii_whitespace) {
            self.i += 1;
        }
    }

    /// The next operator, `×` and `÷` read as `*` and `/`, without taking it.
    fn peek(&mut self) -> Option<(u8, usize)> {
        self.blank();
        let rest = &self.s[self.i..];
        match rest {
            [0xC3, 0x97, ..] => Some((b'*', 2)), // ×
            [0xC3, 0xB7, ..] => Some((b'/', 2)), // ÷
            [c, ..] => Some((*c, 1)),
            [] => None,
        }
    }

    fn sum(&mut self) -> Result<f64, CalcError> {
        let mut v = self.product()?;
        while let Some((op @ (b'+' | b'-'), n)) = self.peek() {
            self.i += n;
            let r = self.product()?;
            v = finite(if op == b'+' { v + r } else { v - r })?;
        }
        Ok(v)
    }

    fn product(&mut self) -> Result<f64, CalcError> {
        let mut v = self.unary()?;
        while let Some((op @ (b'*' | b'/' | b'%'), n)) = self.peek() {
            self.i += n;
            let r = self.unary()?;
            v = match op {
                b'*' => finite(v * r)?,
                _ if r == 0.0 => return Err(CalcError::DivideByZero),
                b'/' => finite(v / r)?,
                _ => v % r,
            };
        }
        Ok(v)
    }

    fn unary(&mut self) -> Result<f64, CalcError> {
        match self.peek() {
            Some((b'-', n)) => {
                self.nest()?;
                self.i += n;
                let v = -self.unary()?;
                self.depth -= 1;
                Ok(v)
            }
            Some((b'+', n)) => {
                self.nest()?;
                self.i += n;
                let v = self.unary()?;
                self.depth -= 1;
                Ok(v)
            }
            _ => self.power(),
        }
    }

    fn power(&mut self) -> Result<f64, CalcError> {
        let base = self.atom()?;
        if let Some((b'^', n)) = self.peek() {
            self.nest()?;
            self.i += n;
            // right-associative, and the exponent may carry its own sign: 2^-1
            let exp = self.unary()?;
            self.depth -= 1;
            return finite(base.powf(exp));
        }
        Ok(base)
    }

    fn atom(&mut self) -> Result<f64, CalcError> {
        match self.peek() {
            Some((b'(', _)) => {
                self.nest()?;
                self.i += 1;
                let v = self.sum()?;
                if self.peek() != Some((b')', 1)) {
                    return Err(CalcError::NotAnExpression);
                }
                self.i += 1;
                self.depth -= 1;
                Ok(v)
            }
            Some((c, _)) if c.is_ascii_digit() || c == b'.' => self.number(),
            _ => Err(CalcError::NotAnExpression),
        }
    }

    fn number(&mut self) -> Result<f64, CalcError> {
        let start = self.i;
        let mut dot = false;
        while let Some(&c) = self.s.get(self.i) {
            match c {
                b'0'..=b'9' => {}
                b'.' if !dot => dot = true,
                _ => break,
            }
            self.i += 1;
        }
        // "7z", "2x", "1.2.3": a number runs into something that is no operator
        if self.s.get(self.i).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'.' || *c == b'_') {
            return Err(CalcError::NotAnExpression);
        }
        let text = std::str::from_utf8(&self.s[start..self.i]).map_err(|_| CalcError::NotAnExpression)?;
        if text == "." {
            return Err(CalcError::NotAnExpression);
        }
        finite(text.parse::<f64>().map_err(|_| CalcError::NotAnExpression)?)
    }

    fn nest(&mut self) -> Result<(), CalcError> {
        self.depth += 1;
        if self.depth > DEPTH { Err(CalcError::NotAnExpression) } else { Ok(()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precedence_and_associativity() {
        assert_eq!(eval("1 + 2 * 3"), Ok(7.0));
        assert_eq!(eval("(1 + 2) * 3"), Ok(9.0));
        assert_eq!(eval("2^10"), Ok(1024.0));
        assert_eq!(eval("2^3^2"), Ok(512.0), "^ is right-associative");
        assert_eq!(eval("10 - 4 - 3"), Ok(3.0), "- is left-associative");
        assert_eq!(eval("20 / 4 / 5"), Ok(1.0));
        assert_eq!(eval("7 % 4 * 2"), Ok(6.0));
        assert_eq!(eval("1.5 * .5"), Ok(0.75));
        assert_eq!(eval("6 × 7 ÷ 2"), Ok(21.0));
        assert_eq!(eval("2 ^ -1"), Ok(0.5));
    }

    #[test]
    fn unary_minus_binds_looser_than_power() {
        assert_eq!(eval("-3"), Ok(-3.0));
        assert_eq!(eval("-2^2"), Ok(-4.0));
        assert_eq!(eval("(-2)^2"), Ok(4.0));
        assert_eq!(eval("3 - -2"), Ok(5.0));
        assert_eq!(eval("--4"), Ok(4.0));
        assert_eq!(eval("-(1+2)*2"), Ok(-6.0));
    }

    #[test]
    fn division_by_zero_overflow_and_domain() {
        assert_eq!(eval("1/0"), Err(CalcError::DivideByZero));
        assert_eq!(eval("5 % (2-2)"), Err(CalcError::DivideByZero));
        assert_eq!(eval("0/0"), Err(CalcError::DivideByZero));
        assert_eq!(eval("10^400"), Err(CalcError::Overflow));
        assert_eq!(eval("9^9^9"), Err(CalcError::Overflow));
        assert_eq!(eval(&"9".repeat(400)), Err(CalcError::Overflow));
        assert_eq!(eval("1e308 * 10"), Err(CalcError::NotAnExpression), "no exponent syntax");
        assert_eq!(eval("(-8)^0.5"), Err(CalcError::Undefined));
    }

    #[test]
    fn words_are_not_expressions() {
        for q in ["7z", "2x", "firefox", "", "1.2.3", "(1+2", "1+", "1 2", "()", ".", "1+2)", "abc+1"] {
            assert_eq!(eval(q), Err(CalcError::NotAnExpression), "{q:?}");
        }
        assert_eq!(eval(&format!("{}1{}", "(".repeat(200), ")".repeat(200))), Err(CalcError::NotAnExpression), "nesting is capped");
    }

    #[test]
    fn the_launcher_asks_only_for_calculations() {
        assert_eq!(wanted("=2^10"), Some("2^10"));
        assert_eq!(wanted("= 42"), Some("42"));
        assert_eq!(wanted("1+1"), Some("1+1"));
        assert_eq!(wanted("(3)"), Some("(3)"));
        assert_eq!(wanted("-2*3"), Some("-2*3"));
        assert_eq!(wanted("42"), None, "a bare number");
        assert_eq!(wanted("-3"), None);
        assert_eq!(wanted("7z"), None);
        assert_eq!(wanted("fi"), None);
        assert_eq!(wanted("c++"), None, "words with operators");
    }

    #[test]
    fn results_read_as_people_write_them() {
        assert_eq!(format(1024.0), "1024");
        assert_eq!(format(-6.0), "-6");
        assert_eq!(format(0.1 + 0.2), "0.3");
        assert_eq!(format(1.0 / 3.0), "0.3333333333");
        assert_eq!(format(2.5), "2.5");
        assert_eq!(format(1e20), "1e20");
        assert_eq!(format(1.5e-9), "1.5e-9");
        assert_eq!(format(123_456.789), "123456.789");
    }
}
