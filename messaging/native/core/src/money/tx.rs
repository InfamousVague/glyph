//! What a chain takes, byte for byte: transactions, texts and records as a wallet signs them, and calls to contracts. No
//! key is here: each gives the hash that is to be signed, and takes the signature.
use super::amount::Amount;
use crate::crypto::{chain_signer, checksummed, keccak256};
use crate::files::{hex, unhex};

/// What calls and signed records are made of: 32 bytes, with a number or an address at the end of them.
pub type Word = [u8; 32];
/// r, s and 27 or 28.
pub type Signature = [u8; 65];

/// Half of the curve's order. Of a signature's two forms only the one with the lower number counts.
const HALF: Word =
    *b"\x7f\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\x5d\x57\x6e\x73\x57\xa4\x50\x1d\xdf\xe9\x2f\x46\x68\x1b\x20\xa0";

pub fn keccak(bytes: &[u8]) -> Word {
    keccak256(bytes).try_into().expect("32 bytes")
}

/// Bytes as every chain writes them.
pub fn hexed(bytes: &[u8]) -> String {
    format!("0x{}", hex(bytes))
}

/// Hex after its `0x`, at the end of a word: an address, or a whole word.
pub fn word(text: &str) -> Word {
    let mut it = Word::default();
    let said = unhex(text.trim_start_matches("0x")).filter(|said| said.len() <= 32).unwrap_or_default();
    it[32 - said.len()..].copy_from_slice(&said);
    it
}

/// A word written in full, whatever its letters.
pub fn read_word(text: &str) -> Option<Word> {
    unhex(text.strip_prefix("0x").filter(|it| it.len() == 64)?)?.try_into().ok()
}

/// Whether a text looks like an address, whatever its letters.
pub fn is_address(text: &str) -> bool {
    text.strip_prefix("0x").is_some_and(|it| it.len() == 40 && it.bytes().all(|c| c.is_ascii_hexdigit()))
}

pub fn read_signature(text: &str) -> Option<Signature> {
    unhex(text.strip_prefix("0x").filter(|it| it.len() == 130)?)?.try_into().ok()
}

/// The address whose key signed `hash`. None for a signature in its other form, which contracts refuse.
pub fn signer(hash: &Word, signature: &Signature) -> Option<String> {
    let key = chain_signer(hash, signature).filter(|_| signature[32..64] <= HALF[..])?;
    Some(checksummed(&hex(&keccak(&key[1..])[12..])))
}

/// A call to a contract: what it is, and what it is given.
pub fn call(what: &str, given: &[Word]) -> String {
    format!("0x{}{}", hex(&keccak(what.as_bytes())[..4]), hex(&given.concat()))
}

/// What a wallet signs for a text (EIP-191), so that no text can be a transaction.
pub fn text_hash(text: &str) -> Word {
    keccak(format!("\x19Ethereum Signed Message:\n{}{text}", text.len()).as_bytes())
}

/// The contract that a signed record is for, and no other (EIP-712).
pub struct Domain<'a> {
    pub name: &'a str,
    pub version: &'a str,
    pub chain: i64,
    pub contract: &'a str,
}

impl Domain<'_> {
    pub fn hash(&self) -> Word {
        let chain = Amount::from(self.chain.unsigned_abs()).word();
        record_hash(
            "EIP712Domain(string name,string version,uint256 chainId,address verifyingContract)",
            &[keccak(self.name.as_bytes()), keccak(self.version.as_bytes()), chain, word(self.contract)],
        )
    }
    /// What a wallet signs for a record of this kind.
    pub fn hash_to_sign(&self, kind: &str, fields: &[Word]) -> Word {
        keccak(&[&[0x19, 1][..], &self.hash(), &record_hash(kind, fields)].concat())
    }
}

pub fn record_hash(kind: &str, fields: &[Word]) -> Word {
    keccak(&[&keccak(kind.as_bytes())[..], &fields.concat()].concat())
}

/// A transaction with a fee of two parts (EIP-1559).
#[derive(Clone, Debug, PartialEq)]
pub struct Tx {
    pub chain: i64,
    /// How many the wallet sent before it.
    pub nonce: Amount,
    /// For a unit of gas: what the one who takes it in is given, and the most that is paid in all.
    pub tip: Amount,
    pub most: Amount,
    pub gas: Amount,
    pub to: String,
    pub value: Amount,
    pub data: String,
}

impl Tx {
    fn fields(&self) -> Vec<u8> {
        let bytes = |text: &str| rlp(&unhex(text.trim_start_matches("0x")).unwrap_or_default());
        let number = |it: Amount| rlp(&it.bytes());
        let chain = Amount::from(self.chain.unsigned_abs());
        let before = [chain, self.nonce, self.tip, self.most, self.gas].map(number).concat();
        // The last is the list of what it says ahead that it will read: nothing.
        [before, bytes(&self.to), number(self.value), bytes(&self.data), rlp_list(&[])].concat()
    }
    /// The bytes whose hash is signed.
    pub fn unsigned(&self) -> Vec<u8> {
        [&[2][..], &rlp_list(&self.fields())].concat()
    }
    /// What such bytes say. None for any that this version wouldn't have written.
    pub fn read(unsigned: &[u8]) -> Option<Self> {
        let mut rest = read_list(unsigned.strip_prefix(&[2])?)?;
        let mut next = || {
            let one;
            (one, rest) = read_one(rest)?;
            Some(one)
        };
        let mut number = || {
            let bytes = next().filter(|it| it.len() <= 32 && it.first() != Some(&0))?;
            Some(Amount::from_word(&word(&hex(bytes))))
        };
        let [chain, nonce, tip, most, gas] = [number()?, number()?, number()?, number()?, number()?];
        let to = checksummed(&hex(next().filter(|it| it.len() == 20)?));
        let value = Amount::from_word(&word(&hex(next().filter(|it| it.len() <= 32)?)));
        let it = Self { chain: chain.int()?, nonce, tip, most, gas, to, value, data: hexed(next()?) };
        (it.unsigned() == unsigned).then_some(it)
    }
    /// It as it is sent, and the hash that it goes by.
    pub fn signed(&self, signature: &Signature) -> (String, String) {
        let number = |bytes: &[u8]| rlp(&Amount::from_word(bytes.try_into().expect("32 bytes")).bytes());
        let way = rlp(&Amount::from(u64::from(signature[64] % 27)).bytes());
        let all = [self.fields(), way, number(&signature[..32]), number(&signature[32..64])].concat();
        let raw = [&[2][..], &rlp_list(&all)].concat();
        (hexed(&raw), hexed(&keccak(&raw)))
    }
    /// The most it can cost.
    pub fn most_fee(&self) -> Option<Amount> {
        self.gas.times(self.most)
    }
}

/// Bytes as a transaction holds them. A number is its bytes, with no empty ones before it.
pub fn rlp(bytes: &[u8]) -> Vec<u8> {
    if matches!(bytes, [one] if *one < 0x80) { bytes.into() } else { [length(bytes.len(), 0x80), bytes.into()].concat() }
}

/// A list of what is written so already.
pub fn rlp_list(inside: &[u8]) -> Vec<u8> {
    [length(inside.len(), 0xc0), inside.into()].concat()
}

/// What is in a list, where nothing follows it.
fn read_list(bytes: &[u8]) -> Option<&[u8]> {
    let (inside, rest) = read_length(bytes, 0xc0)?;
    rest.is_empty().then_some(inside)
}
/// The first of what is written one after another, and the rest.
fn read_one(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    if *bytes.first()? < 0x80 { bytes.split_at_checked(1) } else { read_length(bytes, 0x80) }
}
fn read_length(bytes: &[u8], kind: u8) -> Option<(&[u8], &[u8])> {
    let (first, rest) = bytes.split_first()?;
    match first.checked_sub(kind)? {
        short @ 0..56 => rest.split_at_checked(short.into()),
        long @ 56..64 => {
            let (length, rest) = rest.split_at_checked(usize::from(long) - 55)?;
            let length = length.iter().try_fold(0usize, |sum, byte| Some(sum.checked_mul(256)? + usize::from(*byte)))?;
            rest.split_at_checked(length)
        }
        _ => None,
    }
}

fn length(of: usize, kind: u8) -> Vec<u8> {
    if of < 56 {
        return vec![kind + of as u8];
    }
    let bytes = Amount::from(of as u64).bytes();
    [vec![kind + 55 + bytes.len() as u8], bytes].concat()
}
