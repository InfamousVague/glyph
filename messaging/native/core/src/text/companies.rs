//! Company names and known hosts used to label a code in a text.
use crate::text::units;
use crate::{calls, patterns, wire};

type Company = (&'static str, &'static str, u32, &'static [&'static str]);
#[rustfmt::skip]
const COMPANIES: &[Company] = &[
    ("Uplink", "satellite.im", 0x0, &["Ghost Messaging", "Ghost.md"]),
    ("Coinbase", "coinbase.com", 0x52ff, &[]),
    ("Discover", "discover.com", 0xff6000, &["Discover Card", "Discover Bank"]),
    ("Chase", "chase.com", 0x117aca, &["JPMorgan Chase"]),
    ("Bank of America", "bankofamerica.com", 0xe31837, &["BofA", "=BOA"]),
    ("Wells Fargo", "wellsfargo.com", 0xd71e28, &[]),
    ("Capital One", "capitalone.com", 0x4879, &["CapitalOne"]),
    ("American Express", "americanexpress.com", 0x6fcf, &["Amex", "=AMEX"]),
    ("Citi", "citi.com", 0x3b70, &["Citibank", "Citi Cards"]),
    ("U.S. Bank", "usbank.com", 0xc2074, &["US Bank", "USBank"]),
    ("PNC", "pnc.com", 0xf58025, &["=PNC", "PNC Bank"]),
    ("TD Bank", "td.com", 0x8a00, &[]),
    ("Truist", "truist.com", 0x2e1a47, &[]),
    ("Navy Federal", "navyfederal.org", 0x3366, &["=NFCU", "Navy Federal Credit Union"]),
    ("USAA", "usaa.com", 0x3a63, &["=USAA"]),
    ("Ally", "ally.com", 0x650360, &["Ally Bank"]),
    ("Chime", "chime.com", 0x1ec677, &[]),
    ("SoFi", "sofi.com", 0xa2c7, &[]),
    ("Charles Schwab", "schwab.com", 0xa0df, &["Schwab"]),
    ("Fidelity", "fidelity.com", 0x368727, &["Fidelity Investments"]),
    ("Vanguard", "vanguard.com", 0x96151d, &[]),
    ("Robinhood", "robinhood.com", 0xc805, &[]),
    ("E*TRADE", "etrade.com", 0x6633cc, &["ETRADE", "E-Trade", "Etrade"]),
    ("Venmo", "venmo.com", 0x8cff, &[]),
    ("PayPal", "paypal.com", 0x3087, &[]),
    ("Cash App", "cash.app", 0xd632, &["CashApp"]),
    ("Zelle", "zellepay.com", 0x6d1ed4, &[]),
    ("Stripe", "stripe.com", 0x635bff, &[]),
    ("Square", "squareup.com", 0x3e4348, &[]),
    ("Wise", "wise.com", 0x9fe870, &[]),
    ("Revolut", "revolut.com", 0x75eb, &[]),
    ("Affirm", "affirm.com", 0x4a4af4, &[]),
    ("Klarna", "klarna.com", 0xffb3c7, &[]),
    ("Afterpay", "afterpay.com", 0xb2fce4, &[]),
    ("Binance", "binance.com", 0xf0b90b, &["Binance.US"]),
    ("Kraken", "kraken.com", 0x5741d9, &[]),
    ("Gemini", "gemini.com", 0xdcfa, &[]),
    ("Crypto.com", "crypto.com", 0x2d74, &[]),
    ("Plaid", "plaid.com", 0x111111, &[]),
    ("Intuit", "intuit.com", 0x236cff, &["TurboTax", "QuickBooks", "Mint"]),
    ("Credit Karma", "creditkarma.com", 0x8600, &[]),
    ("Experian", "experian.com", 0x1d4f91, &[]),
    ("Google", "google.com", 0x4285f4, &["Gmail", "Google Voice", "Google Pay"]),
    ("YouTube", "youtube.com", 0xff0000, &[]),
    ("Apple", "apple.com", 0x0, &["Apple ID", "Apple Account", "iCloud", "Apple Pay"]),
    ("Microsoft", "microsoft.com", 0x78d4, &["Outlook", "Xbox", "Microsoft account"]),
    ("Amazon", "amazon.com", 0xff9900, &["=AWS", "Amazon Web Services", "Prime Video"]),
    ("Meta", "meta.com", 0x866ff, &[]),
    ("Facebook", "facebook.com", 0x1877f2, &["=FB"]),
    ("Instagram", "instagram.com", 0xe4405f, &[]),
    ("WhatsApp", "whatsapp.com", 0x25d366, &[]),
    ("Messenger", "messenger.com", 0x84ff, &[]),
    ("X", "x.com", 0x0, &["=X", "Twitter"]),
    ("TikTok", "tiktok.com", 0x0, &[]),
    ("Snapchat", "snapchat.com", 0xfffc00, &["Snap"]),
    ("Discord", "discord.com", 0x5865f2, &[]),
    ("Telegram", "telegram.org", 0x26a5e4, &[]),
    ("Signal", "signal.org", 0x3a76f0, &[]),
    ("Reddit", "reddit.com", 0xff4500, &[]),
    ("LinkedIn", "linkedin.com", 0xa66c2, &[]),
    ("Pinterest", "pinterest.com", 0xbd081c, &[]),
    ("Yahoo", "yahoo.com", 0x6001d2, &[]),
    ("Samsung", "samsung.com", 0x1428a0, &["Samsung account"]),
    ("Twitch", "twitch.tv", 0x9146ff, &[]),
    ("Steam", "steampowered.com", 0x171a21, &[]),
    ("Epic Games", "epicgames.com", 0x313131, &[]),
    ("PlayStation", "playstation.com", 0x3791, &["=PSN", "PlayStation Network"]),
    ("Nintendo", "nintendo.com", 0xe60012, &[]),
    ("Roblox", "roblox.com", 0x111111, &[]),
    ("Netflix", "netflix.com", 0xe50914, &[]),
    ("Spotify", "spotify.com", 0x1db954, &[]),
    ("Hulu", "hulu.com", 0x1ce783, &[]),
    ("Disney+", "disneyplus.com", 0x113ccf, &["Disney", "DisneyPlus"]),
    ("Ticketmaster", "ticketmaster.com", 0x26cdf, &[]),
    ("Tinder", "tinder.com", 0xff4458, &[]),
    ("Bumble", "bumble.com", 0xffc629, &[]),
    ("Hinge", "hinge.co", 0x111111, &[]),
    ("Duolingo", "duolingo.com", 0x58cc02, &[]),
    ("Uber", "uber.com", 0x0, &["Uber Eats"]),
    ("Lyft", "lyft.com", 0xff00bf, &[]),
    ("DoorDash", "doordash.com", 0xff3008, &[]),
    ("Grubhub", "grubhub.com", 0xf63440, &[]),
    ("Instacart", "instacart.com", 0x43b02a, &[]),
    ("Airbnb", "airbnb.com", 0xff5a5f, &[]),
    ("Booking.com", "booking.com", 0x3580, &[]),
    ("Walmart", "walmart.com", 0x71ce, &[]),
    ("Target", "target.com", 0xcc0000, &[]),
    ("Costco", "costco.com", 0xe31837, &[]),
    ("eBay", "ebay.com", 0xe53238, &[]),
    ("Etsy", "etsy.com", 0xf1641e, &[]),
    ("Shopify", "shopify.com", 0x7ab55c, &["Shop Pay"]),
    ("Best Buy", "bestbuy.com", 0x46be, &[]),
    ("Home Depot", "homedepot.com", 0xf96302, &["The Home Depot"]),
    ("UPS", "ups.com", 0x351c15, &["=UPS"]),
    ("FedEx", "fedex.com", 0x4d148c, &[]),
    ("USPS", "usps.com", 0x333366, &["=USPS"]),
    ("CVS", "cvs.com", 0xcc0000, &["=CVS", "CVS Pharmacy"]),
    ("Walgreens", "walgreens.com", 0xe31837, &[]),
    ("Verizon", "verizon.com", 0xcd040b, &[]),
    ("AT&T", "att.com", 0xa8e0, &["=ATT"]),
    ("T-Mobile", "t-mobile.com", 0xe20074, &["TMobile"]),
    ("Xfinity", "xfinity.com", 0x6138f5, &["Comcast"]),
    ("GitHub", "github.com", 0x181717, &[]),
    ("GitLab", "gitlab.com", 0xfc6d26, &[]),
    ("Slack", "slack.com", 0x4a154b, &[]),
    ("Zoom", "zoom.us", 0xb5cff, &[]),
    ("Dropbox", "dropbox.com", 0x61ff, &[]),
    ("Notion", "notion.so", 0x111111, &[]),
    ("Atlassian", "atlassian.com", 0x52cc, &["Jira", "Trello"]),
    ("Adobe", "adobe.com", 0xfa0f00, &[]),
    ("Salesforce", "salesforce.com", 0xa1e0, &[]),
    ("OpenAI", "openai.com", 0x111111, &["ChatGPT", "Codex"]),
    ("Anthropic", "anthropic.com", 0xd97757, &["Claude"]),
    ("Twilio", "twilio.com", 0xf22f46, &["Authy"]),
    ("Okta", "okta.com", 0x7dc1, &[]),
    ("Duo", "duo.com", 0x6bbf4e, &["Duo Security"]),
    ("DocuSign", "docusign.com", 0x4c00ff, &["Docusign"]),
    ("Gusto", "gusto.com", 0xf45d48, &[]),
    ("ADP", "adp.com", 0xd0271d, &["=ADP"]),
    ("Workday", "workday.com", 0x875e1, &[]),
    ("Proton", "proton.me", 0x6d4aff, &["Proton Mail", "ProtonMail"]),
    ("ID.me", "id.me", 0x2e8540, &[]),
    ("Login.gov", "login.gov", 0x112e51, &[]),
];

patterns! {
    HOST = r"(?i)(?:https?://|@)?(?:[a-z0-9-]+\.)+[a-z]{2,}";
    NAME = r"^[A-Z][A-Za-z0-9&.'+-]*(?: (?:[A-Z][A-Za-z0-9&.'+-]*|&|of|and)){0,3}";
    YOUR = r"\b[Yy]our ";
    CODE = r"^ (?:[a-z-]+ ){0,3}(?:code|passcode|password|PIN|pin|OTP|otp|Code|CODE)\b";
    FROM = r"\b(?:code|passcode|password|PIN|pin|OTP|otp|Code|CODE) (?:for|from) (?:your )?";
    ACCOUNT = r"^ (?:account|login|sign-in|profile)\b";
}

fn company(text: &str) -> Option<usize> {
    let lower = text.to_ascii_lowercase();
    let mut first = None;
    let mut take = |at: usize, length: usize, company| {
        let rank = (at, std::cmp::Reverse(length), company);
        if first.is_none_or(|it| rank < it) {
            first = Some(rank);
        }
    };
    for (i, (name, _, _, also)) in COMPANIES.iter().enumerate() {
        for name in std::iter::once(*name).chain(also.iter().copied()) {
            let exact = name.starts_with('=');
            let name = name.trim_start_matches('=');
            for (at, _) in lower.match_indices(&name.to_ascii_lowercase()) {
                let end = at + name.len();
                if lower.as_bytes()[..at].last().is_some_and(u8::is_ascii_alphanumeric)
                    || lower.as_bytes().get(end).is_some_and(u8::is_ascii_alphanumeric)
                {
                    continue;
                }
                if &text[at..end] != name && (exact || text.as_bytes()[at].is_ascii_lowercase()) {
                    continue;
                }
                take(at, name.len(), i);
                break;
            }
        }
    }
    for r in HOST.all(&lower) {
        let host = &lower[r.clone()];
        let plain = host.trim_start_matches("https://").trim_start_matches("http://").trim_start_matches('@');
        if host == plain && lower.as_bytes()[..r.start].last().is_some_and(|c| c.is_ascii_alphanumeric() || b".@-".contains(c)) {
            continue;
        }
        if lower.as_bytes().get(r.end).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'-') {
            continue;
        }
        if let Some(i) = COMPANIES.iter().position(|(_, domain, ..)| plain.strip_suffix(*domain).is_some_and(|s| s.is_empty() || s.ends_with('.'))) {
            take(r.start, r.len(), i);
        }
    }
    first.map(|(_, _, i)| i)
}

fn clean(name: &str) -> Option<String> {
    const OTHER: &str = "your the this that use code verification verify security secure login log sign one time one-time account hi hello dear otp pin passcode password reminder alert notice important urgent message msg text do never please enter it if we you for to new temporary authentication confirmation access reply stop help thanks thank welcome here requested free a an my no not id two-factor 2fa mobile phone single-use single unique personal identification number expires valid don't dont";
    let ordinary = |w: &&str| OTHER.split_ascii_whitespace().any(|it| it.eq_ignore_ascii_case(w));
    let mut words = units::trim(name).split(' ').collect::<Vec<_>>();
    while words.last().is_some_and(ordinary) {
        words.pop();
    }
    let name = words.into_iter().skip_while(ordinary).collect::<Vec<_>>().join(" ");
    let name = name.trim_end_matches(['.', '\'', '&', '+', '-']);
    ((2..=30).contains(&units::length(name)) && name.bytes().any(|c| c.is_ascii_alphabetic())).then(|| name.into())
}

fn named(text: &str, suffix: impl Fn(&str) -> bool) -> Option<&str> {
    let mut end = NAME.first(text)?.end;
    loop {
        if suffix(&text[end..]) {
            return Some(&text[..end]);
        }
        end = text[..end].rfind(' ')?;
    }
}

fn sender(text: &str) -> Option<String> {
    let text = units::trim(text);
    let start = units::trim_start(text.strip_prefix("<#>").unwrap_or(text));
    if let Some((name, _)) = start.strip_prefix('[').and_then(|s| s.split_once(']'))
        && !name.contains('\n')
        && (2..=30).contains(&units::length(name))
        && let Some(name) = clean(name)
    {
        return Some(name);
    }
    if let Some(name) =
        named(start, |s| units::trim_start(s).strip_prefix([':', '|', '–', '—', '-']).is_some_and(|s| s.starts_with(char::is_whitespace)))
            .and_then(clean)
    {
        return Some(name);
    }
    for r in YOUR.all(text) {
        if let Some(name) = named(&text[r.end..], |s| CODE.is_in(s)).and_then(clean) {
            return Some(name);
        }
    }
    for r in FROM.all(text) {
        if let Some(name) = named(&text[r.end..], |_| true).and_then(clean) {
            return Some(name);
        }
    }
    for r in YOUR.all(text) {
        if text[r.clone()].starts_with('y')
            && let Some(name) = named(&text[r.end..], |s| ACCOUNT.is_in(s)).and_then(clean)
        {
            return Some(name);
        }
    }
    for (at, dash) in text.match_indices(['-', '–', '—']) {
        if let Some(name) = named(units::trim_start(&text[at + dash.len()..]), |s| s.is_empty() || s == ".").and_then(clean) {
            return Some(name);
        }
    }
    None
}

wire! {
    pub struct CodeCompany {
        pub name: String,
        pub domain: String,
        pub colour: u32,
        pub aliases: Vec<String>,
    }
}

calls! {
    now {
        /// Known senders and the domains their icons belong to.
        pub fn code_companies() -> Vec<CodeCompany> {
            COMPANIES.iter().map(|(name, domain, colour, aliases)| CodeCompany {
                name: (*name).into(), domain: (*domain).into(), colour: *colour, aliases: aliases.iter().map(|s| (*s).into()).collect(),
            }).collect()
        }
        /// The first known sender named, by its position in code_companies.
        pub fn code_company(text: &str) -> Option<u32> {
            company(text).map(|i| i as u32)
        }
        /// A display name only. No domain is inferred for an unknown sender.
        pub fn code_sender(text: &str) -> Option<String> {
            sender(text)
        }
    }
}
