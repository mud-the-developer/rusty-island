//! The launcher's calculator (W4): `= expr` or a bare arithmetic expression.

/// Why an expression has no value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalcError {
    /// Not arithmetic (a word, "7z"): the launcher shows no calculator row.
    NotAnExpression,
    DivideByZero,
    Overflow,
}

/// The value of `expr` (`+ - * / % ^`, parentheses, unary minus, decimals).
pub fn eval(expr: &str) -> Result<f64, CalcError> {
    let _ = expr;
    todo!("contract stub (W4)")
}
