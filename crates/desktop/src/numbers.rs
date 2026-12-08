use ti_library::{NumberDisplay, NumberNotation};

pub fn expression(source: &str, display: NumberDisplay) -> String {
    ti_basic::map_decimal_literals(source, |number| approximate(number, display))
}

pub fn approximate(source: &str, display: NumberDisplay) -> String {
    let value = source.parse::<f64>().or_else(|_| {
        source
            .replace(',', ".")
            .replace('−', "-")
            .replace("@E", "e")
            .replace('\u{f000}', "e")
            .parse()
    });
    let Ok(value) = value else {
        return source.to_owned();
    };
    if !value.is_finite() {
        return source.to_owned();
    }
    let decimals = display.normalized().decimals.map(usize::from);
    let scientific = value != 0.0 && !(1e-4..1e12).contains(&value.abs());
    let formatted = match display.notation {
        NumberNotation::Auto if scientific => scientific_notation(value, decimals),
        NumberNotation::Auto | NumberNotation::Decimal => fixed(value, decimals),
        NumberNotation::Scientific => scientific_notation(value, decimals),
        NumberNotation::Engineering => engineering(value, decimals),
    };
    if display.decimal_comma {
        formatted.replace('.', ",")
    } else {
        formatted
    }
}

pub fn request_result(solved: &str, insert: Option<&str>, display: NumberDisplay) -> String {
    if !solved.contains('E') {
        return approximate(solved, display);
    }
    // Older history rounded the displayed result before saving it. The insert value
    // can still contain additional digits or the original exact fraction.
    let precise = insert.and_then(|stored| {
        if let Some((numerator, denominator)) = stored
            .strip_prefix('(')
            .and_then(|inner| inner.strip_suffix(')'))
            .and_then(|fraction| fraction.split_once('/'))
        {
            let numerator = numerator.parse::<f64>().ok()?;
            let denominator = denominator.parse::<f64>().ok()?;
            let quotient = numerator / denominator;
            if denominator.is_finite() && quotient.is_finite() {
                return Some(quotient.to_string());
            }
        }
        stored
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
            .map(|_| stored.to_owned())
    });
    approximate(precise.as_deref().unwrap_or(solved), display)
}

fn fixed(value: f64, decimals: Option<usize>) -> String {
    match decimals {
        Some(places) => format!("{value:.places$}"),
        None => value.to_string(),
    }
}

fn scientific_notation(value: f64, decimals: Option<usize>) -> String {
    match decimals {
        Some(places) => format!("{value:.places$E}"),
        None => format!("{value:E}"),
    }
}

fn engineering(value: f64, decimals: Option<usize>) -> String {
    let mut scientific = format!("{:E}", value.abs());
    if let Some(places) = decimals {
        let (_, exponent) = split_exponent(&scientific);
        let precision = places + exponent.rem_euclid(3) as usize;
        scientific = format!("{:.precision$E}", value.abs());
    }
    // Move the decimal point after rounding in scientific notation, including
    // when the rounding crosses into the next exponent group.
    let (mantissa, exponent) = split_exponent(&scientific);
    let shift = exponent.rem_euclid(3);
    let point = 1 + shift as usize;
    let mut digits = mantissa.replace('.', "");
    let length = decimals.map_or(digits.len().max(point), |places| point + places);
    digits.truncate(length);
    while digits.len() < length {
        digits.push('0');
    }
    if length > point {
        digits.insert(point, '.');
    }
    if value.is_sign_negative() {
        digits.insert(0, '-');
    }
    format!("{digits}E{}", exponent - shift)
}

fn split_exponent(scientific: &str) -> (&str, i32) {
    let (mantissa, exponent) = scientific.split_once('E').expect("scientific notation");
    (mantissa, exponent.parse().expect("finite exponent"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_nested_approximate_numbers_without_touching_exact_math_or_text() {
        let display = NumberDisplay {
            decimals: Some(2),
            decimal_comma: true,
            ..NumberDisplay::default()
        };
        assert_eq!(
            expression(r#"[[1.23456, 1/3][x2 + 1.5e0, "3.1415"]]"#, display),
            r#"[[1,23, 1/3][x2 + 1,50, "3.1415"]]"#
        );
        assert_eq!(
            expression("x=0.7390851332151607 or x=-2.345e0", display),
            "x=0,74 or x=-2,35"
        );
        assert_eq!(expression("1e-40", NumberDisplay::default()), "1E-40");
    }

    #[test]
    fn respects_precision_and_exponent_boundaries() {
        let mut display = NumberDisplay {
            decimals: Some(2),
            notation: NumberNotation::Engineering,
            decimal_comma: false,
        };
        assert_eq!(approximate("999.999", display), "1.00E3");
        assert_eq!(approximate("-0.000123456", display), "-123.46E-6");
        assert_eq!(approximate("5e-324", display), "4.94E-324");
        assert_eq!(approximate("9.9999", display), "10.00E0");
        display.notation = NumberNotation::Scientific;
        assert_eq!(approximate("1234.5", display), "1.23E3");
        display.notation = NumberNotation::Decimal;
        assert_eq!(approximate("1.2345E-5", display), "0.00");
        display.decimals = Some(0);
        assert_eq!(approximate("4.9", display), "5");
    }

    #[test]
    fn recovers_precision_from_legacy_request_insert_values() {
        let display = NumberDisplay {
            decimals: Some(8),
            ..NumberDisplay::default()
        };
        assert_eq!(
            request_result("1.4286E-1", Some("(1/7)"), display),
            "0.14285714"
        );
        assert_eq!(
            request_result("1.4142E0", Some("1.41421356237"), display),
            "1.41421356"
        );
    }
}
