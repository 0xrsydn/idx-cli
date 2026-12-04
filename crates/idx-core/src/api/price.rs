use std::fmt;
use std::ops::Sub;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};

use crate::api::MAX_PRICE;

const FINEST_DECIMALS: u32 = 4;
const UNITS_PER_WHOLE: i64 = 10_i64.pow(FINEST_DECIMALS);
const LARGEST_EXACT_F64_INTEGER: i64 = 1 << 53;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Price {
    ten_thousandths: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PriceDecimals(u32);

impl PriceDecimals {
    pub const WHOLE: Self = Self(0);
    pub const FINEST: Self = Self(FINEST_DECIMALS);
    pub const INDEX_LEVEL: Self = Self(2);

    pub fn of_currency(code: &str) -> Self {
        if is_idr(code) {
            Self::WHOLE
        } else {
            Self::FINEST
        }
    }

    pub fn at_most(decimals: u32) -> Self {
        Self(decimals.min(FINEST_DECIMALS))
    }
}

pub fn is_idr(currency_code: &str) -> bool {
    currency_code.trim().eq_ignore_ascii_case("IDR")
}

impl Price {
    pub const ZERO: Self = Self { ten_thousandths: 0 };

    pub fn whole(units: i64) -> Self {
        Self {
            ten_thousandths: units.saturating_mul(UNITS_PER_WHOLE),
        }
    }

    pub fn quoted(value: f64, decimals: PriceDecimals) -> Option<Self> {
        if value < 0.0 {
            return None;
        }
        Self::difference(value, decimals)
    }

    pub fn difference(value: f64, decimals: PriceDecimals) -> Option<Self> {
        if !value.is_finite() || value.abs() > MAX_PRICE {
            return None;
        }
        let step = 10_f64.powi(decimals.0 as i32);
        let rounded = (value * step).round() as i64;
        Some(Self {
            ten_thousandths: rounded * 10_i64.pow(FINEST_DECIMALS - decimals.0),
        })
    }

    pub fn to_f64(self) -> f64 {
        self.ten_thousandths as f64 / UNITS_PER_WHOLE as f64
    }

    pub fn is_whole(self) -> bool {
        self.ten_thousandths % UNITS_PER_WHOLE == 0
    }

    pub fn whole_units(self) -> i64 {
        self.ten_thousandths / UNITS_PER_WHOLE
    }

    pub fn fraction_digits(self) -> Option<String> {
        const SHORTEST: usize = 2;
        let fraction = (self.ten_thousandths % UNITS_PER_WHOLE).unsigned_abs();
        if fraction == 0 {
            return None;
        }
        let digits = format!("{fraction:0width$}", width = FINEST_DECIMALS as usize);
        let significant = digits.trim_end_matches('0').len().max(SHORTEST);
        Some(digits[..significant].to_string())
    }

    pub fn is_negative(self) -> bool {
        self.ten_thousandths < 0
    }

    pub fn is_within(self, ceiling: f64) -> bool {
        !self.is_negative() && self.to_f64() <= ceiling
    }
}

impl Sub for Price {
    type Output = Price;

    fn sub(self, other: Price) -> Price {
        Price {
            ten_thousandths: self.ten_thousandths - other.ten_thousandths,
        }
    }
}

impl fmt::Display for Price {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.is_negative() {
            "-"
        } else if f.sign_plus() {
            "+"
        } else {
            ""
        };
        let whole = self.whole_units().unsigned_abs();
        match self.fraction_digits() {
            Some(digits) => write!(f, "{sign}{whole}.{digits}"),
            None => write!(f, "{sign}{whole}"),
        }
    }
}

impl Serialize for Price {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.is_whole() && self.whole_units().abs() < LARGEST_EXACT_F64_INTEGER {
            serializer.serialize_i64(self.whole_units())
        } else {
            serializer.serialize_f64(self.to_f64())
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StoredNumber {
    Integer(i64),
    Decimal(f64),
}

impl<'de> Deserialize<'de> for Price {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match StoredNumber::deserialize(deserializer)? {
            StoredNumber::Integer(units) => Ok(Self::whole(units)),
            StoredNumber::Decimal(value) => Self::difference(value, PriceDecimals::FINEST)
                .ok_or_else(|| D::Error::custom(format!("{value} is not a plausible price"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Price, PriceDecimals};

    fn json(price: Price) -> String {
        serde_json::to_string(&price).unwrap()
    }

    #[test]
    fn whole_prices_serialize_as_json_integers_so_idr_output_is_unchanged() {
        let idr = PriceDecimals::of_currency("IDR");
        assert_eq!(json(Price::quoted(9875.0, idr).unwrap()), "9875");
        assert_eq!(json(Price::quoted(9874.6, idr).unwrap()), "9875");
        assert_eq!(
            json(Price::quoted(f64::from(4129.9995_f32), idr).unwrap()),
            "4130"
        );
        assert_eq!(json(Price::whole(-25)), "-25");
        assert_eq!(
            json(Price::quoted(187.0, PriceDecimals::FINEST).unwrap()),
            "187"
        );
    }

    #[test]
    fn non_idr_prices_keep_their_decimals() {
        let sgd = PriceDecimals::of_currency("SGD");
        assert_eq!(json(Price::quoted(0.035, sgd).unwrap()), "0.035");
        assert_eq!(json(Price::quoted(187.42, sgd).unwrap()), "187.42");
        assert_eq!(
            json(Price::quoted(f64::from(0.072_f32), sgd).unwrap()),
            "0.072"
        );
        assert_eq!(
            json(Price::quoted(f64::from(3409.1_f32), PriceDecimals::at_most(2)).unwrap()),
            "3409.1"
        );
    }

    #[test]
    fn differences_of_rounded_prices_carry_no_float_noise() {
        let usd = PriceDecimals::of_currency("USD");
        let change = Price::quoted(187.42, usd).unwrap() - Price::quoted(186.3, usd).unwrap();
        assert_eq!(json(change), "1.12");
        assert_eq!(change.to_string(), "1.12");
        assert_eq!(format!("{:+}", Price::whole(0) - change), "-1.12");
    }

    #[test]
    fn display_matches_the_integer_for_whole_prices() {
        assert_eq!(Price::whole(9875).to_string(), "9875");
        assert_eq!(format!("{:+}", Price::whole(50)), "+50");
        assert_eq!(format!("{:+}", Price::whole(-50)), "-50");
        assert_eq!(format!("{:+}", Price::ZERO), "+0");
        let sgd = PriceDecimals::of_currency("SGD");
        assert_eq!(Price::quoted(66.2, sgd).unwrap().to_string(), "66.20");
        assert_eq!(Price::quoted(0.035, sgd).unwrap().to_string(), "0.035");
        assert_eq!(
            format!("{:+}", Price::difference(-0.005, sgd).unwrap()),
            "-0.005"
        );
    }

    #[test]
    fn cached_integer_and_decimal_prices_read_back() {
        let whole: Price = serde_json::from_str("9875").unwrap();
        assert_eq!(whole, Price::whole(9875));
        let decimal: Price = serde_json::from_str("0.035").unwrap();
        assert_eq!(json(decimal), "0.035");
    }

    #[test]
    fn quoted_rejects_negative_and_implausible_values() {
        let usd = PriceDecimals::FINEST;
        assert_eq!(Price::quoted(-0.01, usd), None);
        assert_eq!(Price::quoted(f64::NAN, usd), None);
        assert_eq!(Price::quoted(2e12, usd), None);
        assert!(Price::difference(-0.01, usd).is_some());
    }
}
