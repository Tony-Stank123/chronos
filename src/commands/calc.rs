//! Inline calculator and unit converter.

pub struct Answer {
    pub value: String,
    pub detail: String,
}

pub fn fmt(v: f64) -> String {
    if !v.is_finite() {
        return "undefined".into();
    }
    if v.abs() >= 1e15 || (v != 0.0 && v.abs() < 1e-7) {
        return format!("{v:e}");
    }
    let s = format!("{v:.8}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.to_string() }
}

struct Parser<'a> {
    b: &'a [u8],
    p: usize,
    ops: u32,
    depth: u32,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.b.get(self.p) == Some(&b' ') {
            self.p += 1;
        }
    }
    fn eat(&mut self, c: u8) -> bool {
        self.ws();
        if self.b.get(self.p) == Some(&c) {
            self.p += 1;
            true
        } else {
            false
        }
    }
    fn expr(&mut self) -> Option<f64> {
        let mut v = self.term()?;
        loop {
            if self.eat(b'+') {
                v += self.term()?;
            } else if self.eat(b'-') {
                v -= self.term()?;
            } else {
                return Some(v);
            }
            self.ops += 1;
        }
    }
    fn term(&mut self) -> Option<f64> {
        let mut v = self.factor()?;
        loop {
            if self.eat(b'*') || self.eat(b'x') {
                v *= self.factor()?;
            } else if self.eat(b'/') {
                v /= self.factor()?;
            } else if self.eat(b'm') {
                if !(self.eat(b'o') && self.eat(b'd')) {
                    return None;
                }
                v %= self.factor()?;
            } else {
                return Some(v);
            }
            self.ops += 1;
        }
    }
    fn factor(&mut self) -> Option<f64> {
        let v = self.unary()?;
        if self.eat(b'^') {
            self.ops += 1;
            return Some(v.powf(self.factor()?));
        }
        Some(v)
    }
    fn unary(&mut self) -> Option<f64> {
        self.depth += 1;
        if self.depth > 40 {
            return None;
        }
        let r = if self.eat(b'-') {
            self.unary().map(|v| -v)
        } else if self.eat(b'+') {
            self.unary()
        } else {
            self.primary().map(|mut v| {
                while self.eat(b'%') {
                    v /= 100.0;
                    self.ops += 1;
                }
                if self.eat(b'!') {
                    v = (1..=(v.clamp(0.0, 170.0) as u32)).map(f64::from).product();
                    self.ops += 1;
                }
                v
            })
        };
        self.depth -= 1;
        r
    }
    fn primary(&mut self) -> Option<f64> {
        self.ws();
        if self.eat(b'(') {
            let v = self.expr()?;
            self.eat(b')');
            return Some(v);
        }
        let start = self.p;
        while self.b.get(self.p).is_some_and(u8::is_ascii_alphabetic) {
            self.p += 1;
        }
        if self.p > start {
            let name = std::str::from_utf8(&self.b[start..self.p]).ok()?;
            match name {
                "pi" => return Some(std::f64::consts::PI),
                "e" => return Some(std::f64::consts::E),
                _ => {}
            }
            let f: fn(f64) -> f64 = match name {
                "sqrt" => f64::sqrt,
                "sin" => |x| x.to_radians().sin(),
                "cos" => |x| x.to_radians().cos(),
                "tan" => |x| x.to_radians().tan(),
                "log" => f64::log10,
                "ln" => f64::ln,
                "abs" => f64::abs,
                "round" => f64::round,
                "floor" => f64::floor,
                "ceil" => f64::ceil,
                _ => return None,
            };
            self.ops += 1;
            let v = self.unary()?;
            return Some(f(v));
        }
        while self.b.get(self.p).is_some_and(|c| c.is_ascii_digit() || *c == b'.') {
            self.p += 1;
        }
        std::str::from_utf8(&self.b[start..self.p]).ok()?.parse().ok()
    }
}

pub fn eval(text: &str) -> Option<f64> {
    let mut p = Parser { b: text.as_bytes(), p: 0, ops: 0, depth: 0 };
    let v = p.expr()?;
    p.ws();
    (p.p == p.b.len() && p.ops > 0).then_some(v)
}

/// (names, dimension, factor to base unit)
const UNITS: &[(&[&str], u8, f64)] = &[
    (&["mm", "millimeter", "millimeters"], 1, 0.001),
    (&["cm", "centimeter", "centimeters"], 1, 0.01),
    (&["m", "meter", "meters", "metre", "metres"], 1, 1.0),
    (&["km", "kilometer", "kilometers", "kms"], 1, 1000.0),
    (&["in", "inch", "inches"], 1, 0.0254),
    (&["ft", "foot", "feet"], 1, 0.3048),
    (&["yd", "yard", "yards"], 1, 0.9144),
    (&["mi", "mile", "miles"], 1, 1609.344),
    (&["mg", "milligram", "milligrams"], 2, 0.000001),
    (&["g", "gram", "grams"], 2, 0.001),
    (&["kg", "kilo", "kilos", "kilogram", "kilograms"], 2, 1.0),
    (&["t", "tonne", "tonnes", "ton", "tons"], 2, 1000.0),
    (&["lb", "lbs", "pound", "pounds"], 2, 0.45359237),
    (&["oz", "ounce", "ounces"], 2, 0.028349523),
    (&["b", "byte", "bytes"], 3, 1.0),
    (&["kb"], 3, 1024.0),
    (&["mb"], 3, 1048576.0),
    (&["gb"], 3, 1073741824.0),
    (&["tb"], 3, 1099511627776.0),
    (&["sec", "secs", "second", "seconds", "s"], 4, 1.0),
    (&["min", "mins", "minute", "minutes"], 4, 60.0),
    (&["h", "hr", "hrs", "hour", "hours"], 4, 3600.0),
    (&["day", "days"], 4, 86400.0),
    (&["week", "weeks"], 4, 604800.0),
    (&["year", "years"], 4, 31557600.0),
    (&["ml", "milliliter", "milliliters"], 5, 0.001),
    (&["l", "liter", "liters", "litre", "litres"], 5, 1.0),
    (&["gal", "gallon", "gallons"], 5, 3.785411784),
    (&["cup", "cups"], 5, 0.2365882365),
    (&["kmh", "kph", "km/h"], 6, 0.2777777778),
    (&["mph"], 6, 0.44704),
    (&["c", "celsius", "°c"], 7, 0.0),
    (&["f", "fahrenheit", "°f"], 7, 1.0),
    (&["k", "kelvin"], 7, 2.0),
];

fn unit(name: &str) -> Option<(u8, f64, &'static str)> {
    UNITS.iter().find(|u| u.0.contains(&name)).map(|u| (u.1, u.2, u.0[0]))
}

fn convert(low: &str) -> Option<Answer> {
    let (from, to) = [" to ", " in ", " into ", " as "].iter().find_map(|s| low.rsplit_once(s))?;
    let to = unit(to.trim())?;
    let from = from.trim();
    let split = from.rfind(|c: char| c.is_ascii_digit() || c == ')' || c == ' ')?;
    let (num, name) = from.split_at(split + 1);
    let src = unit(name.trim())?;
    if src.0 != to.0 {
        return None;
    }
    let num = num.trim().replace(',', "");
    let v = num.parse::<f64>().ok().or_else(|| eval(&num))?;
    let out = if src.0 == 7 {
        let c = match src.1 as u8 {
            0 => v,
            1 => (v - 32.0) * 5.0 / 9.0,
            _ => v - 273.15,
        };
        match to.1 as u8 {
            0 => c,
            1 => c * 9.0 / 5.0 + 32.0,
            _ => c + 273.15,
        }
    } else {
        v * src.1 / to.1
    };
    let rounded = (out * 1e6).round() / 1e6;
    Some(Answer { value: format!("{} {}", fmt(rounded), to.2), detail: format!("{} {} =", fmt(v), src.2) })
}

pub fn answer(input: &str) -> Option<Answer> {
    let low = input.trim().to_ascii_lowercase();
    let low = low.strip_prefix('=').unwrap_or(&low).trim();
    let low = low.strip_prefix("what is ").or_else(|| low.strip_prefix("calculate ")).unwrap_or(low);
    let low = low.trim_end_matches(['=', '?']).trim();
    if !low.chars().any(|c| c.is_ascii_digit()) && !low.contains("pi") {
        return None;
    }
    if let Some((p, of)) = low.split_once("% of ") {
        let (p, of) = (p.trim().parse::<f64>().ok()?, of.trim().replace(',', ""));
        let of = of.parse::<f64>().ok().or_else(|| eval(&of))?;
        return Some(Answer { value: fmt(p / 100.0 * of), detail: format!("{p}% of {} =", fmt(of)) });
    }
    if let Some(a) = convert(low) {
        return Some(a);
    }
    // file names such as "2024-report" are not sums
    let expr = low.replace(',', "").replace('×', "*").replace('÷', "/");
    let v = eval(&expr)?;
    Some(Answer { value: fmt(v), detail: format!("{low} =") })
}
