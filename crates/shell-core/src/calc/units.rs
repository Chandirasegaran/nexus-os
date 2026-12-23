//! Units and how to get from one to another, exactly where the units are
//! defined exactly.

use super::expr::{Angle, evaluate};
use super::{Error, Num, Style, math};

/// A unit: `base = (value + offset) × factor`.
#[derive(Debug, Clone, Copy)]
pub struct Unit {
    pub name: &'static str,
    pub symbol: &'static str,
    /// Other words that mean it, in lower case, separated by `|`.
    pub words: &'static str,
    factor: &'static str,
    offset: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct Category {
    pub name: &'static str,
    pub units: &'static [Unit],
    /// The pair shown first.
    pub start: (usize, usize),
}

macro_rules! units {
    ($(($name:literal, $symbol:literal, $words:literal, $factor:literal $(, $offset:literal)?)),* $(,)?) => {
        &[$(Unit { name: $name, symbol: $symbol, words: $words, factor: $factor, offset: units!(@off $($offset)?) }),*]
    };
    (@off) => { "0" };
    (@off $o:literal) => { $o };
}

pub const CATEGORIES: &[Category] = &[
    Category {
        name: "Length",
        start: (3, 6),
        units: units![
            (
                "Millimetre",
                "mm",
                "millimetres|millimeter|millimeters",
                "0.001"
            ),
            (
                "Centimetre",
                "cm",
                "centimetres|centimeter|centimeters",
                "0.01"
            ),
            ("Metre", "m", "metres|meter|meters", "1"),
            (
                "Kilometre",
                "km",
                "kilometres|kilometer|kilometers|kms",
                "1000"
            ),
            ("Inch", "in", "inch|inches", "0.0254"),
            ("Foot", "ft", "foot|feet", "0.3048"),
            ("Mile", "mi", "mile|miles", "1609.344"),
            ("Yard", "yd", "yard|yards", "0.9144"),
            ("Nautical mile", "nmi", "nauticalmile|nauticalmiles", "1852"),
        ],
    },
    Category {
        name: "Weight",
        start: (2, 4),
        units: units![
            ("Milligram", "mg", "milligrams", "0.000001"),
            ("Gram", "g", "gram|grams", "0.001"),
            ("Kilogram", "kg", "kilo|kilos|kilogram|kilograms|kgs", "1"),
            ("Tonne", "t", "tonne|tonnes", "1000"),
            ("Pound", "lb", "lbs|pound|pounds", "0.45359237"),
            ("Ounce", "oz", "ounce|ounces", "0.028349523125"),
            ("Stone", "st", "stone|stones", "6.35029318"),
            ("Quintal", "q", "quintal|quintals", "100"),
            ("Sovereign", "sov", "sovereign|sovereigns|pavan", "0.008"),
        ],
    },
    Category {
        name: "Temperature",
        start: (0, 1),
        units: units![
            ("Celsius", "°C", "c|celsius", "1"),
            ("Fahrenheit", "°F", "f|fahrenheit", "5/9", "-32"),
            ("Kelvin", "K", "k|kelvin", "1", "-273.15"),
        ],
    },
    Category {
        name: "Area",
        start: (2, 3),
        units: units![
            ("Square centimetre", "cm²", "cm2|sqcm", "0.0001"),
            ("Square inch", "in²", "in2|sqin", "0.00064516"),
            ("Square metre", "m²", "m2|sqm", "1"),
            ("Square foot", "ft²", "ft2|sqft", "0.09290304"),
            ("Square yard", "yd²", "yd2|sqyd", "0.83612736"),
            ("Cent", "cent", "cent|cents", "40.468564224"),
            ("Acre", "ac", "acre|acres", "4046.8564224"),
            ("Hectare", "ha", "hectare|hectares", "10000"),
            ("Square kilometre", "km²", "km2|sqkm", "1000000"),
            ("Square mile", "mi²", "mi2|sqmi", "2589988.110336"),
            ("Ground", "ground", "grounds", "222.967296"),
        ],
    },
    Category {
        name: "Volume",
        start: (1, 3),
        units: units![
            (
                "Millilitre",
                "mL",
                "ml|millilitre|millilitres|milliliter|milliliters",
                "0.001"
            ),
            ("Litre", "L", "l|litre|litres|liter|liters", "1"),
            ("Cubic metre", "m³", "m3", "1000"),
            ("Gallon (US)", "gal", "gallon|gallons", "3.785411784"),
            ("Gallon (UK)", "gal UK", "ukgal", "4.54609"),
            ("Pint (US)", "pt", "pint|pints", "0.473176473"),
            ("Cup (US)", "cup", "cups", "0.2365882365"),
            (
                "Tablespoon",
                "tbsp",
                "tablespoon|tablespoons",
                "0.01478676478125"
            ),
            ("Teaspoon", "tsp", "teaspoon|teaspoons", "0.00492892159375"),
            ("Cubic foot", "ft³", "ft3", "28.316846592"),
        ],
    },
    Category {
        name: "Speed",
        start: (1, 2),
        units: units![
            ("Metres a second", "m/s", "mps", "1"),
            ("Kilometres an hour", "km/h", "kmh|kph", "5/18"),
            ("Miles an hour", "mph", "mph", "0.44704"),
            ("Knot", "kn", "knot|knots", "463/900"),
            ("Feet a second", "ft/s", "fps", "0.3048"),
        ],
    },
    Category {
        name: "Time",
        start: (3, 2),
        units: units![
            ("Millisecond", "ms", "millisecond|milliseconds", "0.001"),
            ("Second", "s", "sec|secs|second|seconds", "1"),
            ("Minute", "min", "mins|minute|minutes", "60"),
            ("Hour", "h", "hr|hrs|hour|hours", "3600"),
            ("Day", "d", "day|days", "86400"),
            ("Week", "wk", "week|weeks", "604800"),
            ("Year", "yr", "year|years", "31556952"),
        ],
    },
    Category {
        name: "Data",
        start: (7, 8),
        units: units![
            ("Bit", "bit", "bits", "0.125"),
            ("Byte", "B", "byte|bytes", "1"),
            ("Kilobyte", "KB", "kb", "1000"),
            ("Megabyte", "MB", "mb", "1000000"),
            ("Gigabyte", "GB", "gb", "1000000000"),
            ("Terabyte", "TB", "tb", "1000000000000"),
            ("Kibibyte", "KiB", "kib", "1024"),
            ("Mebibyte", "MiB", "mib", "1048576"),
            ("Gibibyte", "GiB", "gib", "1073741824"),
            ("Tebibyte", "TiB", "tib", "1099511627776"),
            ("Megabit", "Mbit", "mbit", "125000"),
        ],
    },
    Category {
        name: "Energy",
        start: (1, 3),
        units: units![
            ("Joule", "J", "j|joule|joules", "1"),
            ("Kilojoule", "kJ", "kj", "1000"),
            ("Calorie", "cal", "calorie|calories", "4.184"),
            ("Kilocalorie", "kcal", "kilocalorie|kilocalories", "4184"),
            ("Watt hour", "Wh", "wh", "3600"),
            ("Kilowatt hour", "kWh", "kwh", "3600000"),
            ("British thermal unit", "BTU", "btu", "1055.05585262"),
        ],
    },
    Category {
        name: "Pressure",
        start: (3, 5),
        units: units![
            ("Pascal", "Pa", "pa|pascal", "1"),
            ("Hectopascal", "hPa", "hpa|mbar", "100"),
            ("Kilopascal", "kPa", "kpa", "1000"),
            ("Bar", "bar", "bar|bars", "100000"),
            ("Atmosphere", "atm", "atm", "101325"),
            ("Pounds per square inch", "psi", "psi", "6894.757293168"),
            ("Millimetre of mercury", "mmHg", "mmhg", "133.322387415"),
        ],
    },
    Category {
        name: "Angle",
        start: (0, 1),
        units: units![
            ("Degree", "°", "deg|degree|degrees", "1"),
            ("Radian", "rad", "radian|radians", "180/pi"),
            ("Gradian", "grad", "gradian|gradians", "0.9"),
            ("Minute of arc", "′", "arcmin", "1/60"),
            ("Second of arc", "″", "arcsec", "1/3600"),
            ("Turn", "turn", "turns", "360"),
        ],
    },
];

fn constant(text: &str) -> Result<Num, Error> {
    if text == "180/pi" {
        return Num::int(180).div(&math::pi());
    }
    let style = Style {
        decimal: '.',
        grouping: super::Grouping::None,
    };
    evaluate(text, Angle::Radians, &style)
}

/// `value` of `from`, in `to`. Both must be of one category.
pub fn convert(value: &Num, from: &Unit, to: &Unit) -> Result<Num, Error> {
    let base = value
        .add(&constant(from.offset)?)?
        .mul(&constant(from.factor)?)?;
    base.div(&constant(to.factor)?)?.sub(&constant(to.offset)?)
}

/// The category and unit a word means. A symbol typed with its own capitals
/// wins over the same letters in another case.
pub fn find(word: &str) -> Option<(usize, usize)> {
    let low = word.to_lowercase();
    let all = || {
        CATEGORIES
            .iter()
            .enumerate()
            .flat_map(|(c, cat)| cat.units.iter().enumerate().map(move |(u, x)| (c, u, x)))
    };
    all()
        .find(|x| x.2.symbol == word)
        .or_else(|| all().find(|x| x.2.words.split('|').any(|w| w == low)))
        .or_else(|| all().find(|x| x.2.symbol.to_lowercase() == low))
        .map(|x| (x.0, x.1))
}
