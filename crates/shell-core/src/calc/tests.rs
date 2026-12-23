use super::date::Date;
use super::prog::{Base, Word};
use super::*;

fn run(q: &str) -> String {
    let style = Style {
        grouping: Grouping::None,
        ..Style::default()
    };
    match evaluate(q, Angle::Degrees, &style) {
        Ok(v) => v.show(&style),
        Err(e) => e.to_string(),
    }
}

#[track_caller]
fn check(cases: &[(&str, &str)]) {
    for (q, want) in cases {
        assert_eq!(run(q), *want, "{q}");
    }
}

#[test]
fn decimals_and_fractions_are_exact() {
    check(&[
        ("0.1 + 0.2", "0.3"),
        ("0.1+0.2-0.3", "0"),
        ("1 ÷ 3 × 3", "1"),
        ("1/3+1/3+1/3", "1"),
        ("1/7*7", "1"),
        ("100-99.99", "0.01"),
        ("1.1*1.1", "1.21"),
        ("0.07*100", "7"),
        ("4.35*100", "435"),
        ("9.95+0.05", "10"),
        ("2/3", "0.6666666666666667"),
        ("-2/3", "-0.6666666666666667"),
        ("10/4", "2.5"),
        ("1234567.891+0.009", "1234567.9"),
    ]);
}

#[test]
fn order_of_operations() {
    check(&[
        ("2 + 3 × 4", "14"),
        ("(2+3)*4", "20"),
        ("12*(3+1)", "48"),
        ("2^3^2", "512"),
        ("-2^2", "-4"),
        ("(-2)^2", "4"),
        ("2^-1", "0.5"),
        ("2*-3", "-6"),
        ("5--3", "8"),
        ("-(-5)", "5"),
        ("2π/π", "2"),
        ("2(3+1)", "8"),
        ("(1+1)(2+2)", "8"),
        ("3²+4²", "25"),
        ("2³", "8"),
        ("10 mod 3", "1"),
        ("-7 mod 3", "2"),
        ("7.5 mod 2", "1.5"),
        ("2*(3+4", "14"),
        ("((((1", "1"),
        ("3 x 4", "12"),
        ("8−3", "5"),
        ("7 =", "7"),
    ]);
}

#[test]
fn percent_like_phones() {
    check(&[
        ("10%", "0.1"),
        ("100+10%", "110"),
        ("100-10%", "90"),
        ("100*10%", "10"),
        ("100/10%", "1000"),
        ("100+10%+10%", "121"),
        ("200+5+10%", "225.5"),
        ("18% of 2500", "450"),
        ("18% of 2500 + 100", "550"),
        ("100+(10%)", "100.1"),
        ("100+10%*2", "100.2"),
        ("100-100%", "0"),
        ("50%%", "0.005"),
    ]);
}

#[test]
fn large_and_small() {
    check(&[
        ("12345678901234567890+1", "12345678901234567891"),
        ("2^100", "1267650600228229401496703205376"),
        ("2^110", "1.298074214633707e+33"),
        ("2^64-1", "18446744073709551615"),
        ("10^31", "10000000000000000000000000000000"),
        ("10^32", "1e+32"),
        ("1/10^12", "1e-12"),
        ("1/10^9", "0.000000001"),
        ("10^40+1-10^40", "1"),
        ("10^10000", "1e+10000"),
        ("10^10001", "Too large"),
        ("10^-10001", "0"),
        ("9^9^9^9", "Too large"),
        ("2^2^2^2^2^2", "Too large"),
        ("1.0000001^10000000", "2.718281692544966"),
        ("1^999999999999999999", "1"),
        ("(-1)^999999999999999999", "-1"),
        ("0.5^100000", "0"),
        ("2^10^100", "Too large"),
        ("0.5^10^100", "0"),
        ("1e3+1", "1001"),
        ("1.5E-3", "0.0015"),
        ("1e99999", "Too large"),
        ("2e", "5.43656365691809"),
        ("100!/99!", "100"),
        ("0!", "1"),
        ("5!", "120"),
        ("20!", "2432902008176640000"),
        ("100!", "9.332621544394415e+157"),
        ("3248!/3247!", "3248"),
        ("3249!", "Too large"),
        ("3!!", "720"),
        ("(10^100)!", "Too large"),
        ("3000!+3000!+3000!+3000!", "Too long to work out"),
    ]);
}

#[test]
fn functions_to_many_digits() {
    check(&[
        ("sqrt(16)", "4"),
        ("√2", "1.414213562373095"),
        ("√2*√2", "2"),
        ("sqrt(2)^2-2", "0"),
        ("√0.25", "0.5"),
        ("cbrt(27)", "3"),
        ("cbrt(-8)", "-2"),
        ("4^0.5", "2"),
        ("8^(1/3)", "2"),
        ("2^0.5", "1.414213562373095"),
        ("π", "3.141592653589793"),
        ("e", "2.718281828459045"),
        ("sin(30)", "0.5"),
        ("sin 30", "0.5"),
        ("cos(60)", "0.5"),
        ("tan(45)", "1"),
        ("sin(180)", "0"),
        ("cos(90)", "0"),
        ("sin(360000000000030)", "0.5"),
        ("tan(90)", "The tangent has no value there"),
        ("sin(30)²", "0.25"),
        ("asin(0.5)", "30"),
        ("acos(0.5)", "60"),
        ("atan(1)", "45"),
        ("acos(1)", "0"),
        ("asin(1)", "90"),
        ("ln(e)", "1"),
        ("ln(1)", "0"),
        ("ln(10)", "2.302585092994046"),
        ("log(1000)", "3"),
        ("log10(0.001)", "-3"),
        ("log2(1024)", "10"),
        ("exp(1)", "2.718281828459045"),
        ("exp(ln(5))", "5"),
        ("exp(-200)", "1.383896526736738e-87"),
        ("ln(10^100)", "230.2585092994046"),
        ("abs(-3)", "3"),
    ]);
}

#[test]
fn radians() {
    let s = Style::default();
    let r = |q: &str| evaluate(q, Angle::Radians, &s).map(|v| v.show(&s));
    assert_eq!(r("sin(π)").as_deref(), Ok("0"));
    assert_eq!(r("cos(π)").as_deref(), Ok("-1"));
    assert_eq!(r("sin(π/6)").as_deref(), Ok("0.5"));
    assert_eq!(r("atan(1)*4").as_deref(), Ok("3.141592653589793"));
    assert_eq!(r("sin(1)").as_deref(), Ok("0.8414709848078965"));
    assert!(r("sin(10^30)").is_err());
}

#[test]
fn clear_words_for_errors() {
    check(&[
        ("1/0", "Can't divide by zero"),
        ("5 mod 0", "Can't divide by zero"),
        ("0^-1", "Can't divide by zero"),
        ("1/(2-2)", "Can't divide by zero"),
        ("2×", "Something is missing after ×"),
        ("2+", "Something is missing after +"),
        ("5 ÷", "Something is missing after ÷"),
        ("()", "Something is missing after ("),
        ("*2", "Something is missing"),
        ("2)", "There is a ) without a ("),
        ("", "Nothing to work out"),
        ("2 apples", "\u{201c}apples\u{201d} is not understood"),
        ("2 3", "\u{201c}3\u{201d} is not understood"),
        ("#", "\u{201c}#\u{201d} is not understood"),
        ("sqrt(-1)", "No square root of a negative number"),
        ("(-8)^0.5", "No even root of a negative number"),
        ("ln(0)", "A logarithm needs a number above zero"),
        ("asin(2)", "That needs a number from -1 to 1"),
        ("2.5!", "A factorial needs a whole number, 0 or more"),
        ("(-3)!", "A factorial needs a whole number, 0 or more"),
        ("1.2.3,4.5", "That number is not written correctly"),
    ]);
}

#[test]
fn grouping_of_the_region() {
    let v = evaluate("1234567.5", Angle::Degrees, &Style::default()).unwrap();
    let style = |l| Style::of_locale(l);
    assert_eq!(v.show(&style("en_IN.UTF-8")), "12,34,567.5");
    assert_eq!(v.show(&style("ta_IN")), "12,34,567.5");
    assert_eq!(v.show(&style("en_US.UTF-8")), "1,234,567.5");
    assert_eq!(v.show(&style("de_DE.UTF-8")), "1.234.567,5");
    assert_eq!(v.show(&style("C.UTF-8")), "1,234,567.5");
    let indian = style("en_IN");
    for (n, want) in [
        ("999", "999"),
        ("1000", "1,000"),
        ("100000", "1,00,000"),
        ("10000000", "1,00,00,000"),
        ("-123456789", "-12,34,56,789"),
    ] {
        let v = evaluate(n, Angle::Degrees, &indian).unwrap();
        assert_eq!(v.show(&indian), want);
    }
    assert_eq!(v.plain(), "1234567.5");
}

#[test]
fn pasted_numbers_in_either_form() {
    check(&[
        ("1,234,567 + 0", "1234567"),
        ("12,34,567 + 0", "1234567"),
        ("1,234.50", "1234.5"),
        ("1.234,50", "1234.5"),
        ("1 234 567", "1234567"),
        ("1,5", "1.5"),
        ("0,125", "0.125"),
        ("1,234", "1234"),
        (".5+,5", "1"),
        ("12,3456", "12.3456"),
        ("1,23,4", "That number is not written correctly"),
    ]);
    let de = Style::of_locale("de_DE");
    let r = |q| evaluate(q, Angle::Degrees, &de).map(|v| v.plain());
    assert_eq!(r("1,234").as_deref(), Ok("1.234"));
    assert_eq!(r("1.234").as_deref(), Ok("1234"));
    assert_eq!(r("1,5+2,25").as_deref(), Ok("3.75"));
}

#[test]
fn programmer_words() {
    let run = |q: &str, base, bits| {
        let w = Word(bits);
        match prog::evaluate(q, base, w) {
            Ok(v) => format!(
                "{}{}",
                w.write(v.bits, Base::Dec),
                if v.overflow { "!" } else { "" }
            ),
            Err(e) => e.to_string(),
        }
    };
    use Base::*;
    for (q, base, bits, want) in [
        ("127+1", Dec, 8, "-128!"),
        ("-128-1", Dec, 8, "127!"),
        ("-128", Dec, 8, "-128"),
        ("127", Dec, 8, "127"),
        ("129", Dec, 8, "Too large for 8 bits"),
        ("FF", Hex, 8, "-1"),
        ("100", Hex, 8, "Too large for 8 bits"),
        ("FF", Hex, 16, "255"),
        ("32767+1", Dec, 16, "-32768!"),
        ("2147483647+1", Dec, 32, "-2147483648!"),
        ("2147483647+1", Dec, 64, "2147483648"),
        ("9223372036854775807+1", Dec, 64, "-9223372036854775808!"),
        ("100000*100000", Dec, 32, "1410065408!"),
        ("-128/-1", Dec, 8, "-128!"),
        ("7/2", Dec, 8, "3"),
        ("-7/2", Dec, 8, "-3"),
        ("-7 mod 2", Dec, 8, "-1"),
        ("7/0", Dec, 8, "Can't divide by zero"),
        ("12 and 10", Dec, 8, "8"),
        ("12 or 3", Dec, 8, "15"),
        ("12 xor 10", Dec, 8, "6"),
        ("not 0", Dec, 8, "-1"),
        ("12 nand 10", Dec, 8, "-9"),
        ("12 nor 10", Dec, 8, "-15"),
        ("1<<7", Dec, 8, "-128"),
        ("1<<8", Dec, 8, "0"),
        ("-8>>1", Dec, 8, "-4"),
        ("-8>>>1", Dec, 8, "124"),
        ("-8>>99", Dec, 8, "-1"),
        ("1 lsh 4", Dec, 16, "16"),
        ("2+3*4", Dec, 32, "14"),
        ("1|2&3", Dec, 32, "3"),
        ("A+1", Hex, 32, "11"),
        ("B", Hex, 8, "11"),
        ("0b1", Hex, 16, "177"),
        ("0b101", Dec, 8, "5"),
        ("0xff", Dec, 16, "255"),
        ("777", Oct, 16, "511"),
        ("1111_0000", Bin, 16, "240"),
        ("2", Bin, 8, "\u{201c}2\u{201d} is not understood"),
        ("1 +", Dec, 8, "Something is missing after +"),
        ("5 and", Dec, 8, "Something is missing after AND"),
        ("(2+3)*2", Dec, 8, "10"),
    ] {
        assert_eq!(run(q, base, bits), want, "{q} {bits}");
    }
    assert_eq!(Word(8).write(0xFF, Hex), "FF");
    assert_eq!(Word(8).write(0xFF, Bin), "11111111");
    assert_eq!(Word(64).write(u64::MAX, Oct), "1777777777777777777777");
}

#[test]
fn units_against_known_values() {
    let s = Style::default();
    for (q, want) in [
        ("1 in in cm", "2.54 cm"),
        ("1 mi in km", "1.6093 km"),
        ("5 km in miles", "3.1069 mi"),
        ("1 ft in in", "12 in"),
        ("1 lb in g", "453.5924 g"),
        ("1 st in lb", "14 lb"),
        ("100 c to f", "212 °F"),
        ("32 f to c", "0 °C"),
        ("-40 c to f", "-40 °F"),
        ("0 c to k", "273.15 K"),
        ("98.6 f to c", "37 °C"),
        ("1 acre in m2", "4,046.8564 m²"),
        ("1 acre in cent", "100 cent"),
        ("1 ground in sqft", "2,400 ft²"),
        ("1 ha in acres", "2.4711 ac"),
        ("1 gallon in litres", "3.7854 L"),
        ("36 km/h in m/s", "10 m/s"),
        ("1 knot in km/h", "1.852 km/h"),
        ("100 km/h in mph", "62.1371 mph"),
        ("1 week in hours", "168 h"),
        ("1 gib to mib", "1,024 MiB"),
        ("1gib to mib", "1,024 MiB"),
        ("1 GB in MB", "1,000 MB"),
        ("1 kwh in kj", "3,600 kJ"),
        ("1 atm in psi", "14.6959 psi"),
        ("1 atm in mmhg", "759.9999 mmHg"),
        ("180 deg in rad", "3.1416 rad"),
        ("1 turn in deg", "360 °"),
        ("2*5 km in m", "10,000 m"),
    ] {
        assert_eq!(quick(q, &s).map(|a| a.shown).as_deref(), Some(want), "{q}");
    }
    // Every unit goes there and back without losing anything that shows.
    for cat in units::CATEGORIES {
        for a in cat.units {
            for b in cat.units {
                let v = Num::int(12345);
                let back = units::convert(&units::convert(&v, a, b).unwrap(), b, a).unwrap();
                assert_eq!(back.show(&s), "12,345", "{} {}", a.name, b.name);
            }
        }
    }
}

#[test]
fn search_questions() {
    let s = Style::default();
    let shown = |q| quick(q, &s).map(|a| a.shown);
    assert_eq!(shown("45*12").as_deref(), Some("540"));
    assert_eq!(shown("18% of 2500").as_deref(), Some("450"));
    assert_eq!(shown("0xff in decimal").as_deref(), Some("255"));
    assert_eq!(shown("255 in hex").as_deref(), Some("0xFF"));
    assert_eq!(shown("5 in bin").as_deref(), Some("0b101"));
    assert_eq!(shown("10/3").as_deref(), Some("3.3333333333"));
    assert_eq!(quick("1000*1000", &s).unwrap().copy, "1000000");
    for q in [
        "",
        "2024",
        "firefox",
        "2026-12-24",
        "10 km in kg",
        "10 things",
        "a-1",
        "e",
        "pi",
        "log in",
        "1/0",
        "mail to me",
    ] {
        assert_eq!(shown(q), None, "{q}");
    }
}

#[test]
fn dates() {
    let d = |s| Date::parse(s).unwrap();
    assert_eq!(d("2026-12-24"), d("24/12/2026"));
    assert_eq!(d("24.12.2026"), d("24-12-2026"));
    for bad in [
        "29-02-2023",
        "31-04-2026",
        "0-1-1",
        "2026-13-01",
        "x",
        "1-2-3",
    ] {
        assert_eq!(Date::parse(bad), None, "{bad}");
    }
    assert!(Date::parse("29-02-2000").is_some());
    assert!(Date::parse("29-02-1900").is_none());
    assert_eq!(d("1970-01-01").number(), 0);
    assert_eq!(d("1970-01-01").weekday(), "Thursday");
    assert_eq!(d("2026-12-24").weekday(), "Thursday");
    assert_eq!(d("2000-01-01").weekday(), "Saturday");
    assert_eq!(d("2024-02-28").days_to(&d("2024-03-01")), 2);
    assert_eq!(d("2023-02-28").days_to(&d("2023-03-01")), 1);
    assert_eq!(d("2000-01-01").days_to(&d("2001-01-01")), 366);
    assert_eq!(d("1900-01-01").days_to(&d("1901-01-01")), 365);
    assert_eq!(d("2026-12-24").days_to(&d("2026-01-01")), -357);
    assert_eq!(d("2024-02-28").add(0, 0, 1), Some(d("2024-02-29")));
    assert_eq!(d("2024-02-29").add(1, 0, 0), Some(d("2025-02-28")));
    assert_eq!(d("2026-01-31").add(0, 1, 0), Some(d("2026-02-28")));
    assert_eq!(d("2026-03-01").add(0, 0, -1), Some(d("2026-02-28")));
    assert_eq!(d("9999-12-31").add(0, 0, 1), None);
    assert_eq!(d("0001-01-01").add(0, 0, -1), None);
    assert_eq!(d("2026-01-01").add(i64::MAX, 0, 0), None);
    assert_eq!(d("2026-01-01").add(0, 0, i64::MAX), None);
    assert_eq!(
        d("1990-06-15").span(&d("2026-12-24")).to_string(),
        "36 years, 6 months, 9 days"
    );
    assert_eq!(
        d("2026-01-31").span(&d("2026-02-28")).to_string(),
        "1 month"
    );
    assert_eq!(d("2000-02-29").span(&d("2001-02-28")).to_string(), "1 year");
    assert_eq!(d("2026-12-24").span(&d("2026-12-24")).to_string(), "0 days");
    for n in (-700_000..2_900_000).step_by(9973) {
        assert_eq!(Date::from_number(n).unwrap().number(), n);
    }
}

/// Random text, and random sums made of the engine's own words: nothing may
/// panic, and nothing may take long.
#[test]
fn no_input_panics_or_hangs() {
    const PIECES: &[&str] = &[
        "0", "1", "2", "9", "99", "1000", ".", ",", "+", "-", "*", "/", "^", "!", "%", "(", ")",
        "²", "³", "√", "π", "e", "E", " ", "mod", "of", "sin", "cos", "tan", "asin", "acos",
        "atan", "ln", "log", "log2", "exp", "abs", "sqrt", "cbrt", "in", "to", "km", "hex", "0x",
        "and", "or", "not", "xor", "<<", ">>", "é", "😀", "\u{0}", "=",
    ];
    let mut seed = 0x2545_F491_4F6C_DD1D_u64;
    let mut next = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let style = Style::default();
    let mut slowest = (std::time::Duration::ZERO, String::new());
    let mut timed = |q: &str, angle| {
        let at = std::time::Instant::now();
        if let Ok(v) = evaluate(q, angle, &style) {
            let _ = v.show(&style);
            let _ = v.plain();
        }
        for base in Base::ALL {
            let _ = prog::evaluate(q, base, Word(8 << (q.len() % 4)));
        }
        let _ = quick(q, &style);
        let _ = Date::parse(q);
        if at.elapsed() > slowest.0 {
            slowest = (at.elapsed(), q.chars().take(120).collect());
        }
    };
    for i in 0..30_000 {
        let q: String = (0..next(14) + 1)
            .map(|_| PIECES[next(PIECES.len() as u64) as usize])
            .collect();
        let angle = if i % 2 == 0 {
            Angle::Degrees
        } else {
            Angle::Radians
        };
        timed(&q, angle);
    }
    for _ in 0..3000 {
        let q: String = (0..next(40))
            .filter_map(|_| char::from_u32(next(0x3000) as u32))
            .collect();
        timed(&q, Angle::Degrees);
    }
    // The worst we can think of.
    for q in [
        "(".repeat(4000),
        "-".repeat(4000) + "1",
        "√".repeat(4000) + "2",
        "2^".repeat(2000) + "2",
        "sin ".repeat(1000) + "1",
        "9".repeat(4096),
        "9".repeat(100_000),
        format!("{}.5^9999", "9".repeat(2000)),
        "1.1+".repeat(1000) + "1",
        "3248!*".repeat(3) + "1",
        "9^9999*".repeat(500) + "1",
        "exp(23000)+".repeat(300) + "1",
        "ln(9^9999)+".repeat(300) + "1",
        "sqrt(9^9999+1)+".repeat(200) + "1",
        "1.000001^999999999999*".repeat(100) + "1",
        "1/3+1/7+1/11+1/13+".repeat(200) + "1",
        "not ".repeat(500) + "1",
    ] {
        timed(&q, Angle::Degrees);
    }
    assert!(
        slowest.0 < std::time::Duration::from_secs(2),
        "{:?} for {}",
        slowest.0,
        slowest.1
    );
}
