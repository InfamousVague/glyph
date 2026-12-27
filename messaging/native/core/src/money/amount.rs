//! Amounts, in whole numbers of the smallest unit there is of a coin. They are as wide as a chain's own numbers, and no
//! sum of them ever runs over: it comes to nothing instead.
use crate::text::units;
use k256::U256;
use k256::elliptic_curve::bigint::CheckedAdd;

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Amount(U256);

impl std::fmt::Debug for Amount {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.digits())
    }
}

impl From<u64> for Amount {
    fn from(number: u64) -> Self {
        Self(U256::from_u64(number))
    }
}

impl Amount {
    pub fn is_zero(self) -> bool {
        self == Self::default()
    }
    pub fn plus(self, more: Self) -> Option<Self> {
        self.0.checked_add(&more.0).into_option().map(Self)
    }
    pub fn times(self, by: Self) -> Option<Self> {
        self.0.checked_mul(&by.0).into_option().map(Self)
    }
    /// How many times `by` goes into it, and what is left. `by` is never none.
    fn split(self, by: u64) -> (Self, u64) {
        let by = U256::from_u64(by).to_nz().expect("a number to divide by");
        let (whole, left) = self.0.div_rem_vartime(&by);
        (Self(whole), u64::from_be_bytes(Self(left).word()[24..].try_into().expect("8 bytes")))
    }
    pub fn over(self, by: u64) -> Self {
        self.split(by).0
    }

    /// Digits alone, as they stand in cards and answers. None for more than a chain can hold.
    pub fn read(digits: &str) -> Option<Self> {
        let good = !digits.is_empty() && digits.len() <= 78 && digits.bytes().all(|c| c.is_ascii_digit());
        good.then_some(digits)?.bytes().try_fold(Self::default(), |sum, c| sum.times(10.into())?.plus(u64::from(c - b'0').into()))
    }
    pub fn digits(self) -> String {
        const PART: usize = 18;
        let (rest, last) = self.split(10u64.pow(PART as u32));
        if rest.is_zero() { last.to_string() } else { format!("{}{last:0PART$}", rest.digits()) }
    }

    /// A number as a chain's servers write it: `0x` and up to 64 hex digits.
    pub fn from_hex(text: &str) -> Option<Self> {
        let digits = text.strip_prefix("0x").filter(|it| (1..=64).contains(&it.len()) && it.bytes().all(|c| c.is_ascii_hexdigit()))?;
        Some(Self(U256::from_be_hex(&format!("{digits:0>64}"))))
    }
    /// The same, with no zeros before it.
    pub fn hex(self) -> String {
        let digits = crate::files::hex(&self.word());
        let digits = digits.trim_start_matches('0');
        format!("0x{}", if digits.is_empty() { "0" } else { digits })
    }

    /// As it stands in a call's data and in what is signed.
    pub fn word(self) -> [u8; 32] {
        self.0.to_be_bytes().into()
    }
    pub fn from_word(word: &[u8; 32]) -> Self {
        Self(U256::from_be_slice(word))
    }
    /// As it stands in a transaction: with no empty bytes before it, and none at all for zero.
    pub fn bytes(self) -> Vec<u8> {
        self.word().into_iter().skip_while(|byte| *byte == 0).collect()
    }
    /// It as a plain number, where it is one.
    pub fn int(self) -> Option<i64> {
        self.digits().parse().ok()
    }
}

/// What a person typed, in units of a coin with so many places. A comma does as well as a point. None for what is no
/// amount, or has more places than the coin.
pub fn parse_coins(typed: &str, places: usize) -> Option<Amount> {
    let typed = units::trim(typed);
    let (whole, part) = typed.split_once(['.', ',']).unwrap_or((typed, ""));
    let digits = |it: &str| it.len() <= 30 && it.bytes().all(|c| c.is_ascii_digit());
    let good = digits(whole) && digits(part) && part.len() <= places && !(whole.is_empty() && part.is_empty());
    good.then(|| Amount::read(&format!("0{whole}{part:0<places$}")))?
}

/// Units of a coin as they are read out: in full, with no zeros after the last digit that counts.
pub fn coins(units: Amount, places: usize) -> String {
    let digits = format!("{:0>1$}", units.digits(), places + 1);
    let (whole, part) = digits.split_at(digits.len() - places);
    let part = part.trim_end_matches('0');
    if part.is_empty() { whole.into() } else { format!("{whole}.{part}") }
}

/// The same to `most` places. What is cut off never makes it more than there is.
pub fn coins_about(units: Amount, places: usize, most: usize) -> String {
    let all = coins(units, places);
    match all.split_once('.') {
        Some((whole, part)) if part.len() > most => match part[..most].trim_end_matches('0') {
            "" => whole.into(),
            part => format!("{whole}.{part}"),
        },
        _ => all,
    }
}
