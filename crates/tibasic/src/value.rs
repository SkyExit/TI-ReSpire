use std::fmt;

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, Signed, ToPrimitive, Zero};

pub(crate) type Number = BigRational;
pub(crate) type Failure = String;
pub(crate) const MAX_CELLS: usize = 4096;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Number(Number),
    Boolean(bool),
    Text(String),
    List(Vec<Value>),
    Matrix(Vec<Vec<Number>>),
    Empty,
}

impl fmt::Display for Value {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(n) => write!(out, "{n}"),
            Self::Boolean(value) => out.write_str(if *value { "true" } else { "false" }),
            Self::Text(value) => write!(out, "\"{}\"", value.replace('"', "\"\"")),
            Self::Empty => Ok(()),
            Self::List(values) => {
                out.write_str("{")?;
                separated(out, values, ", ")?;
                out.write_str("}")
            }
            Self::Matrix(rows) => {
                out.write_str("[")?;
                for row in rows {
                    out.write_str("[")?;
                    separated(out, row, ", ")?;
                    out.write_str("]")?;
                }
                out.write_str("]")
            }
        }
    }
}

fn separated<T: fmt::Display>(out: &mut fmt::Formatter<'_>, items: &[T], sep: &str) -> fmt::Result {
    for (index, item) in items.iter().enumerate() {
        if index != 0 {
            out.write_str(sep)?;
        }
        write!(out, "{item}")?;
    }
    Ok(())
}

pub(crate) fn integer(n: i64) -> Number {
    Number::from_integer(n.into())
}

pub(crate) fn checked(n: Number) -> Result<Number, Failure> {
    if n.numer().bits().max(n.denom().bits()) > 16_384 {
        return Err("Zahl überschreitet das Limit der lokalen Ausführung".into());
    }
    Ok(n)
}

pub(crate) fn number(source: &str) -> Result<Number, Failure> {
    let (mantissa, exponent) = match source.split_once(['e', 'E']) {
        Some((m, e)) => (m, e.parse::<i32>().map_err(|_| "Ungültiger Exponent")?),
        None => (source, 0),
    };
    let (whole, fractional) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if mantissa.len() > 4096 || exponent.unsigned_abs() > 4096 {
        return Err("Zahl überschreitet das Limit der lokalen Ausführung".into());
    }
    let digits = format!("{whole}{fractional}");
    let coefficient = digits.parse::<BigInt>().map_err(|_| "Ungültige Zahl")?;
    let scale = fractional.len() as i32 - exponent;
    let factor = BigInt::from(10).pow(scale.unsigned_abs());
    checked(if scale > 0 {
        Number::new(coefficient, factor)
    } else {
        Number::from_integer(coefficient * factor)
    })
}

pub(crate) fn scalar(value: Value) -> Result<Number, Failure> {
    match value {
        Value::Number(value) => Ok(value),
        _ => Err("Zahl erwartet".into()),
    }
}

pub(crate) fn truth(value: Value) -> Result<bool, Failure> {
    match value {
        Value::Boolean(value) => Ok(value),
        Value::Number(value) => Ok(!value.is_zero()),
        _ => Err("Wahrheitswert erwartet".into()),
    }
}

pub(crate) fn numeric_op(op: &str, a: &Number, b: &Number) -> Result<Number, Failure> {
    checked(match op {
        "+" => a + b,
        "-" => a - b,
        "*" => a * b,
        "/" if !b.is_zero() => a / b,
        "/" => return Err("Division durch null".into()),
        "^" => {
            let exp = if b.is_integer() {
                b.to_integer().to_i32()
            } else {
                None
            };
            if let Some(exp) = exp {
                if u64::from(exp.unsigned_abs()) * a.numer().bits().max(a.denom().bits()) > 16_384 {
                    return Err("Potenz überschreitet das Limit der lokalen Ausführung".into());
                }
                if exp < 0 && a.is_zero() {
                    return Err("Division durch null".into());
                }
                a.pow(exp)
            } else {
                approx(real(a)?.powf(real(b)?))?
            }
        }
        _ => return Err(format!("'{op}' kann lokal nicht ausgeführt werden")),
    })
}

pub(crate) fn real(n: &Number) -> Result<f64, Failure> {
    n.to_f64()
        .filter(|value| value.is_finite())
        .ok_or_else(|| "Zahl zu groß für die Näherungsrechnung".into())
}

pub(crate) fn approx(value: f64) -> Result<Number, Failure> {
    if !value.is_finite() {
        return Err("Reelles, endliches Ergebnis erwartet".into());
    }
    number(&format!("{value:.11e}"))
}

pub(crate) fn binary(op: &'static str, left: Value, right: Value) -> Result<Value, Failure> {
    use Value::*;
    match op {
        "=" => return Ok(Boolean(left == right)),
        "!=" => return Ok(Boolean(left != right)),
        "and" => return Ok(Boolean(truth(left)? & truth(right)?)),
        "or" => return Ok(Boolean(truth(left)? | truth(right)?)),
        "xor" => return Ok(Boolean(truth(left)? ^ truth(right)?)),
        _ => {}
    }
    match (left, right) {
        (Number(a), Number(b)) => match op {
            "<" => Ok(Boolean(a < b)),
            ">" => Ok(Boolean(a > b)),
            "<=" => Ok(Boolean(a <= b)),
            ">=" => Ok(Boolean(a >= b)),
            _ => numeric_op(op, &a, &b).map(Number),
        },
        (Text(a), Text(b)) if op == "&" => {
            if a.len() + b.len() > 65_536 {
                return Err("Zeichenkette ist zu lang".into());
            }
            Ok(Text(a + &b))
        }
        (List(a), List(b)) if a.len() == b.len() => a
            .into_iter()
            .zip(b)
            .map(|(a, b)| binary(op, a, b))
            .collect::<Result<_, _>>()
            .map(List),
        (List(values), n @ Number(_)) => values
            .into_iter()
            .map(|value| binary(op, value, n.clone()))
            .collect::<Result<_, _>>()
            .map(List),
        (n @ Number(_), List(values)) => values
            .into_iter()
            .map(|value| binary(op, n.clone(), value))
            .collect::<Result<_, _>>()
            .map(List),
        (Matrix(a), Matrix(b)) if op == "*" => matrix_product(&a, &b).map(Matrix),
        (Matrix(a), Matrix(b))
            if matches!(op, "+" | "-") && a.len() == b.len() && width(&a) == width(&b) =>
        {
            a.iter()
                .zip(&b)
                .map(|(a, b)| {
                    a.iter()
                        .zip(b)
                        .map(|(a, b)| numeric_op(op, a, b))
                        .collect::<Result<_, _>>()
                })
                .collect::<Result<_, _>>()
                .map(Matrix)
        }
        (Matrix(a), Number(b)) if matches!(op, "*" | "/") => scaled(a, &b, op).map(Matrix),
        (Number(b), Matrix(a)) if op == "*" => scaled(a, &b, op).map(Matrix),
        (List(_), List(_)) | (Matrix(_), Matrix(_)) => Err("Unvereinbare Dimensionen".into()),
        _ => Err(format!("Unpassende Werte für '{op}'")),
    }
}

pub(crate) fn width(matrix: &[Vec<Number>]) -> usize {
    matrix.first().map_or(0, Vec::len)
}

fn scaled(
    mut matrix: Vec<Vec<Number>>,
    scalar: &Number,
    op: &str,
) -> Result<Vec<Vec<Number>>, Failure> {
    for value in matrix.iter_mut().flatten() {
        *value = numeric_op(op, value, scalar)?;
    }
    Ok(matrix)
}

fn matrix_product(a: &[Vec<Number>], b: &[Vec<Number>]) -> Result<Vec<Vec<Number>>, Failure> {
    if width(a) != b.len()
        || a.len() * width(b) > MAX_CELLS
        || a.len() * width(b) * b.len() > 131_072
    {
        return Err("Unvereinbare oder für die Vorschau zu große Matrizen".into());
    }
    a.iter()
        .map(|row| {
            (0..width(b))
                .map(|column| {
                    row.iter()
                        .zip(b)
                        .try_fold(Number::zero(), |sum, (x, y)| checked(sum + x * &y[column]))
                })
                .collect()
        })
        .collect()
}

pub(crate) fn simult(
    a: Vec<Vec<Number>>,
    b: Vec<Vec<Number>>,
    tol: Option<Number>,
) -> Result<Value, Failure> {
    let n = a.len();
    let rhs = width(&b);
    if n == 0 || n > 24 || width(&a) != n || b.len() != n || rhs == 0 || rhs > 24 {
        return Err(
            "simult erwartet eine quadratische Matrix und passende rechte Seiten (bis 24 Zeilen)"
                .into(),
        );
    }
    let tolerance = tol.unwrap_or_else(Number::zero);
    if tolerance.is_negative() {
        return Err("Die Toleranz muss positiv sein".into());
    }
    let mut system: Vec<Vec<Number>> = a
        .into_iter()
        .zip(b)
        .map(|(mut left, right)| {
            left.extend(right);
            left
        })
        .collect();

    for column in 0..n {
        let pivot_row = (column..n)
            .max_by(|&a, &b| system[a][column].abs().cmp(&system[b][column].abs()))
            .filter(|&row| system[row][column].abs() > tolerance)
            .ok_or("Singuläre Matrix")?;
        system.swap(column, pivot_row);
        let divisor = system[column][column].clone();
        for cell in &mut system[column][column..] {
            *cell = checked(&*cell / &divisor)?;
        }
        let pivot = system[column].clone();
        for (index, row) in system.iter_mut().enumerate() {
            if index != column && !row[column].is_zero() {
                let factor = row[column].clone();
                for (cell, coefficient) in row[column..].iter_mut().zip(&pivot[column..]) {
                    *cell = checked(&*cell - &factor * coefficient)?;
                }
            }
        }
    }
    Ok(Value::Matrix(
        system
            .into_iter()
            .map(|row| row.into_iter().skip(n).collect())
            .collect(),
    ))
}

pub(crate) fn square_root(n: Number) -> Result<Number, Failure> {
    if n.is_negative() {
        return Err("Wurzel aus einer negativen Zahl".into());
    }
    let numerator = n.numer().sqrt();
    let denominator = n.denom().sqrt();
    if &numerator * &numerator == *n.numer() && &denominator * &denominator == *n.denom() {
        return Ok(Number::new(numerator, denominator));
    }
    approx(real(&n)?.sqrt())
}

pub(crate) fn factorial(n: Number) -> Result<Number, Failure> {
    let n = n
        .is_integer()
        .then(|| n.to_integer().to_u32())
        .flatten()
        .filter(|&n| n <= 1024)
        .ok_or("Fakultät erwartet eine ganze Zahl zwischen 0 und 1024")?;
    checked(Number::from_integer(
        (1..=n).fold(BigInt::one(), |acc, x| acc * x),
    ))
}

pub(crate) fn index(value: Value, indices: Vec<Value>) -> Result<Value, Failure> {
    let indices: Vec<usize> = indices
        .into_iter()
        .map(|value| {
            let n = scalar(value)?;
            n.is_integer()
                .then(|| n.to_integer().to_usize())
                .flatten()
                .and_then(|i| i.checked_sub(1))
                .ok_or_else(|| "Index muss eine positive ganze Zahl sein".into())
        })
        .collect::<Result<_, Failure>>()?;
    let value = match (value, indices.as_slice()) {
        (Value::List(items), [i]) => items.get(*i).cloned(),
        (Value::Matrix(rows), [i]) => rows
            .get(*i)
            .map(|row| Value::List(row.iter().cloned().map(Value::Number).collect())),
        (Value::Matrix(rows), [i, j]) => rows
            .get(*i)
            .and_then(|row| row.get(*j))
            .cloned()
            .map(Value::Number),
        _ => None,
    };
    value.ok_or_else(|| "Index außerhalb der Liste oder Matrix".into())
}
